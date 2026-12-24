//! Tasks and routines on one phone: what is due, whose turn it is, what
//! doing them earns, and what two phones that work apart add up to.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{
    Core, CoreError, RepeatRule, RoutineDraft, StepDraft, TaskDraft, TaskInfo, TaskState,
};
use serde_json::{Value, json};

const SPACE: &str = "home";

fn space() -> String {
    SPACE.to_owned()
}

fn day(date: &str) -> String {
    date.to_owned()
}

/// A household of one phone, with a kitchen.
struct House {
    _phone: Phone,
    core: Arc<Core>,
    kitchen: String,
}

impl House {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        let kitchen = core
            .add_room(space(), "Küche".to_owned(), 0, "medium".to_owned())
            .unwrap();
        Self {
            _phone: phone,
            core,
            kitchen,
        }
    }

    fn save(&self, draft: TaskDraft) -> String {
        self.core
            .save_task(space(), draft, day("2026-12-21"))
            .unwrap()
    }

    fn info(&self, task: &str, today: &str) -> TaskInfo {
        self.core
            .task(space(), task.to_owned(), day(today))
            .unwrap()
    }

    fn state(&self, task: &str, today: &str) -> TaskState {
        self.info(task, today).state
    }

    fn complete(&self, task: &str, person: &str, today: &str) -> String {
        self.core
            .complete_task(space(), task.to_owned(), person.to_owned(), day(today))
            .unwrap()
    }

    fn balance(&self, person: &str) -> i32 {
        self.core
            .rewards(space(), vec![person.to_owned()], day("2026-12-24"))
            .unwrap()[0]
            .balance
    }

    fn kind_count(&self, kind: &str) -> usize {
        self.core
            .records(space())
            .unwrap()
            .iter()
            .filter(|record| {
                let fields: Value = serde_json::from_str(&record.fields_json).unwrap();
                fields["kind"] == kind
            })
            .count()
    }
}

fn draft(name: &str) -> TaskDraft {
    TaskDraft {
        id: String::new(),
        name: name.to_owned(),
        note: String::new(),
        room: None,
        day: None,
        time: None,
        repeat: RepeatRule::Never,
        who: Vec::new(),
        rotates: false,
        points: 0,
        check: false,
        steps: Vec::new(),
    }
}

fn weekly(name: &str, start: &str) -> TaskDraft {
    TaskDraft {
        day: Some(start.to_owned()),
        repeat: RepeatRule::Weeks {
            every: 1,
            on: Vec::new(),
        },
        ..draft(name)
    }
}

fn daily(name: &str, start: &str) -> TaskDraft {
    TaskDraft {
        day: Some(start.to_owned()),
        repeat: RepeatRule::Days { every: 1 },
        ..draft(name)
    }
}

fn step(id: &str, name: &str) -> StepDraft {
    StepDraft {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}

fn people(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn names(list: &[TaskInfo]) -> Vec<&str> {
    list.iter().map(|task| task.name.as_str()).collect()
}

#[test]
fn a_weekly_task_is_upcoming_then_due_then_overdue() {
    let house = House::new();
    let task = house.save(weekly("Bad putzen", "2026-12-21"));
    let early = house.info(&task, "2026-12-19");
    assert_eq!(early.state, TaskState::Upcoming);
    assert_eq!(early.days_left, Some(2));
    assert_eq!(early.due.as_deref(), Some("2026-12-21"));
    let due = house.info(&task, "2026-12-21");
    assert_eq!((due.state, due.days_left), (TaskState::Today, Some(0)));
    let late = house.info(&task, "2026-12-23");
    assert_eq!((late.state, late.days_left), (TaskState::Overdue, Some(-2)));
}

#[test]
fn missed_weeks_do_not_pile_up_and_a_late_completion_counts_for_the_due_day() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 5,
        ..weekly("Bad putzen", "2026-12-01")
    });
    let late = house.info(&task, "2026-12-24");
    assert_eq!(late.due.as_deref(), Some("2026-12-22"));
    assert_eq!(late.days_left, Some(-2));
    let done = house.complete(&task, "ann", "2026-12-24");
    let after = house.info(&task, "2026-12-24");
    assert_eq!(after.state, TaskState::Upcoming);
    assert_eq!(after.due.as_deref(), Some("2026-12-29"));
    let last = after.last.unwrap();
    assert_eq!(last.id, done);
    assert_eq!(last.day.as_deref(), Some("2026-12-22"));
    assert_eq!(after.done_today.unwrap().id, done);
}

#[test]
fn a_task_that_repeats_after_it_is_done_counts_from_the_day_it_was_done() {
    let house = House::new();
    let task = house.save(TaskDraft {
        day: Some("2026-12-01".to_owned()),
        repeat: RepeatRule::AfterDone { days: 10 },
        ..draft("Fenster")
    });
    assert_eq!(house.state(&task, "2026-12-05"), TaskState::Overdue);
    house.complete(&task, "ann", "2026-12-05");
    let after = house.info(&task, "2026-12-06");
    assert_eq!(after.state, TaskState::Upcoming);
    assert_eq!(after.due.as_deref(), Some("2026-12-15"));
    assert_eq!(house.state(&task, "2026-12-15"), TaskState::Today);
}

