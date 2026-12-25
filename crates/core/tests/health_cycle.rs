//! The cycle diary in the sealed vaults: what a diary says about the weeks to
//! come, two phones writing one day, and a partner who is shared the
//! forecast only.

mod common;

use std::time::Duration;

use common::family::{Family, Member, rosa_and_ben};
use lafamilia_core::{
    CoreError, CycleAccess, CycleDayDraft, CycleOverview, CycleSettings, HealthArea, HealthProblem,
    cycle_symptoms,
};
use lafamilia_model::Day;
use serde_json::json;

fn problem_of<T: std::fmt::Debug>(result: Result<T, CoreError>) -> HealthProblem {
    match result.unwrap_err() {
        CoreError::Health { problem } => problem,
        other => panic!("not a health problem: {other}"),
    }
}

fn is_invalid<T: std::fmt::Debug>(result: Result<T, CoreError>) -> bool {
    matches!(result, Err(CoreError::Invalid { .. }))
}

fn plus(day: &str, n: i64) -> String {
    let day: Day = day.parse().unwrap();
    day.plus_days(n).unwrap().to_string()
}

fn flow(day: &str, flow: u8) -> CycleDayDraft {
    CycleDayDraft {
        day: day.to_owned(),
        flow: Some(flow),
        symptoms: None,
        mood: None,
        centi: None,
        lh: None,
        pregnancy: None,
        note: None,
    }
}

fn blank(day: &str) -> CycleDayDraft {
    CycleDayDraft {
        flow: None,
        ..flow(day, 0)
    }
}

async fn rosa() -> (Family, Member, String) {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    (family, rosa, me)
}

/// A period of `length` days with medium flow from each start.
fn periods(member: &Member, person: &str, starts: &[&str], length: i64) {
    for start in starts {
        for n in 0..length {
            member
                .core
                .save_cycle_day(person.to_owned(), flow(&plus(start, n), 3))
                .unwrap();
        }
    }
}

fn overview(member: &Member, person: &str, today: &str) -> CycleOverview {
    member
        .core
        .cycle_overview(person.to_owned(), today.to_owned())
        .unwrap()
}

const WORKED: [&str; 4] = ["2026-01-01", "2026-01-29", "2026-02-28", "2026-03-27"];

#[tokio::test]
async fn the_worked_example_comes_out_of_the_vault() {
    let (_family, rosa, me) = rosa().await;
    periods(&rosa, &me, &WORKED, 5);
    let o = overview(&rosa, &me, "2026-04-01");
    assert_eq!(o.access, CycleAccess::Owner);
    assert!(o.enabled);
    let rhythm = o.rhythm.unwrap();
    assert_eq!(
        (
            rhythm.typical,
            rhythm.shortest,
            rhythm.longest,
            rhythm.period_days
        ),
        (28, 27, 30, 5)
    );
    let next = o.forecast.unwrap();
    assert_eq!(
        (
            next.earliest.as_str(),
            next.likely.as_str(),
            next.latest.as_str()
        ),
        ("2026-04-23", "2026-04-24", "2026-04-26")
    );
    let fertile = next.fertile.unwrap();
    assert_eq!(
        (fertile.start.as_str(), fertile.end.as_str()),
        ("2026-04-04", "2026-04-13")
    );
    assert!(!next.irregular);
    assert_eq!(next.late_days, 0);
    assert!(next.contraception_notice);

    // Day 6 of the cycle; the period of the 27th is the one that is
    // running (its last day was yesterday), and the one before is over.
    assert_eq!(o.day_of_cycle, Some(6));
    let current = o.current_period.unwrap();
    assert_eq!(
        (current.start.as_str(), current.end.as_str()),
        ("2026-03-27", "2026-03-31")
    );
    assert_eq!(o.last_period.unwrap().start, "2026-02-28");
    let cycles: Vec<(&str, Option<u32>, u32, bool)> = o
        .cycles
        .iter()
        .map(|c| (c.start.as_str(), c.days, c.period_days, c.counted))
        .collect();
    assert_eq!(
        cycles,
        [
            ("2026-03-27", None, 5, false),
            ("2026-02-28", Some(27), 5, true),
            ("2026-01-29", Some(30), 5, true),
            ("2026-01-01", Some(28), 5, true),
        ]
    );
    assert_eq!(o.today, None);
    // A day later the period is over.
    let later = overview(&rosa, &me, "2026-04-03");
    assert!(later.current_period.is_none());
    assert_eq!(later.last_period.unwrap().start, "2026-03-27");
    assert_eq!(later.day_of_cycle, Some(8));

    let days = rosa
        .core
        .cycle_days(me.clone(), "2026-03-25".to_owned(), "2026-04-02".to_owned())
        .unwrap();
    assert_eq!(days.len(), 5);
    assert_eq!((days[0].day.as_str(), days[0].flow), ("2026-03-27", 3));
}

