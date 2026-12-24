//! What a phone tells its person about what others have done.

mod common;

use common::family::{Family, Member};
use lafamilia_core::{MemberRole, NewsKind, RepeatRule, TaskDraft};
use serde_json::json;

const TODAY: &str = "2026-12-24";

impl Member {
    fn home(&self) -> String {
        self.core.households().unwrap()[0].shared_space.clone()
    }

    fn news_at(&self, hour: u8) -> Vec<(NewsKind, String)> {
        self.core
            .news(self.home(), TODAY.to_owned(), hour)
            .unwrap()
            .into_iter()
            .map(|item| (item.kind, item.title))
            .collect()
    }

    fn give(&self, id: &str, name: &str, who: &[&str]) -> String {
        self.core
            .save_task(
                self.home(),
                TaskDraft {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    note: String::new(),
                    room: None,
                    day: None,
                    time: None,
                    repeat: RepeatRule::Never,
                    who: who.iter().map(|who| (*who).to_owned()).collect(),
                    rotates: false,
                    points: 1,
                    check: true,
                    steps: Vec::new(),
                },
                TODAY.to_owned(),
            )
            .unwrap()
    }
}

#[tokio::test]
async fn a_task_from_somebody_else_is_told_once_and_ones_own_never() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.give("", "Before Ben looked", &[&ben.id()]);
    rosa.sync().await;
    ben.sync().await;
    // A phone that looks for the first time has no news.
    assert!(ben.news_at(12).is_empty());

    let bins = rosa.give("", "Bins", &[&ben.id()]);
    rosa.give("", "Rosa's own", &[&rosa.id()]);
    rosa.sync().await;
    ben.sync().await;
    ben.give("", "Ben's own", &[&ben.id()]);
    // At night it waits.
    assert!(ben.news_at(22).is_empty() && ben.news_at(6).is_empty());
    assert_eq!(ben.news_at(7), [(NewsKind::TaskGiven, "Bins".to_owned())]);
    assert!(ben.news_at(8).is_empty());

    // Another name is no news; taken away and given again is.
    rosa.give(&bins, "Bins and paper", &[&ben.id()]);
    rosa.sync().await;
    ben.sync().await;
    assert!(ben.news_at(12).is_empty());
    rosa.give(&bins, "Bins and paper", &[&rosa.id()]);
    rosa.sync().await;
    ben.sync().await;
    assert!(ben.news_at(12).is_empty());
    rosa.give(&bins, "Bins and paper", &[&ben.id()]);
    rosa.sync().await;
    ben.sync().await;
    assert_eq!(ben.news_at(12).len(), 1);
}

#[tokio::test]
async fn grown_ups_hear_of_chores_to_confirm_and_children_do_not() {
    let (family, rosa) = Family::start().await;
    let tom = family.join(&rosa, "Tom", MemberRole::Child).await;
    let mia = family.join(&rosa, "Mia", MemberRole::Child).await;
    let room = rosa.give("", "Tidy up", &[&tom.id()]);
    rosa.sync().await;
    for each in [&rosa, &tom, &mia] {
        each.sync().await;
        assert!(each.news_at(12).is_empty());
    }
    tom.core
        .complete_task(tom.home(), room, tom.id(), TODAY.to_owned())
        .unwrap();
    tom.sync().await;
    for each in [&rosa, &mia] {
        each.sync().await;
    }
    assert_eq!(
        rosa.news_at(12),
        [(NewsKind::ToCheck, "Tidy up".to_owned())]
    );
    assert!(mia.news_at(12).is_empty());
    assert!(tom.news_at(12).is_empty());
}

#[tokio::test]
async fn what_was_seen_in_the_app_is_not_told_again() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    assert!(ben.news_at(12).is_empty());
    rosa.core
        .set_fields(
            rosa.home(),
            "note-1".to_owned(),
            json!({"kind": "note", "text": "Cake!", "author_id": rosa.id()}).to_string(),
        )
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.core.news_seen(ben.home(), TODAY.to_owned()).unwrap();
    assert!(ben.news_at(12).is_empty());
    assert!(rosa.news_at(12).is_empty());
}