#[test]
fn a_task_without_a_day_is_open_until_it_is_done() {
    let house = House::new();
    let task = house.save(draft("Keller aufräumen"));
    let open = house.info(&task, "2026-12-24");
    assert_eq!(open.state, TaskState::Whenever);
    assert_eq!((open.due, open.days_left), (None, None));
    house.complete(&task, "ann", "2026-12-24");
    assert_eq!(house.state(&task, "2027-02-01"), TaskState::Done);
}

#[test]
fn a_repeat_without_a_day_starts_today() {
    let house = House::new();
    let task = house.save(TaskDraft {
        repeat: RepeatRule::Days { every: 3 },
        ..draft("Blumen")
    });
    assert_eq!(
        house.info(&task, "2026-12-21").day.as_deref(),
        Some("2026-12-21")
    );
    assert_eq!(house.state(&task, "2026-12-21"), TaskState::Today);
}

#[test]
fn nothing_is_completed_that_is_not_open() {
    let house = House::new();
    let finished = house.save(TaskDraft {
        day: Some("2026-12-21".to_owned()),
        ..draft("Einmalig")
    });
    house.complete(&finished, "ann", "2026-12-21");
    let waiting = house.save(TaskDraft {
        check: true,
        ..weekly("Zur Kontrolle", "2026-12-21")
    });
    house.complete(&waiting, "ann", "2026-12-21");
    let paused = house.save(daily("Pausiert", "2026-12-21"));
    house
        .core
        .pause_task(space(), paused.clone(), Some("2027-01-05".to_owned()))
        .unwrap();
    for task in [&finished, &waiting, &paused] {
        assert!(matches!(
            house
                .core
                .complete_task(space(), task.clone(), "ann".to_owned(), day("2026-12-24")),
            Err(CoreError::Invalid { .. })
        ));
    }
    let info = house.info(&paused, "2026-12-24");
    assert_eq!(info.state, TaskState::Paused);
    assert_eq!(info.paused_until.as_deref(), Some("2027-01-05"));
    // The pause ends by itself, or when somebody ends it.
    assert_eq!(house.state(&paused, "2027-01-05"), TaskState::Today);
    house
        .core
        .pause_task(space(), paused.clone(), None)
        .unwrap();
    assert_eq!(house.state(&paused, "2026-12-24"), TaskState::Today);
    assert!(matches!(
        house
            .core
            .pause_task(space(), paused, Some("tomorrow".to_owned())),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn skipping_counts_as_done_and_earns_nothing() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 8,
        ..weekly("Garage", "2026-12-21")
    });
    let skipped = house
        .core
        .skip_task(space(), task.clone(), "ann".to_owned(), day("2026-12-21"))
        .unwrap();
    let info = house.info(&task, "2026-12-21");
    assert_eq!(info.state, TaskState::Upcoming);
    let last = info.last.unwrap();
    assert_eq!((last.id, last.skipped), (skipped, true));
    assert_eq!(house.balance("ann"), 0);
}

#[test]
fn the_turn_passes_on_skips_those_away_and_lets_anybody_step_in() {
    let house = House::new();
    let task = house.save(TaskDraft {
        who: people(&["ann", "ben", "cy"]),
        rotates: true,
        points: 3,
        ..daily("Spülmaschine", "2026-12-21")
    });
    let turn = |today: &str| house.info(&task, today).turn;
    assert_eq!(turn("2026-12-21").as_deref(), Some("ann"));
    // Ben steps in for Ann: the turn goes on from him.
    house.complete(&task, "ben", "2026-12-21");
    assert_eq!(turn("2026-12-22").as_deref(), Some("cy"));
    house.complete(&task, "cy", "2026-12-22");
    assert_eq!(turn("2026-12-23").as_deref(), Some("ann"));
    house.complete(&task, "ann", "2026-12-23");
    assert_eq!(turn("2026-12-24").as_deref(), Some("ben"));
    // Ben is away on the 24th: Cy has it.
    let away = house
        .core
        .save_away(
            space(),
            "ben".to_owned(),
            day("2026-12-24"),
            day("2026-12-24"),
        )
        .unwrap();
    assert_eq!(turn("2026-12-24").as_deref(), Some("cy"));
    house.core.delete_away(space(), away).unwrap();
    assert_eq!(turn("2026-12-24").as_deref(), Some("ben"));
    // A skip does not move the turn.
    house
        .core
        .skip_task(space(), task.clone(), "cy".to_owned(), day("2026-12-24"))
        .unwrap();
    assert_eq!(turn("2026-12-25").as_deref(), Some("ben"));
}

#[test]
fn when_everybody_is_away_the_turn_is_as_if_nobody_were() {
    let house = House::new();
    let task = house.save(TaskDraft {
        who: people(&["ann", "ben"]),
        rotates: true,
        ..daily("Müll", "2026-12-21")
    });
    for person in ["ann", "ben"] {
        house
            .core
            .save_away(
                space(),
                person.to_owned(),
                day("2026-12-20"),
                day("2026-12-31"),
            )
            .unwrap();
    }
    assert_eq!(house.info(&task, "2026-12-21").turn.as_deref(), Some("ann"));
}