#[tokio::test]
async fn too_few_cycles_say_not_enough_yet_and_a_late_one_is_told_in_days() {
    let (_family, rosa, me) = rosa().await;
    // Nothing yet.
    let none = overview(&rosa, &me, "2026-04-01");
    assert!(none.enabled && none.rhythm.is_none() && none.forecast.is_none());
    assert!(none.cycles.is_empty() && none.day_of_cycle.is_none());
    // One cycle is two periods: still not enough to say anything.
    periods(&rosa, &me, &WORKED[..2], 5);
    let one = overview(&rosa, &me, "2026-02-10");
    assert!(one.rhythm.is_none() && one.forecast.is_none());
    assert_eq!(one.cycles.len(), 2);
    assert_eq!(one.day_of_cycle, Some(13));
    // Two are.
    periods(&rosa, &me, &WORKED[2..3], 5);
    assert!(overview(&rosa, &me, "2026-03-10").forecast.is_some());

    periods(&rosa, &me, &WORKED[3..], 5);
    // Five days after the latest day of the range: late, and the range is
    // where it was.
    let late = overview(&rosa, &me, "2026-05-01").forecast.unwrap();
    assert_eq!(late.late_days, 5);
    assert_eq!(
        (late.earliest.as_str(), late.latest.as_str()),
        ("2026-04-23", "2026-04-26")
    );
    assert_eq!(
        overview(&rosa, &me, "2026-04-26")
            .forecast
            .unwrap()
            .late_days,
        0
    );
}

#[tokio::test]
async fn cycles_that_differ_much_are_irregular() {
    let (_family, rosa, me) = rosa().await;
    periods(&rosa, &me, &["2026-01-01", "2026-01-25", "2026-03-01"], 5);
    let next = overview(&rosa, &me, "2026-03-10").forecast.unwrap();
    assert!(next.irregular);
    assert!(next.contraception_notice);
}

#[tokio::test]
async fn spotting_starts_no_period_and_a_gap_of_two_days_does_not_end_one_but_three_do() {
    let (_family, rosa, me) = rosa().await;
    let save = |day: &str, f: u8| rosa.core.save_cycle_day(me.clone(), flow(day, f)).unwrap();
    for n in 0..5 {
        save(&plus("2026-01-01", n), 3);
    }
    // Two days without flow in the middle: one period of five days.
    for (day, f) in [("2026-01-29", 3), ("2026-01-30", 3), ("2026-02-02", 2)] {
        save(day, f);
    }
    // Spotting before it is not its start.
    for (day, f) in [
        ("2026-02-24", 1),
        ("2026-02-25", 1),
        ("2026-02-26", 4),
        ("2026-02-27", 3),
    ] {
        save(day, f);
    }
    // Three days without flow end it: the second part is a period of its
    // own, and a cycle of four days is none that counts.
    for (day, f) in [("2026-03-26", 3), ("2026-03-30", 3)] {
        save(day, f);
    }
    let o = overview(&rosa, &me, "2026-04-02");
    let cycles: Vec<(&str, Option<u32>, u32, bool)> = o
        .cycles
        .iter()
        .map(|c| (c.start.as_str(), c.days, c.period_days, c.counted))
        .collect();
    assert_eq!(
        cycles,
        [
            ("2026-03-30", None, 1, false),
            ("2026-03-26", Some(4), 1, false),
            ("2026-02-26", Some(28), 2, true),
            ("2026-01-29", Some(28), 5, true),
            ("2026-01-01", Some(28), 5, true),
        ]
    );
    let rhythm = o.rhythm.unwrap();
    assert_eq!(
        (rhythm.typical, rhythm.shortest, rhythm.longest),
        (28, 27, 29)
    );
    // Spotting is still a day of the diary.
    let days = rosa
        .core
        .cycle_days(me.clone(), "2026-02-24".to_owned(), "2026-02-25".to_owned())
        .unwrap();
    assert_eq!(days.iter().map(|d| d.flow).collect::<Vec<_>>(), [1, 1]);
}