#[test]
fn a_task_that_is_not_rotated_is_anybodys_among_those_listed() {
    let house = House::new();
    let anyone = house.save(daily("Alle", "2026-12-21"));
    let two = house.save(TaskDraft {
        who: people(&["ann", "ben"]),
        ..daily("Zwei", "2026-12-21")
    });
    let cy = house
        .core
        .my_day(space(), "cy".to_owned(), day("2026-12-21"))
        .unwrap();
    assert_eq!(names(&cy.tasks), ["Alle"]);
    assert_eq!(names(&cy.others), ["Zwei"]);
    let ben = house
        .core
        .my_day(space(), "ben".to_owned(), day("2026-12-21"))
        .unwrap();
    assert_eq!(names(&ben.tasks), ["Alle", "Zwei"]);
    assert!(house.info(&anyone, "2026-12-21").turn.is_none());
    assert!(house.info(&two, "2026-12-21").turn.is_none());
}

#[test]
fn steps_reset_with_every_occurrence_and_follow_the_draft() {
    let house = House::new();
    let task = house.save(TaskDraft {
        steps: vec![step("", "Saugen"), step("", "Wischen")],
        ..weekly("Wohnzimmer", "2026-12-21")
    });
    let steps = house.info(&task, "2026-12-21").steps;
    assert_eq!(
        steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["Saugen", "Wischen"]
    );
    assert!(steps.iter().all(|s| !s.done));
    house
        .core
        .set_step(space(), steps[0].id.clone(), true, day("2026-12-21"))
        .unwrap();
    assert!(house.info(&task, "2026-12-21").steps[0].done);
    house.complete(&task, "ann", "2026-12-21");
    // The next week's occurrence starts with nothing ticked.
    assert!(
        house
            .info(&task, "2026-12-28")
            .steps
            .iter()
            .all(|s| !s.done)
    );
    house
        .core
        .set_step(space(), steps[0].id.clone(), true, day("2026-12-28"))
        .unwrap();
    house
        .core
        .set_step(space(), steps[0].id.clone(), false, day("2026-12-28"))
        .unwrap();
    assert!(!house.info(&task, "2026-12-28").steps[0].done);

    // Reorder, rename, drop one and add one.
    let id = task.clone();
    house
        .core
        .save_task(
            space(),
            TaskDraft {
                id,
                steps: vec![step("", "Fenster"), step(&steps[1].id, "Boden wischen")],
                ..weekly("Wohnzimmer", "2026-12-21")
            },
            day("2026-12-24"),
        )
        .unwrap();
    let after = house.info(&task, "2026-12-28").steps;
    assert_eq!(
        after.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["Fenster", "Boden wischen"]
    );
    assert_eq!(after[1].id, steps[1].id);
    assert_eq!(house.kind_count("step"), 2);
    // A step of another task cannot be named.
    let other = house.save(draft("Anderes"));
    assert!(matches!(
        house.core.save_task(
            space(),
            TaskDraft {
                id: other,
                steps: vec![step(&steps[1].id, "x")],
                ..draft("Anderes")
            },
            day("2026-12-24"),
        ),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn a_task_that_needs_a_check_earns_once_confirmed() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 10,
        check: true,
        ..weekly("Zimmer", "2026-12-21")
    });
    let done = house.complete(&task, "ann", "2026-12-21");
    let info = house.info(&task, "2026-12-21");
    assert_eq!(info.state, TaskState::Waiting);
    assert!(info.last.unwrap().waiting);
    assert_eq!(house.balance("ann"), 0);
    let waiting = house.core.to_check(space()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        (
            waiting[0].done.as_str(),
            waiting[0].by.as_str(),
            waiting[0].points
        ),
        (done.as_str(), "ann", 10)
    );
    house
        .core
        .check_task(space(), done.clone(), "mama".to_owned(), true)
        .unwrap();
    assert_eq!(house.balance("ann"), 10);
    assert_eq!(house.state(&task, "2026-12-21"), TaskState::Upcoming);
    assert!(house.core.to_check(space()).unwrap().is_empty());
    // It was decided; deciding again is refused.
    assert!(matches!(
        house
            .core
            .check_task(space(), done, "mama".to_owned(), false),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn a_refused_completion_opens_the_task_again_and_earns_nothing() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 10,
        check: true,
        ..weekly("Zimmer", "2026-12-21")
    });
    let done = house.complete(&task, "ann", "2026-12-21");
    house
        .core
        .check_task(space(), done, "mama".to_owned(), false)
        .unwrap();
    assert_eq!(house.state(&task, "2026-12-21"), TaskState::Today);
    assert_eq!(house.balance("ann"), 0);
    assert!(house.core.to_check(space()).unwrap().is_empty());
    let again = house.complete(&task, "ann", "2026-12-21");
    house
        .core
        .check_task(space(), again, "mama".to_owned(), true)
        .unwrap();
    assert_eq!(house.balance("ann"), 10);
    // A task without a check has nothing to confirm.
    let plain = house.save(daily("Plain", "2026-12-21"));
    let made = house.complete(&plain, "ann", "2026-12-21");
    assert!(matches!(
        house
            .core
            .check_task(space(), made, "mama".to_owned(), true),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn points_are_those_the_task_had_when_it_was_done() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 4,
        ..daily("Tisch", "2026-12-21")
    });
    house.complete(&task, "ann", "2026-12-21");
    house
        .core
        .save_task(
            space(),
            TaskDraft {
                id: task.clone(),
                points: 9,
                ..daily("Tisch", "2026-12-21")
            },
            day("2026-12-22"),
        )
        .unwrap();
    house.complete(&task, "ann", "2026-12-22");
    assert_eq!(house.balance("ann"), 13);
}

#[test]
fn two_phones_that_do_the_same_day_apart_earn_once() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 5,
        ..daily("Katze füttern", "2026-12-21")
    });
    let mine = house.complete(&task, "ann", "2026-12-24");
    // Ben's phone did it earlier, without a network, and it arrives now.
    let theirs = house.core.new_record_id().unwrap();
    for (field, value) in [
        ("kind", json!("done")),
        ("task", json!(task)),
        ("by", json!("ben")),
        ("at", json!(1)),
        ("day", json!("2026-12-24")),
        ("points", json!(5)),
        ("skipped", json!(false)),
        ("checked_by", json!("")),
        ("refused", json!(false)),
        ("on", json!("2026-12-24")),
    ] {
        house
            .core
            .set_field(space(), theirs.clone(), field.to_owned(), value.to_string())
            .unwrap();
    }
    assert_eq!(house.balance("ben"), 5);
    assert_eq!(house.balance("ann"), 0);
    let efforts = house
        .core
        .effort(space(), people(&["ann", "ben"]), day("2026-12-24"))
        .unwrap();
    assert_eq!((efforts[0].points, efforts[0].tasks), (0, 0));
    assert_eq!((efforts[1].points, efforts[1].tasks), (5, 1));
    // Taking the earlier back leaves the other.
    house.core.reopen_task(space(), theirs).unwrap();
    assert_eq!(house.balance("ann"), 5);
    assert_eq!(house.info(&task, "2026-12-24").last.unwrap().id, mine);
}

#[test]
fn a_reopened_completion_opens_the_task_and_takes_the_points_back() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 6,
        ..weekly("Bad", "2026-12-21")
    });
    let done = house.complete(&task, "ann", "2026-12-21");
    assert_eq!(house.balance("ann"), 6);
    house.core.reopen_task(space(), done.clone()).unwrap();
    assert_eq!(house.state(&task, "2026-12-21"), TaskState::Today);
    assert_eq!(house.balance("ann"), 0);
    assert!(matches!(
        house.core.reopen_task(space(), done),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn payouts_and_bonuses_move_the_balance() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 20,
        ..daily("Hof", "2026-12-21")
    });
    house.complete(&task, "ann", "2026-12-24");
    let paid = house
        .core
        .pay_out(space(), "ann".to_owned(), 15, "Eis".to_owned())
        .unwrap();
    let bonus = house
        .core
        .pay_out(space(), "ann".to_owned(), -5, "Lob".to_owned())
        .unwrap();
    let rewards = house
        .core
        .rewards(space(), people(&["ann", "ben"]), day("2026-12-24"))
        .unwrap();
    assert_eq!(rewards[0].balance, 20 - 15 + 5);
    assert_eq!(rewards[0].week, 20);
    assert_eq!((rewards[1].balance, rewards[1].entries.len()), (0, 0));
    let entries = &rewards[0].entries;
    assert_eq!(entries.len(), 3);
    let by_id = |id: &str| entries.iter().find(|entry| entry.id == id).unwrap();
    assert_eq!(
        (by_id(&paid).points, by_id(&paid).text.as_str()),
        (-15, "Eis")
    );
    assert_eq!(
        (by_id(&bonus).points, by_id(&bonus).text.as_str()),
        (5, "Lob")
    );
    assert!(entries.windows(2).all(|pair| pair[0].at >= pair[1].at));
    // The week counts seven days, today included.
    let later = house
        .core
        .rewards(space(), people(&["ann"]), day("2026-12-31"))
        .unwrap();
    assert_eq!(later[0].week, 0);
    assert_eq!(later[0].balance, 10);
    for points in [0, 100_001] {
        assert!(matches!(
            house
                .core
                .pay_out(space(), "ann".to_owned(), points, String::new()),
            Err(CoreError::Invalid { .. })
        ));
    }
}