#[tokio::test]
async fn a_period_nobody_wrote_down_does_not_stretch_the_rhythm() {
    let (_family, rosa, me) = rosa().await;
    periods(
        &rosa,
        &me,
        &["2025-12-04", "2026-01-01", "2026-03-06", "2026-04-03"],
        4,
    );
    let o = overview(&rosa, &me, "2026-04-10");
    assert_eq!(o.cycles[2].days, Some(64));
    assert!(!o.cycles[2].counted);
    let rhythm = o.rhythm.unwrap();
    assert_eq!((rhythm.shortest, rhythm.longest), (27, 29));
}

#[tokio::test]
async fn two_phones_that_write_one_day_apart_lose_nothing_and_the_later_wins_a_field() {
    let (family, one, me) = rosa().await;
    let two = family.another_phone(&one).await;
    one.sync().await;
    two.sync().await;

    // Neither knows of the other's record of the day.
    one.offline(true);
    two.offline(true);
    let mut first = flow("2026-03-27", 3);
    first.note = Some("from one".to_owned());
    one.core.save_cycle_day(me.clone(), first).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut second = blank("2026-03-27");
    second.mood = Some(4);
    second.symptoms = Some(vec!["cramps".to_owned()]);
    second.note = Some("from two".to_owned());
    two.core.save_cycle_day(me.clone(), second).unwrap();
    one.offline(false);
    two.offline(false);
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    for phone in [&one, &two] {
        let days = phone
            .core
            .cycle_days(me.clone(), "2026-03-27".to_owned(), "2026-03-27".to_owned())
            .unwrap();
        assert_eq!(days.len(), 1);
        let day = &days[0];
        assert_eq!(day.flow, 3);
        assert_eq!(day.mood, 4);
        assert_eq!(day.symptoms, ["cramps"]);
        assert_eq!(day.note, "from two");
    }

    // Now both have the record: edits of different fields go to it and
    // merge field by field; the later edit of one field wins.
    one.offline(true);
    two.offline(true);
    one.core
        .save_cycle_day(me.clone(), flow("2026-03-27", 4))
        .unwrap();
    let mut edit = blank("2026-03-27");
    edit.mood = Some(2);
    two.core.save_cycle_day(me.clone(), edit).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut edit = blank("2026-03-27");
    edit.note = Some("last word".to_owned());
    one.core.save_cycle_day(me.clone(), edit).unwrap();
    one.offline(false);
    two.offline(false);
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    for phone in [&one, &two] {
        let days = phone
            .core
            .cycle_days(me.clone(), "2026-03-27".to_owned(), "2026-03-27".to_owned())
            .unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!((days[0].flow, days[0].mood), (4, 2));
        assert_eq!(days[0].symptoms, ["cramps"]);
        assert_eq!(days[0].note, "last word");
    }
}

/// Two phones made a record of one day. The edit of one field goes into the
/// record with the smallest id and raises its `saved`: what the other
/// record said later must not lose to what the smaller one said before. The
/// ids are random, so several days are tried; in some of them the older
/// Two records of one day are there, and each phone, apart, says something
/// else of it: neither answer is dated anew by the other's edit. Twelve days,
/// since which record comes first is chance.
#[tokio::test]
async fn an_edit_does_not_repeat_what_it_did_not_change() {
    let (family, one, me) = rosa().await;
    let two = family.another_phone(&one).await;
    one.sync().await;
    two.sync().await;
    let days: Vec<String> = (1..=12).map(|day| format!("2026-03-{day:02}")).collect();
    one.offline(true);
    two.offline(true);
    for day in &days {
        one.core.save_cycle_day(me.clone(), flow(day, 2)).unwrap();
        two.core.save_cycle_day(me.clone(), flow(day, 3)).unwrap();
    }
    for phone in [&one, &two, &one, &two] {
        phone.offline(false);
        phone.sync().await;
    }
    one.offline(true);
    two.offline(true);
    for day in &days {
        one.core.save_cycle_day(me.clone(), flow(day, 4)).unwrap();
        let mut mood = blank(day);
        mood.mood = Some(5);
        two.core.save_cycle_day(me.clone(), mood).unwrap();
    }
    for phone in [&one, &two, &one, &two] {
        phone.offline(false);
        phone.sync().await;
    }
    for phone in [&one, &two] {
        for day in phone
            .core
            .cycle_days(me.clone(), days[0].clone(), days[11].clone())
            .unwrap()
        {
            assert_eq!((day.flow, day.mood), (4, 5), "{}", day.day);
        }
    }
}