#[test]
fn the_day_lists_what_is_mine_in_order_and_what_is_for_others() {
    let house = House::new();
    house.save(TaskDraft {
        who: people(&["ann"]),
        day: Some("2026-12-20".to_owned()),
        ..draft("Überfällig")
    });
    house.save(TaskDraft {
        time: Some("09:00".to_owned()),
        ..daily("B um neun", "2026-12-24")
    });
    house.save(TaskDraft {
        time: Some("08:00".to_owned()),
        day: Some("2026-12-24".to_owned()),
        ..draft("A um acht")
    });
    house.save(daily("Ohne Zeit", "2026-12-24"));
    house.save(draft("Irgendwann"));
    house.save(weekly("Morgen", "2026-12-25"));
    house.save(TaskDraft {
        who: people(&["ben"]),
        ..daily("Bens", "2026-12-24")
    });
    house.save(TaskDraft {
        who: people(&["ben", "ann"]),
        rotates: true,
        ..daily("Reihum", "2026-12-24")
    });
    let paused = house.save(daily("Pause", "2026-12-24"));
    house
        .core
        .pause_task(space(), paused, Some("2027-01-01".to_owned()))
        .unwrap();

    let mine = house
        .core
        .my_day(space(), "ann".to_owned(), day("2026-12-24"))
        .unwrap();
    assert_eq!(
        names(&mine.tasks),
        [
            "Überfällig",
            "A um acht",
            "B um neun",
            "Ohne Zeit",
            "Irgendwann"
        ]
    );
    // Ben is first in the rotation, so it is his; Bens is only his.
    assert_eq!(names(&mine.others), ["Bens", "Reihum"]);
    assert!(mine.done.is_empty());
    assert_eq!(mine.to_check, 0);

    // What Ann does moves into her done list.
    let overdue = mine.tasks[0].id.clone();
    house.complete(&overdue, "ann", "2026-12-24");
    let after = house
        .core
        .my_day(space(), "ann".to_owned(), day("2026-12-24"))
        .unwrap();
    assert_eq!(names(&after.done), ["Überfällig"]);
    assert_eq!(after.tasks.len(), mine.tasks.len() - 1);
}

#[test]
fn the_forecast_walks_the_rotation_from_the_current_turn_around_those_away() {
    let house = House::new();
    let task = house.save(TaskDraft {
        who: people(&["ann", "ben", "cy"]),
        rotates: true,
        points: 2,
        ..daily("Spülmaschine", "2026-12-24")
    });
    house.save(daily("Ohne Reihum", "2026-12-24"));
    house
        .core
        .save_away(
            space(),
            "ann".to_owned(),
            day("2026-12-27"),
            day("2026-12-27"),
        )
        .unwrap();
    let turns = house.core.turns(space(), day("2026-12-24"), 4).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(
        (turns[0].task.as_str(), turns[0].points),
        (task.as_str(), 2)
    );
    let walked: Vec<(&str, &str)> = turns[0]
        .turns
        .iter()
        .map(|turn| (turn.day.as_str(), turn.person.as_str()))
        .collect();
    // Ann would be next on the 27th, but she is away.
    assert_eq!(
        walked,
        [
            ("2026-12-24", "ann"),
            ("2026-12-25", "ben"),
            ("2026-12-26", "cy"),
            ("2026-12-27", "ben"),
        ]
    );
    let none = house.core.turns(space(), day("2026-12-24"), 0).unwrap();
    assert!(none.is_empty());
}

#[test]
fn the_forecast_passes_over_somebody_who_is_away() {
    let house = House::new();
    house.save(TaskDraft {
        who: people(&["ann", "ben", "cy"]),
        rotates: true,
        ..daily("Spülmaschine", "2026-12-24")
    });
    house
        .core
        .save_away(
            space(),
            "ben".to_owned(),
            day("2026-12-25"),
            day("2026-12-25"),
        )
        .unwrap();
    let turns = house.core.turns(space(), day("2026-12-24"), 3).unwrap();
    let walked: Vec<&str> = turns[0].turns.iter().map(|t| t.person.as_str()).collect();
    assert_eq!(walked, ["ann", "cy", "ann"]);
}

#[test]
fn routines_show_on_their_weekdays_for_their_people() {
    let house = House::new();
    let morning = house
        .core
        .save_routine(
            space(),
            RoutineDraft {
                id: String::new(),
                name: "Morgens".to_owned(),
                icon: "morning".to_owned(),
                who: Vec::new(),
                weekdays: vec![5, 1, 2, 3, 4],
                time: Some("07:00".to_owned()),
                steps: vec![step("", "Zähne"), step("", "Anziehen")],
            },
        )
        .unwrap();
    house
        .core
        .save_routine(
            space(),
            RoutineDraft {
                id: String::new(),
                name: "Sport".to_owned(),
                icon: "sport".to_owned(),
                who: people(&["ben"]),
                weekdays: vec![4],
                time: None,
                steps: vec![step("", "Tasche")],
            },
        )
        .unwrap();
    let list = house.core.routines(space()).unwrap();
    assert_eq!(list[0].name, "Morgens");
    assert_eq!(list[0].weekdays, [1, 2, 3, 4, 5]);
    assert_eq!(list[0].time.as_deref(), Some("07:00"));
    assert_eq!(list[1].name, "Sport");

    // The 24th is a Thursday.
    let on = |person: &str, date: &str| {
        house
            .core
            .my_day(space(), person.to_owned(), day(date))
            .unwrap()
            .routines
    };
    assert_eq!(on("ann", "2026-12-24").len(), 1);
    assert_eq!(on("ben", "2026-12-24").len(), 2);
    assert_eq!(on("ben", "2026-12-25").len(), 1);
    assert!(on("ann", "2026-12-26").is_empty());

    let first = on("ann", "2026-12-24")[0].steps[0].id.clone();
    house
        .core
        .tick_routine(
            space(),
            first.clone(),
            "ann".to_owned(),
            day("2026-12-24"),
            true,
        )
        .unwrap();
    house
        .core
        .tick_routine(
            space(),
            first.clone(),
            "ann".to_owned(),
            day("2026-12-24"),
            true,
        )
        .unwrap();
    assert_eq!(house.kind_count("tick"), 1);
    let ticked = on("ann", "2026-12-24");
    assert_eq!(
        ticked[0].steps.iter().map(|s| s.done).collect::<Vec<_>>(),
        [true, false]
    );
    // Not for another person, not for another day.
    assert!(!on("ben", "2026-12-24")[0].steps[0].done);
    assert!(!on("ann", "2026-12-25")[0].steps[0].done);
    house
        .core
        .tick_routine(space(), first, "ann".to_owned(), day("2026-12-24"), false)
        .unwrap();
    assert_eq!(house.kind_count("tick"), 1);
    assert!(!on("ann", "2026-12-24")[0].steps[0].done);

    house.core.delete_routine(space(), morning).unwrap();
    assert_eq!(house.kind_count("tick"), 0);
    assert_eq!(house.kind_count("routine_step"), 1);
    assert_eq!(house.core.routines(space()).unwrap().len(), 1);
    let icons = lafamilia_core::routine_icons();
    assert_eq!(icons.len(), 7);
    assert!(icons.iter().any(|icon| icon == "morning"));
}