/// note sits in the smaller record.
#[tokio::test]
async fn an_edit_of_one_field_keeps_the_newer_answer_of_another_phone() {
    let (family, one, me) = rosa().await;
    let two = family.another_phone(&one).await;
    one.sync().await;
    two.sync().await;
    let days: Vec<String> = (0..12).map(|n| plus("2026-03-01", n)).collect();
    one.offline(true);
    two.offline(true);
    for day in &days {
        let mut older = flow(day, 1);
        older.note = Some("older".to_owned());
        older.mood = Some(1);
        one.core.save_cycle_day(me.clone(), older).unwrap();
    }
    std::thread::sleep(Duration::from_millis(5));
    for day in &days {
        let mut newer = blank(day);
        newer.note = Some("newer".to_owned());
        newer.mood = Some(5);
        two.core.save_cycle_day(me.clone(), newer).unwrap();
    }
    one.offline(false);
    two.offline(false);
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    // Both phones now edit the flow only, one after the other.
    std::thread::sleep(Duration::from_millis(5));
    for day in &days {
        one.core.save_cycle_day(me.clone(), flow(day, 4)).unwrap();
    }
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    for phone in [&one, &two] {
        let shown = phone
            .core
            .cycle_days(me.clone(), days[0].clone(), days[11].clone())
            .unwrap();
        assert_eq!(shown.len(), days.len());
        for day in shown {
            assert_eq!(
                (day.flow, day.mood, day.note.as_str()),
                (4, 5, "newer"),
                "{}",
                day.day
            );
        }
    }
}

/// The settings are one answer: whoever said it last is believed, whatever
/// the ids of the records are.
#[tokio::test]
async fn the_later_answer_about_the_diary_wins_on_both_phones() {
    let (family, one, me) = rosa().await;
    let two = family.another_phone(&one).await;
    one.sync().await;
    two.sync().await;
    one.offline(true);
    two.offline(true);
    one.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    two.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: false })
        .unwrap();
    one.offline(false);
    two.offline(false);
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    for phone in [&one, &two] {
        assert!(!phone.core.cycle_settings(me.clone()).unwrap().enabled);
    }
    std::thread::sleep(Duration::from_millis(5));
    one.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    for phone in [&one, &two] {
        assert!(phone.core.cycle_settings(me.clone()).unwrap().enabled);
    }
}

#[tokio::test]
async fn a_forecast_reader_holds_no_key_for_the_cycle_and_sees_no_symptoms_or_fertile_days() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    periods(&rosa, &me, &WORKED, 5);
    let mut private = blank("2026-03-28");
    private.symptoms = Some(vec!["cramps".to_owned()]);
    private.mood = Some(2);
    private.pregnancy = Some("negative".to_owned());
    private.note = Some("secret words".to_owned());
    rosa.core.save_cycle_day(me.clone(), private).unwrap();

    // Not shared yet: nothing is written for anybody.
    let forecast = rosa.core.vault_of(&me, HealthArea::CycleForecast).unwrap();
    assert!(
        rosa.core
            .vault_records(&forecast)
            .unwrap()
            .records
            .is_empty()
    );

    rosa.share(&me, HealthArea::CycleForecast, &ben).await;
    // Shared: the forecast is there at once, with these fields and no other.
    let held = rosa.core.vault_records(&forecast).unwrap().records;
    let record = held
        .iter()
        .find(|entry| entry.fields["kind"] == "cycle_forecast")
        .unwrap();
    let mut fields: Vec<&str> = record.fields.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "kind",
            "last_start",
            "longest",
            "period_days",
            "shortest",
            "typical"
        ]
    );
    assert_eq!(record.fields["last_start"], json!("2026-03-27"));
    assert!(!format!("{held:?}").contains("secret"));

    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();

    // Ben's phone has the forecast vault of Rosa and none other.
    let vaults: Vec<_> = ben
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|vault| vault.person_id == me)
        .collect();
    assert_eq!(
        vaults.iter().map(|v| v.area).collect::<Vec<_>>(),
        [Some(HealthArea::CycleForecast)]
    );
    assert_eq!(
        problem_of(ben.core.vault_of(&me, HealthArea::Cycle)),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(ben.core.cycle_days(
            me.clone(),
            "2026-03-01".to_owned(),
            "2026-03-31".to_owned()
        )),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(ben.core.cycle_settings(me.clone())),
        HealthProblem::NotAllowed
    );

    let theirs = overview(&ben, &me, "2026-04-01");
    assert_eq!(theirs.access, CycleAccess::ForecastReader);
    assert!(theirs.enabled);
    let next = theirs.forecast.unwrap();
    assert_eq!(
        (
            next.earliest.as_str(),
            next.likely.as_str(),
            next.latest.as_str()
        ),
        ("2026-04-23", "2026-04-24", "2026-04-26")
    );
    assert!(next.fertile.is_none());
    assert!(next.contraception_notice);
    assert!(theirs.today.is_none() && theirs.cycles.is_empty());
    assert_eq!(theirs.rhythm.unwrap().typical, 28);
    assert_eq!(theirs.day_of_cycle, Some(6));
    assert_eq!(theirs.current_period.unwrap().start, "2026-03-27");
    // Nothing of the diary is in what Ben holds.
    let on_ben = ben.core.vault_of(&me, HealthArea::CycleForecast).unwrap();
    let text = format!(
        "{:?}",
        ben.core.vault_records(&on_ben).unwrap().records[0].fields
    );
    for word in [
        "cramps",
        "secret",
        "mood",
        "pregnancy",
        "fertile",
        "negative",
    ] {
        assert!(!text.contains(word), "{word}");
    }
    // Ben cannot write the forecast, and the forecast is not his to see
    // again after it is taken back.
    assert_eq!(
        problem_of(ben.core.save_cycle_day(me.clone(), flow("2026-04-01", 3))),
        HealthProblem::NotAllowed
    );

    // A new period moves the forecast while he is shared.
    periods(&rosa, &me, &["2026-04-24"], 5);
    rosa.sync().await;
    ben.sync().await;
    let moved = overview(&ben, &me, "2026-04-29");
    assert_eq!(moved.current_period.unwrap().start, "2026-04-24");
    assert_eq!(moved.forecast.unwrap().earliest, "2026-05-21");
}