#[test]
fn deleting_a_task_takes_its_steps_and_what_was_worth_nothing_but_not_the_points() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 5,
        steps: vec![step("", "Eins")],
        who: people(&["ann"]),
        ..daily("Weg damit", "2026-12-21")
    });
    house.complete(&task, "ann", "2026-12-21");
    house
        .core
        .skip_task(space(), task.clone(), "ann".to_owned(), day("2026-12-22"))
        .unwrap();
    assert_eq!(house.balance("ann"), 5);
    assert_eq!(house.kind_count("done"), 2);
    house.core.delete_task(space(), task.clone()).unwrap();
    assert_eq!(house.kind_count("task"), 0);
    assert_eq!(house.kind_count("step"), 0);
    assert_eq!(
        house.kind_count("done"),
        1,
        "only the skip is worth nothing"
    );
    assert_eq!(house.balance("ann"), 5);
    let rewards = house
        .core
        .rewards(space(), vec!["ann".to_owned()], day("2026-12-24"))
        .unwrap();
    assert_eq!(rewards[0].week, 5);
    assert_eq!(rewards[0].entries[0].text, "Weg damit");
    let effort = house
        .core
        .effort(space(), vec!["ann".to_owned()], day("2026-12-24"))
        .unwrap();
    assert_eq!((effort[0].points, effort[0].tasks), (5, 1));
    assert!(
        house
            .core
            .tasks(space(), day("2026-12-24"))
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        house.core.task(space(), task, day("2026-12-24")),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn a_deleted_task_keeps_one_completion_a_day_and_loses_what_waits_or_was_refused() {
    let house = House::new();
    let checked = house.save(TaskDraft {
        points: 10,
        check: true,
        ..daily("Zimmer", "2026-12-21")
    });
    let confirmed = house.complete(&checked, "ann", "2026-12-21");
    house
        .core
        .check_task(space(), confirmed, "mama".to_owned(), true)
        .unwrap();
    let refused = house.complete(&checked, "ann", "2026-12-22");
    house
        .core
        .check_task(space(), refused, "mama".to_owned(), false)
        .unwrap();
    house.complete(&checked, "ann", "2026-12-23");
    assert_eq!(house.core.to_check(space()).unwrap().len(), 1);
    // Two phones, the same day.
    let twice = house.save(TaskDraft {
        points: 4,
        ..daily("Zweimal", "2026-12-21")
    });
    house.complete(&twice, "ann", "2026-12-21");
    house
        .core
        .reopen_task(space(), house.info(&twice, "2026-12-21").last.unwrap().id)
        .unwrap();
    house.complete(&twice, "ben", "2026-12-21");
    house.complete(&twice, "ben", "2026-12-21");
    let unpaid = house.save(daily("Ohne Punkte", "2026-12-21"));
    house.complete(&unpaid, "ann", "2026-12-21");
    for task in [checked, twice, unpaid] {
        house.core.delete_task(space(), task).unwrap();
    }
    // Kept: the confirmed one, and the two of "Zweimal" (made for two days).
    assert_eq!(house.kind_count("done"), 3);
    assert!(house.core.to_check(space()).unwrap().is_empty());
    assert_eq!(house.balance("ann"), 10);
    assert_eq!(house.balance("ben"), 4 + 4);
}

#[test]
fn the_last_cleaning_of_a_room_is_the_latest_completion_of_its_tasks() {
    let house = House::new();
    let in_kitchen = house.save(TaskDraft {
        room: Some(house.kitchen.clone()),
        ..daily("Herd", "2026-12-21")
    });
    house.save(daily("Ohne Raum", "2026-12-21"));
    assert!(house.core.cleaned(space()).unwrap().is_empty());
    let info = house.info(&in_kitchen, "2026-12-21");
    assert_eq!(info.room_name.as_deref(), Some("Küche"));
    house
        .core
        .skip_task(
            space(),
            in_kitchen.clone(),
            "ann".to_owned(),
            day("2026-12-21"),
        )
        .unwrap();
    assert!(
        house.core.cleaned(space()).unwrap().is_empty(),
        "a skip cleans nothing"
    );
    house.complete(&in_kitchen, "ben", "2026-12-22");
    let cleaned = house.core.cleaned(space()).unwrap();
    assert_eq!(cleaned.len(), 1);
    assert_eq!(cleaned[0].room, house.kitchen);
    assert_eq!(cleaned[0].by, "ben");
    assert_eq!(
        cleaned[0].at,
        house.info(&in_kitchen, "2026-12-22").last.unwrap().at
    );
}

#[test]
fn what_is_not_a_task_is_refused() {
    let house = House::new();
    let invalid = |draft: TaskDraft| {
        matches!(
            house.core.save_task(space(), draft, day("2026-12-21")),
            Err(CoreError::Invalid { .. })
        )
    };
    assert!(invalid(draft("  ")));
    assert!(invalid(TaskDraft {
        day: Some("morgen".to_owned()),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        time: Some("25:00".to_owned()),
        day: Some("2026-12-21".to_owned()),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        time: Some("09:00".to_owned()),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        repeat: RepeatRule::Days { every: 0 },
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        repeat: RepeatRule::Weeks {
            every: 1,
            on: vec![8],
        },
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        points: 101,
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        room: Some("nowhere".to_owned()),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        who: people(&["ann", "ann"]),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        id: "nowhere".to_owned(),
        ..draft("x")
    }));
    assert!(invalid(TaskDraft {
        steps: vec![step("", " ")],
        ..draft("x")
    }));
    assert_eq!(house.kind_count("task"), 0);
    assert!(matches!(
        house.core.tasks(space(), day("soon")),
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        house.core.save_away(
            space(),
            "ann".to_owned(),
            day("2026-12-24"),
            day("2026-12-23")
        ),
        Err(CoreError::Invalid { .. })
    ));
    let routine = |icon: &str, weekdays: Vec<u8>| RoutineDraft {
        id: String::new(),
        name: "R".to_owned(),
        icon: icon.to_owned(),
        who: Vec::new(),
        weekdays,
        time: None,
        steps: Vec::new(),
    };
    assert!(matches!(
        house.core.save_routine(space(), routine("rocket", vec![])),
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        house.core.save_routine(space(), routine("star", vec![0])),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn saving_a_task_that_did_not_change_writes_nothing() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 3,
        who: people(&["ann"]),
        steps: vec![step("", "Eins")],
        ..weekly("Gleich", "2026-12-21")
    });
    let step_id = house.info(&task, "2026-12-21").steps[0].id.clone();
    let waiting = house.core.waiting_edits().unwrap();
    house
        .core
        .save_task(
            space(),
            TaskDraft {
                id: task.clone(),
                points: 3,
                who: people(&["ann"]),
                steps: vec![step(&step_id, "Eins")],
                ..weekly("Gleich", "2026-12-21")
            },
            day("2026-12-21"),
        )
        .unwrap();
    assert_eq!(house.core.waiting_edits().unwrap(), waiting);
    // One changed field is one edit.
    house
        .core
        .save_task(
            space(),
            TaskDraft {
                id: task,
                points: 4,
                who: people(&["ann"]),
                steps: vec![step(&step_id, "Eins")],
                ..weekly("Gleich", "2026-12-21")
            },
            day("2026-12-21"),
        )
        .unwrap();
    assert_eq!(house.core.waiting_edits().unwrap(), waiting + 1);
}

#[test]
fn only_aways_that_are_not_over_are_listed_in_order() {
    let house = House::new();
    house
        .core
        .save_away(
            space(),
            "cy".to_owned(),
            day("2026-12-30"),
            day("2027-01-02"),
        )
        .unwrap();
    house
        .core
        .save_away(
            space(),
            "ann".to_owned(),
            day("2026-12-20"),
            day("2026-12-22"),
        )
        .unwrap();
    house
        .core
        .save_away(
            space(),
            "ben".to_owned(),
            day("2026-12-24"),
            day("2026-12-26"),
        )
        .unwrap();
    let list = house.core.aways(space(), day("2026-12-24")).unwrap();
    let who: Vec<&str> = list.iter().map(|away| away.person.as_str()).collect();
    assert_eq!(who, ["ben", "cy"]);
    assert_eq!(
        (list[0].from.as_str(), list[0].to.as_str()),
        ("2026-12-24", "2026-12-26")
    );
}

#[test]
fn tasks_are_listed_by_what_is_due_first() {
    let house = House::new();
    house.save(daily("Heute", "2026-12-24"));
    house.save(weekly("Nächste Woche", "2026-12-31"));
    house.save(draft("Irgendwann"));
    house.save(daily("Gestern", "2026-12-23"));
    let done = house.save(draft("Erledigt"));
    house.complete(&done, "ann", "2026-12-24");
    let list = house.core.tasks(space(), day("2026-12-24")).unwrap();
    assert_eq!(
        names(&list),
        [
            "Gestern",
            "Heute",
            "Irgendwann",
            "Nächste Woche",
            "Erledigt"
        ]
    );
}

#[test]
fn a_task_may_be_done_early_for_its_next_day() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 3,
        steps: vec![step("", "Eins")],
        ..weekly("Bad putzen", "2026-12-28")
    });
    let before = house.info(&task, "2026-12-24");
    assert_eq!(before.state, TaskState::Upcoming);
    // Steps of an upcoming task can be ticked.
    house
        .core
        .set_step(space(), before.steps[0].id.clone(), true, day("2026-12-24"))
        .unwrap();
    assert!(house.info(&task, "2026-12-24").steps[0].done);
    let done = house.complete(&task, "ann", "2026-12-24");
    let after = house.info(&task, "2026-12-24");
    assert_eq!(after.state, TaskState::Upcoming);
    assert_eq!(after.due.as_deref(), Some("2027-01-04"));
    let last = after.last.unwrap();
    assert_eq!((last.id, last.day.as_deref()), (done, Some("2026-12-28")));
    assert!(!after.steps[0].done, "the steps start again");
    assert_eq!(house.balance("ann"), 3);
    // On the day itself there is nothing to do any more.
    assert_eq!(house.state(&task, "2026-12-28"), TaskState::Upcoming);
}