#[tokio::test]
async fn the_forecast_is_not_written_while_nobody_is_shared_and_not_when_the_diary_is_off() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    periods(&rosa, &me, &WORKED, 5);
    rosa.share(&me, HealthArea::CycleForecast, &ben).await;
    let forecast = rosa.core.vault_of(&me, HealthArea::CycleForecast).unwrap();
    let last_start = |rosa: &Member| {
        rosa.core
            .vault_records(&forecast)
            .unwrap()
            .records
            .into_iter()
            .find(|entry| entry.fields["kind"] == "cycle_forecast")
            .map(|entry| entry.fields["last_start"].clone())
    };
    assert_eq!(last_start(&rosa), Some(json!("2026-03-27")));

    // Turned off: the forecast is taken back.
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: false })
        .unwrap();
    assert_eq!(last_start(&rosa), None);
    // And not written while it is off.
    assert!(is_invalid(
        rosa.core.save_cycle_day(me.clone(), flow("2026-04-24", 3))
    ));
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    assert_eq!(last_start(&rosa), Some(json!("2026-03-27")));

    // Unshared: edits no longer reach the forecast vault.
    rosa.core
        .health_unshare(me.clone(), HealthArea::CycleForecast, ben.id())
        .await
        .unwrap();
    periods(&rosa, &me, &["2026-04-24"], 5);
    assert_eq!(last_start(&rosa), Some(json!("2026-03-27")));
    assert_eq!(overview(&rosa, &me, "2026-05-01").current_period, None);
}

#[tokio::test]
async fn somebody_who_is_shared_everything_reads_the_diary_with_the_fertile_days_and_cannot_write()
{
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    periods(&rosa, &me, &WORKED, 5);
    let mut today = blank("2026-04-01");
    today.mood = Some(3);
    rosa.core.save_cycle_day(me.clone(), today).unwrap();
    rosa.share(&me, HealthArea::Cycle, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();

    let theirs = overview(&ben, &me, "2026-04-01");
    assert_eq!(theirs.access, CycleAccess::FullReader);
    assert!(theirs.forecast.unwrap().fertile.is_some());
    assert_eq!(theirs.today.unwrap().mood, 3);
    assert_eq!(theirs.cycles.len(), 4);
    assert_eq!(
        problem_of(ben.core.save_cycle_day(me.clone(), flow("2026-04-02", 3))),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(
            ben.core
                .save_cycle_settings(me, CycleSettings { enabled: false })
        ),
        HealthProblem::NotAllowed
    );
}

#[tokio::test]
async fn the_diary_is_off_until_turned_on_and_what_is_wrong_is_refused() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    assert!(!rosa.core.cycle_settings(me.clone()).unwrap().enabled);
    assert!(is_invalid(
        rosa.core.save_cycle_day(me.clone(), flow("2026-04-01", 3))
    ));
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    assert!(rosa.core.cycle_settings(me.clone()).unwrap().enabled);

    let save = |f: &dyn Fn(&mut CycleDayDraft)| {
        let mut draft = blank("2026-04-01");
        draft.mood = Some(3);
        f(&mut draft);
        rosa.core.save_cycle_day(me.clone(), draft)
    };
    assert!(save(&|_| {}).is_ok());
    assert!(is_invalid(save(&|d| d.flow = Some(5))));
    assert!(is_invalid(save(&|d| d.mood = Some(6))));
    assert!(is_invalid(save(&|d| d.centi = Some(2999))));
    assert!(is_invalid(save(&|d| d.centi = Some(4501))));
    assert!(is_invalid(save(&|d| d.lh = Some("maybe".to_owned()))));
    assert!(is_invalid(save(&|d| d.pregnancy = Some("yes".to_owned()))));
    assert!(is_invalid(save(
        &|d| d.symptoms = Some(vec!["sneezing".to_owned()])
    )));
    assert!(is_invalid(save(&|d| d.note = Some("x".repeat(501)))));
    assert!(is_invalid(save(&|d| d.day = "1.4.2026".to_owned())));
    assert!(is_invalid(save(&|d| d.day = "2026-02-30".to_owned())));
    assert!(is_invalid(
        rosa.core.save_cycle_day(me.clone(), blank("2026-04-01"))
    ));
    assert!(save(&|d| d.centi = Some(3650)).is_ok());
    assert!(save(&|d| d.lh = Some("positive".to_owned())).is_ok());
    assert!(!cycle_symptoms().is_empty());

    // Taking a value back: the draft says empty, not nothing.
    let mut back = blank("2026-04-01");
    back.mood = Some(0);
    back.centi = Some(0);
    back.lh = Some(String::new());
    rosa.core.save_cycle_day(me.clone(), back).unwrap();
    // The day says nothing any more.
    let days = rosa
        .core
        .cycle_days(me.clone(), "2026-04-01".to_owned(), "2026-04-01".to_owned())
        .unwrap();
    assert!(days.is_empty());
    assert!(is_invalid(rosa.core.cycle_days(
        me.clone(),
        "2026-04-02".to_owned(),
        "2026-04-01".to_owned()
    )));

    rosa.core
        .save_cycle_day(me.clone(), flow("2026-04-05", 2))
        .unwrap();
    rosa.core
        .delete_cycle_day(me.clone(), "2026-04-05".to_owned())
        .unwrap();
    assert!(is_invalid(
        rosa.core
            .delete_cycle_day(me.clone(), "2026-04-05".to_owned())
    ));
}

#[tokio::test]
async fn a_malformed_day_is_left_out_and_a_locked_phone_says_so() {
    let (_family, rosa, me) = rosa().await;
    periods(&rosa, &me, &WORKED[..1], 5);
    let vault = rosa.core.vault_of(&me, HealthArea::Cycle).unwrap();
    for fields in [
        vec![
            ("kind", json!("cycle_day")),
            ("day", json!("not a day")),
            ("flow", json!(3)),
        ],
        vec![
            ("kind", json!("cycle_day")),
            ("day", json!("2026-01-03")),
            ("flow", json!("heavy")),
        ],
        vec![("kind", json!("cycle_day")), ("day", json!(7))],
        vec![
            ("kind", json!("cycle_day")),
            ("day", json!("2026-01-04")),
            ("flow", json!(99)),
            ("symptoms", json!("cramps")),
        ],
        vec![("kind", json!("cycle_forecast")), ("last_start", json!(5))],
    ] {
        rosa.core
            .vault_put(
                &vault,
                &rosa.core.new_record_id().unwrap(),
                fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            )
            .unwrap();
    }
    let o = overview(&rosa, &me, "2026-01-10");
    assert_eq!(o.cycles.len(), 1);
    assert_eq!(
        rosa.core
            .cycle_days(me.clone(), "2026-01-01".to_owned(), "2026-01-31".to_owned())
            .unwrap()
            .len(),
        5
    );
    rosa.core.health_lock();
    assert_eq!(
        problem_of(
            rosa.core
                .cycle_overview(me.clone(), "2026-01-10".to_owned())
        ),
        HealthProblem::Locked
    );
    assert_eq!(
        problem_of(rosa.core.save_cycle_day(me, flow("2026-01-10", 3))),
        HealthProblem::Locked
    );
}