#[test]
fn skipping_early_counts_for_the_next_day_and_earns_nothing() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 3,
        ..weekly("Garage", "2026-12-28")
    });
    house
        .core
        .skip_task(space(), task.clone(), "ann".to_owned(), day("2026-12-24"))
        .unwrap();
    let info = house.info(&task, "2026-12-24");
    assert_eq!(info.due.as_deref(), Some("2027-01-04"));
    assert!(info.last.unwrap().skipped);
    assert_eq!(house.balance("ann"), 0);
}

#[test]
fn doing_an_after_done_task_early_restarts_the_count_from_today() {
    let house = House::new();
    let task = house.save(TaskDraft {
        day: Some("2026-12-01".to_owned()),
        repeat: RepeatRule::AfterDone { days: 10 },
        ..draft("Fenster")
    });
    house.complete(&task, "ann", "2026-12-05");
    assert_eq!(
        house.info(&task, "2026-12-06").due.as_deref(),
        Some("2026-12-15")
    );
    house.complete(&task, "ann", "2026-12-08");
    let info = house.info(&task, "2026-12-08");
    assert_eq!(info.due.as_deref(), Some("2026-12-18"));
    assert_eq!(info.last.unwrap().day.as_deref(), Some("2026-12-08"));
}

#[test]
fn a_task_done_is_not_done_again() {
    let house = House::new();
    let task = house.save(TaskDraft {
        day: Some("2026-12-21".to_owned()),
        ..draft("Einmalig")
    });
    house.complete(&task, "ann", "2026-12-21");
    assert!(matches!(
        house
            .core
            .complete_task(space(), task, "ann".to_owned(), day("2026-12-22")),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn a_completion_remembers_the_name_the_task_had() {
    let house = House::new();
    let task = house.save(daily("Alter Name", "2026-12-21"));
    house.complete(&task, "ann", "2026-12-21");
    let records = house.core.records(space()).unwrap();
    let done = records
        .iter()
        .map(|r| serde_json::from_str::<Value>(&r.fields_json).unwrap())
        .find(|fields| fields["kind"] == "done")
        .unwrap();
    assert_eq!(done["name"], "Alter Name");
}

#[test]
fn a_completion_carries_a_photo_as_proof_which_the_adult_sees() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 10,
        check: true,
        ..weekly("Zimmer", "2026-12-21")
    });
    let proof = "c".repeat(64);
    // A name that is no photo is refused, and nothing is done.
    assert!(matches!(
        house.core.complete_task_with(
            space(),
            task.clone(),
            "ann".to_owned(),
            day("2026-12-21"),
            "x".to_owned()
        ),
        Err(CoreError::Invalid { .. })
    ));
    assert!(house.core.to_check(space()).unwrap().is_empty());

    house
        .core
        .complete_task_with(
            space(),
            task,
            "ann".to_owned(),
            day("2026-12-21"),
            proof.clone(),
        )
        .unwrap();
    let waiting = house.core.to_check(space()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].photo, proof);
}

#[test]
fn a_completion_without_a_photo_shows_none() {
    let house = House::new();
    let task = house.save(TaskDraft {
        points: 10,
        check: true,
        ..weekly("Zimmer", "2026-12-21")
    });
    house.complete(&task, "ann", "2026-12-21");
    assert_eq!(house.core.to_check(space()).unwrap()[0].photo, "");
}
