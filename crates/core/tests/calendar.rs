//! The family calendar on one phone: events with their repeats, birthdays,
//! the agenda per day in the viewer's zone, and reminders.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{
    AgendaDay, AgendaEntry, AgendaKind, Core, CoreError, EventDraft, RepeatRule, TaskDraft,
};

const SPACE: &str = "home";
const TODAY: &str = "2026-12-24";
const BERLIN: &str = "Europe/Berlin";

struct Calendar {
    _phone: Phone,
    core: Arc<Core>,
}

impl Calendar {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        Self {
            _phone: phone,
            core,
        }
    }

    fn save(&self, draft: EventDraft) -> String {
        self.core.save_event(SPACE.to_owned(), draft).unwrap()
    }

    fn agenda(&self, from: &str, to: &str, zone: &str) -> Vec<AgendaDay> {
        self.core
            .agenda(
                SPACE.to_owned(),
                from.to_owned(),
                to.to_owned(),
                TODAY.to_owned(),
                zone.to_owned(),
            )
            .unwrap()
    }

    fn titles(&self, from: &str, to: &str) -> Vec<(String, Vec<String>)> {
        self.agenda(from, to, BERLIN)
            .into_iter()
            .map(|d| (d.day, d.entries.into_iter().map(|e| e.title).collect()))
            .collect()
    }

    fn event(&self, id: &str) -> lafamilia_core::EventInfo {
        self.core.event(SPACE.to_owned(), id.to_owned()).unwrap()
    }
}

fn timed(title: &str, day: &str, from: &str, to: &str) -> EventDraft {
    EventDraft {
        id: String::new(),
        title: title.to_owned(),
        note: String::new(),
        place: String::new(),
        start_day: day.to_owned(),
        start_time: Some(from.to_owned()),
        end_day: day.to_owned(),
        end_time: Some(to.to_owned()),
        zone: BERLIN.to_owned(),
        repeat: RepeatRule::Never,
        until: None,
        who: Vec::new(),
        remind: Vec::new(),
    }
}

fn all_day(title: &str, from: &str, to: &str) -> EventDraft {
    EventDraft {
        start_time: None,
        end_time: None,
        end_day: to.to_owned(),
        zone: String::new(),
        ..timed(title, from, "00:00", "00:00")
    }
}

fn weekly(mut draft: EventDraft) -> EventDraft {
    draft.repeat = RepeatRule::Weeks {
        every: 1,
        on: Vec::new(),
    };
    draft
}

fn entry<'a>(days: &'a [AgendaDay], day: &str, title: &str) -> &'a AgendaEntry {
    days.iter()
        .find(|d| d.day == day)
        .and_then(|d| d.entries.iter().find(|e| e.title == title))
        .unwrap_or_else(|| panic!("{title} on {day}"))
}

fn invalid(error: CoreError) -> String {
    match error {
        CoreError::Invalid { reason } => reason,
        other => panic!("not an Invalid: {other:?}"),
    }
}

#[test]
fn an_event_comes_back_as_it_was_saved() {
    let calendar = Calendar::new();
    let mut draft = weekly(timed("Chor", "2026-12-28", "19:30", "21:00"));
    draft.note = "Noten mitbringen".to_owned();
    draft.place = "Gemeindehaus".to_owned();
    draft.until = Some("2027-06-30".to_owned());
    draft.who = vec!["rosa".to_owned()];
    draft.remind = vec![60, 10, 10];
    let id = calendar.save(draft);
    let info = calendar.event(&id);
    assert_eq!(info.title, "Chor");
    assert_eq!(info.note, "Noten mitbringen");
    assert_eq!(info.place, "Gemeindehaus");
    assert_eq!(info.start_time.as_deref(), Some("19:30"));
    assert_eq!(info.end_time.as_deref(), Some("21:00"));
    assert_eq!(info.zone, BERLIN);
    assert_eq!(
        info.repeat,
        RepeatRule::Weeks {
            every: 1,
            on: vec![]
        }
    );
    assert_eq!(info.until.as_deref(), Some("2027-06-30"));
    assert_eq!(info.who, ["rosa"]);
    assert_eq!(info.remind, [10, 60]);
}

#[test]
fn an_event_that_does_not_hold_together_is_refused_with_a_reason() {
    let calendar = Calendar::new();
    let refused = |draft: EventDraft| {
        invalid(
            calendar
                .core
                .save_event(SPACE.to_owned(), draft)
                .unwrap_err(),
        )
    };
    assert!(refused(timed("x", "2026-12-28", "10:00", "09:00")).contains("ends before"));
    assert!(refused(timed("x", "2026-02-30", "10:00", "11:00")).contains("YYYY-MM-DD"));
    assert!(refused(timed("x", "2026-12-28", "25:00", "26:00")).contains("HH:MM"));
    let mut half = timed("x", "2026-12-28", "10:00", "11:00");
    half.end_time = None;
    assert!(refused(half).contains("both have a time"));
    let mut zone = timed("x", "2026-12-28", "10:00", "11:00");
    zone.zone = "Mars/Olympus".to_owned();
    assert!(refused(zone).contains("time zone"));
    let mut after = timed("x", "2026-12-28", "10:00", "11:00");
    after.repeat = RepeatRule::AfterDone { days: 3 };
    assert!(refused(after).contains("after it is done"));
    let mut every = timed("x", "2026-12-28", "10:00", "11:00");
    every.repeat = RepeatRule::Days { every: 0 };
    assert!(refused(every).contains("every"));
    assert!(refused(timed("  ", "2026-12-28", "10:00", "11:00")).contains("name"));
    let mut until = weekly(timed("x", "2026-12-28", "10:00", "11:00"));
    until.until = Some("2026-12-01".to_owned());
    assert!(refused(until).contains("before it starts"));
    let mut remind = timed("x", "2026-12-28", "10:00", "11:00");
    remind.remind = vec![60 * 24 * 60];
    assert!(refused(remind).contains("reminders"));
    assert!(
        calendar
            .agenda("2026-12-01", "2027-01-31", BERLIN)
            .is_empty()
    );
}

#[test]
fn a_day_lists_birthdays_then_all_day_things_then_the_timed_ones() {
    let calendar = Calendar::new();
    calendar.save(timed("Zahnarzt", "2026-12-28", "15:00", "16:00"));
    calendar.save(timed("Frühstück", "2026-12-28", "08:00", "09:00"));
    calendar.save(all_day("Ferien", "2026-12-28", "2026-12-28"));
    calendar
        .core
        .save_birthday(
            SPACE.to_owned(),
            None,
            "Oma".to_owned(),
            "1950-12-28".to_owned(),
            None,
        )
        .unwrap();
    calendar
        .core
        .save_maintenance(
            SPACE.to_owned(),
            None,
            "Heizung".to_owned(),
            String::new(),
            None,
            365,
        )
        .unwrap();
    assert_eq!(
        calendar.titles("2026-12-27", "2026-12-29"),
        [(
            "2026-12-28".to_owned(),
            ["Oma", "Ferien", "Frühstück", "Zahnarzt"]
                .map(str::to_owned)
                .to_vec()
        )]
    );
    // The job that was never done is on today.
    assert_eq!(
        calendar.titles("2026-12-24", "2026-12-24")[0].1,
        ["Heizung"]
    );
}

#[test]
fn an_agenda_holds_only_the_days_that_have_something() {
    let calendar = Calendar::new();
    calendar.save(timed("Zahnarzt", "2026-12-28", "15:00", "16:00"));
    let days = calendar.agenda("2026-12-01", "2026-12-31", BERLIN);
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].day, "2026-12-28");
    let e = &days[0].entries[0];
    assert_eq!(e.kind, AgendaKind::Event);
    assert_eq!(
        (e.starts.as_deref(), e.ends.as_deref()),
        (Some("15:00"), Some("16:00"))
    );
    assert!(!e.all_day && !e.repeats && !e.done);
    assert_eq!(
        (e.first_day.as_str(), e.last_day.as_str()),
        ("2026-12-28", "2026-12-28")
    );
    assert_eq!(e.series_day, "2026-12-28");
    assert_eq!(e.end_ms - e.start_ms, 3_600_000);
}

#[test]
fn a_range_is_at_most_400_days() {
    let calendar = Calendar::new();
    let ask = |from: &str, to: &str| {
        calendar.core.agenda(
            SPACE.to_owned(),
            from.to_owned(),
            to.to_owned(),
            TODAY.to_owned(),
            BERLIN.to_owned(),
        )
    };
    assert!(ask("2026-01-01", "2027-02-04").is_ok());
    assert!(matches!(
        ask("2026-01-01", "2027-02-05"),
        Err(CoreError::Invalid { .. })
    ));
    assert!(ask("2026-02-01", "2026-01-31").is_err());
    assert!(ask("soon", "later").is_err());
    assert!(
        calendar
            .core
            .agenda(
                SPACE.to_owned(),
                "2026-01-01".to_owned(),
                "2026-01-02".to_owned(),
                TODAY.to_owned(),
                "Mars/Olympus".to_owned()
            )
            .is_err()
    );
}

#[test]
fn a_multi_day_event_shows_on_each_of_its_days() {
    let calendar = Calendar::new();
    calendar.save(all_day("Skiurlaub", "2026-12-27", "2026-12-30"));
    let mut trip = timed("Nachtzug", "2026-12-27", "22:00", "10:00");
    trip.end_day = "2026-12-28".to_owned();
    calendar.save(trip);
    let days = calendar.agenda("2026-12-26", "2026-12-31", BERLIN);
    let skiing: Vec<_> = days
        .iter()
        .filter(|d| d.entries.iter().any(|e| e.title == "Skiurlaub"))
        .map(|d| d.day.as_str())
        .collect();
    assert_eq!(
        skiing,
        ["2026-12-27", "2026-12-28", "2026-12-29", "2026-12-30"]
    );
    let first = entry(&days, "2026-12-27", "Nachtzug");
    assert_eq!(first.starts.as_deref(), Some("22:00"));
    assert_eq!(first.ends, None);
    let second = entry(&days, "2026-12-28", "Nachtzug");
    assert_eq!(second.starts, None);
    assert_eq!(second.ends.as_deref(), Some("10:00"));
    assert_eq!(second.first_day, "2026-12-27");
    assert_eq!(second.last_day, "2026-12-28");
    assert_eq!(first.start_ms, second.start_ms);
    // The part of a trip that began before the range is still in it.
    let later = calendar.agenda("2026-12-28", "2026-12-28", BERLIN);
    assert!(later[0].entries.iter().any(|e| e.title == "Nachtzug"));
}

#[test]
fn a_timed_event_shows_in_the_viewers_zone() {
    let calendar = Calendar::new();
    // 23:30 in Berlin is 17:30 in New York, but 08:30 the next day in Tokyo.
    calendar.save(timed("Anruf", "2026-12-28", "23:30", "23:45"));
    let new_york = calendar.agenda("2026-12-27", "2026-12-29", "America/New_York");
    assert_eq!(
        entry(&new_york, "2026-12-28", "Anruf").starts.as_deref(),
        Some("17:30")
    );
    let tokyo = calendar.agenda("2026-12-27", "2026-12-29", "Asia/Tokyo");
    assert_eq!(tokyo.len(), 1);
    assert_eq!(
        entry(&tokyo, "2026-12-29", "Anruf").starts.as_deref(),
        Some("07:30")
    );
    // An all-day event is the same days for everybody.
    calendar.save(all_day("Feiertag", "2026-12-28", "2026-12-28"));
    let tokyo = calendar.agenda("2026-12-27", "2026-12-29", "Asia/Tokyo");
    assert!(
        tokyo
            .iter()
            .any(|d| d.day == "2026-12-28" && d.entries[0].title == "Feiertag")
    );
}

#[test]
fn a_repeating_event_keeps_its_wall_clock_time_through_summer_time() {
    let calendar = Calendar::new();
    calendar.save(weekly(timed("Chor", "2027-03-22", "19:00", "20:00")));
    let days = calendar.agenda("2027-03-22", "2027-04-05", "UTC");
    let at: Vec<_> = days
        .iter()
        .map(|d| (d.day.as_str(), d.entries[0].starts.clone().unwrap()))
        .collect();
    // Clocks went forward on 2027-03-28: 19:00 in Berlin is 18:00, then 17:00 UTC.
    assert_eq!(
        at,
        [
            ("2027-03-22", "18:00".to_owned()),
            ("2027-03-29", "17:00".to_owned()),
            ("2027-04-05", "17:00".to_owned()),
        ]
    );
    assert!(days.iter().all(|d| d.entries[0].repeats));
}

#[test]
fn one_occurrence_can_be_changed_without_touching_the_series() {
    let calendar = Calendar::new();
    let id = calendar.save(weekly(timed("Chor", "2026-12-28", "19:00", "20:00")));
    let moved = calendar
        .core
        .save_occurrence(
            SPACE.to_owned(),
            id.clone(),
            "2027-01-04".to_owned(),
            timed("Chor (Probe)", "2027-01-05", "18:00", "19:30"),
        )
        .unwrap();
    assert_ne!(moved, id);
    assert_eq!(
        calendar.titles("2026-12-28", "2027-01-12"),
        [
            ("2026-12-28", vec!["Chor"]),
            ("2027-01-05", vec!["Chor (Probe)"]),
            ("2027-01-11", vec!["Chor"]),
        ]
        .map(|(d, t)| (d.to_owned(), t.into_iter().map(str::to_owned).collect()))
    );
    assert_eq!(calendar.event(&moved).repeat, RepeatRule::Never);
    assert_eq!(calendar.event(&id).skipped, ["2027-01-04"]);
    // The occurrence is gone from the series: it cannot be changed twice.
    let again = calendar.core.save_occurrence(
        SPACE.to_owned(),
        id,
        "2027-01-04".to_owned(),
        timed("x", "2027-01-04", "10:00", "11:00"),
    );
    assert!(invalid(again.unwrap_err()).contains("no such occurrence"));
}

#[test]
fn an_occurrence_and_all_that_follow_can_be_changed() {
    let calendar = Calendar::new();
    let id = calendar.save(weekly(timed("Chor", "2026-12-28", "19:00", "20:00")));
    let mut later = weekly(timed("Chor", "2027-01-11", "18:00", "19:00"));
    later.until = Some("2027-01-25".to_owned());
    let next = calendar
        .core
        .save_following(SPACE.to_owned(), id.clone(), "2027-01-11".to_owned(), later)
        .unwrap();
    assert_ne!(next, id);
    assert_eq!(calendar.event(&id).until.as_deref(), Some("2027-01-10"));
    let days = calendar.agenda("2026-12-28", "2027-02-28", "UTC");
    let at: Vec<_> = days
        .iter()
        .map(|d| (d.day.as_str(), d.entries[0].starts.as_deref().unwrap()))
        .collect();
    assert_eq!(
        at,
        [
            ("2026-12-28", "18:00"),
            ("2027-01-04", "18:00"),
            ("2027-01-11", "17:00"),
            ("2027-01-18", "17:00"),
            ("2027-01-25", "17:00"),
        ]
    );
    // From the first occurrence on it is the series itself that changes.
    let same = calendar
        .core
        .save_following(
            SPACE.to_owned(),
            id.clone(),
            "2026-12-28".to_owned(),
            timed("Orchester", "2026-12-28", "19:00", "20:00"),
        )
        .unwrap();
    assert_eq!(same, id);
    assert_eq!(calendar.event(&id).title, "Orchester");
}

#[test]
fn occurrences_can_be_deleted_one_or_from_a_day_on_or_all() {
    let calendar = Calendar::new();
    let id = calendar.save(weekly(timed("Chor", "2026-12-28", "19:00", "20:00")));
    let core = &calendar.core;
    core.delete_occurrence(SPACE.to_owned(), id.clone(), "2027-01-04".to_owned())
        .unwrap();
    core.delete_following(SPACE.to_owned(), id.clone(), "2027-01-18".to_owned())
        .unwrap();
    let days: Vec<_> = calendar
        .agenda("2026-12-28", "2027-03-01", BERLIN)
        .into_iter()
        .map(|d| d.day)
        .collect();
    assert_eq!(days, ["2026-12-28", "2027-01-11"]);
    core.delete_event(SPACE.to_owned(), id.clone()).unwrap();
    assert!(
        calendar
            .agenda("2026-12-28", "2027-03-01", BERLIN)
            .is_empty()
    );
    assert!(core.event(SPACE.to_owned(), id).is_err());

    // From the first occurrence on there is nothing left; and an event that
    // does not repeat has only itself.
    let series = calendar.save(weekly(timed("A", "2026-12-28", "19:00", "20:00")));
    core.delete_following(SPACE.to_owned(), series.clone(), "2026-12-28".to_owned())
        .unwrap();
    assert!(core.event(SPACE.to_owned(), series).is_err());
    let once = calendar.save(timed("B", "2026-12-28", "19:00", "20:00"));
    core.delete_occurrence(SPACE.to_owned(), once.clone(), "2026-12-28".to_owned())
        .unwrap();
    assert!(core.event(SPACE.to_owned(), once).is_err());
}

#[test]
fn saving_an_event_again_changes_only_what_differs() {
    let calendar = Calendar::new();
    let id = calendar.save(timed("Zahnarzt", "2026-12-28", "15:00", "16:00"));
    let mut draft = calendar.draft_of(&id);
    draft.place = "Praxis".to_owned();
    calendar.save(draft);
    let info = calendar.event(&id);
    assert_eq!(
        (info.title.as_str(), info.place.as_str()),
        ("Zahnarzt", "Praxis")
    );
    assert_eq!(calendar.event(&id).start_time.as_deref(), Some("15:00"));
}

impl Calendar {
    fn draft_of(&self, id: &str) -> EventDraft {
        let e = self.event(id);
        EventDraft {
            id: e.id,
            title: e.title,
            note: e.note,
            place: e.place,
            start_day: e.start_day,
            start_time: e.start_time,
            end_day: e.end_day,
            end_time: e.end_time,
            zone: e.zone,
            repeat: e.repeat,
            until: e.until,
            who: e.who,
            remind: e.remind,
        }
    }
}

#[test]
fn birthdays_come_by_their_next_date_and_know_the_age() {
    let calendar = Calendar::new();
    let core = &calendar.core;
    let save = |name: &str, born: &str| {
        core.save_birthday(
            SPACE.to_owned(),
            None,
            name.to_owned(),
            born.to_owned(),
            None,
        )
        .unwrap()
    };
    save("Oma", "1950-12-28");
    save("Heute", "2000-12-24");
    save("Schaltkind", "2016-02-29");
    save("Ohne Jahr", "--01-15");
    let list = core.birthdays(SPACE.to_owned(), TODAY.to_owned()).unwrap();
    let summary: Vec<_> = list
        .iter()
        .map(|b| (b.name.as_str(), b.next.as_str(), b.in_days, b.turns))
        .collect();
    assert_eq!(
        summary,
        [
            ("Heute", "2026-12-24", 0, Some(26)),
            ("Oma", "2026-12-28", 4, Some(76)),
            ("Ohne Jahr", "2027-01-15", 22, None),
            // 29 February is the 28th in a common year.
            ("Schaltkind", "2027-02-28", 66, Some(11)),
        ]
    );
    assert_eq!(list[3].born, "2016-02-29");
    let days = calendar.agenda("2027-02-01", "2027-03-01", BERLIN);
    let kid = entry(&days, "2027-02-28", "Schaltkind");
    assert_eq!(
        (kid.kind, kid.age, kid.all_day),
        (AgendaKind::Birthday, Some(11), true)
    );
}

#[test]
fn a_birthday_can_be_changed_deleted_and_must_be_a_date() {
    let calendar = Calendar::new();
    let core = &calendar.core;
    let id = core
        .save_birthday(
            SPACE.to_owned(),
            None,
            "Oma".into(),
            "1950-12-28".into(),
            None,
        )
        .unwrap();
    let same = core
        .save_birthday(
            SPACE.to_owned(),
            Some(id.clone()),
            "Omi".into(),
            "--12-28".into(),
            Some("rosa".into()),
        )
        .unwrap();
    assert_eq!(same, id);
    let list = core.birthdays(SPACE.to_owned(), TODAY.to_owned()).unwrap();
    assert_eq!(
        (
            list[0].name.as_str(),
            list[0].person.as_deref(),
            list[0].turns
        ),
        ("Omi", Some("rosa"), None)
    );
    for bad in ["1983-02-29", "--02-30", "28.12.1950", ""] {
        assert!(
            core.save_birthday(SPACE.to_owned(), None, "x".into(), bad.into(), None)
                .is_err(),
            "{bad}"
        );
    }
    core.delete_birthday(SPACE.to_owned(), id.clone()).unwrap();
    assert!(core.delete_birthday(SPACE.to_owned(), id).is_err());
}

#[test]
fn a_job_that_was_never_done_is_on_today() {
    let calendar = Calendar::new();
    calendar
        .core
        .save_maintenance(
            SPACE.to_owned(),
            None,
            "Heizung".into(),
            String::new(),
            None,
            365,
        )
        .unwrap();
    let days = calendar.agenda("2026-12-20", "2026-12-31", BERLIN);
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].day, TODAY);
    assert_eq!(days[0].entries[0].kind, AgendaKind::Maintenance);
    assert!(
        calendar
            .agenda("2026-12-25", "2026-12-31", BERLIN)
            .is_empty()
    );
}

fn reminders_between(
    calendar: &Calendar,
    person: &str,
    from: &str,
    to: &str,
    zone: &str,
) -> Vec<(String, i64)> {
    let ms = |day: &str| {
        let d: i64 = day[8..].parse().unwrap();
        // December 2026 only: 1 December 2026 is day 20787 since 1970.
        (20_788 + d - 1) * 86_400_000
    };
    calendar
        .core
        .reminders(
            SPACE.to_owned(),
            person.to_owned(),
            ms(from),
            ms(to),
            zone.to_owned(),
        )
        .unwrap()
        .into_iter()
        .map(|r| (r.key, r.at_ms - ms(from)))
        .collect()
}

#[test]
fn reminders_have_stable_keys_and_go_by_the_start() {
    let calendar = Calendar::new();
    let mut draft = weekly(timed("Chor", "2026-12-28", "19:00", "20:00"));
    draft.remind = vec![0, 30];
    let id = calendar.save(draft);
    let found = reminders_between(&calendar, "rosa", "2026-12-24", "2026-12-30", BERLIN);
    // 19:00 in Berlin is 18:00 UTC; the day is 4 days after the start.
    let at = |minutes_before: i64| 4 * 86_400_000 + 18 * 3_600_000 - minutes_before * 60_000;
    assert_eq!(
        found,
        [
            (format!("event:{id}:2026-12-28:30"), at(30)),
            (format!("event:{id}:2026-12-28:0"), at(0)),
        ]
    );
    // Asking again, from another start of the window, gives the same key.
    let again = reminders_between(&calendar, "rosa", "2026-12-28", "2026-12-30", BERLIN);
    assert_eq!(again[0].0, found[0].0);
}

#[test]
fn an_event_reminds_only_the_people_it_concerns() {
    let calendar = Calendar::new();
    let mut for_rosa = timed("Arzt", "2026-12-28", "10:00", "11:00");
    for_rosa.who = vec!["rosa".to_owned()];
    for_rosa.remind = vec![15];
    calendar.save(for_rosa);
    let mut for_all = timed("Essen", "2026-12-28", "12:00", "13:00");
    for_all.remind = vec![15];
    calendar.save(for_all);
    let window = |person: &str| {
        let from = 20_788 * 86_400_000_i64;
        calendar
            .core
            .reminders(
                SPACE.to_owned(),
                person.to_owned(),
                from,
                from + 30 * 86_400_000,
                "UTC".to_owned(),
            )
            .unwrap()
            .into_iter()
            .map(|r| r.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(window("rosa"), ["Arzt", "Essen"]);
    assert_eq!(window("grace"), ["Essen"]);
}

#[test]
fn an_all_day_event_and_a_birthday_remind_at_nine() {
    let calendar = Calendar::new();
    let mut trip = all_day("Ausflug", "2026-12-30", "2026-12-30");
    trip.remind = vec![0, 1440];
    let id = calendar.save(trip);
    calendar
        .core
        .save_birthday(
            SPACE.to_owned(),
            None,
            "Oma".into(),
            "1950-12-28".into(),
            None,
        )
        .unwrap();
    let found = reminders_between(&calendar, "anyone", "2026-12-24", "2026-12-31", "UTC");
    let nine = |day: i64| day * 86_400_000 + 9 * 3_600_000;
    let birthday_key = found
        .iter()
        .find(|(k, _)| k.starts_with("birthday:"))
        .unwrap();
    assert_eq!(birthday_key.1, nine(4));
    assert!(birthday_key.0.ends_with(":2026-12-28:0"));
    assert!(found.contains(&(format!("event:{id}:2026-12-30:1440"), nine(5))));
    assert!(found.contains(&(format!("event:{id}:2026-12-30:0"), nine(6))));
    let sorted: Vec<_> = found.iter().map(|(_, at)| *at).collect();
    assert!(sorted.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn at_most_200_reminders_are_listed() {
    let calendar = Calendar::new();
    let mut daily = timed("Tabletten", "2026-12-01", "08:00", "08:05");
    daily.repeat = RepeatRule::Days { every: 1 };
    daily.remind = vec![0, 5, 10, 15, 20, 25, 30, 35];
    calendar.save(daily);
    let from = 20_788 * 86_400_000_i64;
    let found = calendar
        .core
        .reminders(
            SPACE.to_owned(),
            "rosa".to_owned(),
            from,
            from + 60 * 86_400_000,
            "UTC".to_owned(),
        )
        .unwrap();
    assert_eq!(found.len(), 200);
    assert!(found.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
    let too_long = calendar.core.reminders(
        SPACE.to_owned(),
        "rosa".to_owned(),
        from,
        from + 401 * 86_400_000,
        "UTC".to_owned(),
    );
    assert!(too_long.is_err());
}

#[test]
fn a_repeat_rule_goes_to_the_model_and_back() {
    use lafamilia_core::RepeatRule::*;
    for rule in [
        Never,
        Days { every: 3 },
        Weeks {
            every: 2,
            on: vec![1, 4],
        },
        Months { every: 1 },
        MonthsWeekday { every: 2 },
        Years { every: 1 },
        AfterDone { days: 9 },
    ] {
        let id = {
            let calendar = Calendar::new();
            let mut draft = timed("x", "2026-12-28", "10:00", "11:00");
            draft.repeat = rule.clone();
            if matches!(rule, AfterDone { .. }) {
                assert!(calendar.core.save_event(SPACE.to_owned(), draft).is_err());
                continue;
            }
            let id = calendar.save(draft);
            calendar.event(&id).repeat
        };
        assert_eq!(id, rule);
    }
}

fn chore(name: &str, day: Option<&str>, time: Option<&str>) -> TaskDraft {
    TaskDraft {
        id: String::new(),
        name: name.to_owned(),
        note: String::new(),
        room: None,
        day: day.map(str::to_owned),
        time: time.map(str::to_owned),
        repeat: RepeatRule::Weeks {
            every: 1,
            on: Vec::new(),
        },
        who: Vec::new(),
        rotates: false,
        points: 0,
        check: false,
        steps: Vec::new(),
    }
}

impl Calendar {
    fn chore(&self, draft: TaskDraft) -> String {
        self.core
            .save_task(SPACE.to_owned(), draft, TODAY.to_owned())
            .unwrap()
    }

    fn done(&self, task: &str) {
        self.core
            .complete_task(
                SPACE.to_owned(),
                task.to_owned(),
                "ann".to_owned(),
                TODAY.to_owned(),
            )
            .unwrap();
    }

    fn entries_of(&self, from: &str, to: &str, kind: AgendaKind) -> Vec<(String, AgendaEntry)> {
        self.agenda(from, to, BERLIN)
            .into_iter()
            .flat_map(|d| {
                let day = d.day;
                d.entries
                    .into_iter()
                    .filter(|e| e.kind == kind)
                    .map(move |e| (day.clone(), e))
            })
            .collect()
    }
}

#[test]
fn tasks_are_in_the_agenda_on_their_due_days_overdue_ones_on_today() {
    let calendar = Calendar::new();
    // Due on Monday the 21st: overdue, so it shows today.
    let bin = calendar.chore(chore("Müll", Some("2026-12-14"), None));
    let bath = calendar.chore(chore("Bad", Some("2026-12-28"), Some("17:00")));
    calendar.chore(TaskDraft {
        repeat: RepeatRule::Never,
        ..chore("Irgendwann", None, None)
    });
    let found = calendar.entries_of("2026-12-20", "2026-12-31", AgendaKind::Task);
    let seen: Vec<_> = found
        .iter()
        .map(|(day, e)| (day.as_str(), e.title.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("2026-12-24", "Müll"),
            ("2026-12-28", "Müll"),
            ("2026-12-28", "Bad")
        ]
    );
    let (_, overdue) = &found[0];
    assert_eq!(overdue.id, bin);
    assert!(overdue.all_day && overdue.starts.is_none() && !overdue.done);
    assert_eq!(overdue.series_day, "2026-12-21");
    assert!(overdue.repeats);
    let (_, timed) = &found[2];
    assert_eq!(timed.id, bath);
    assert!(!timed.all_day && timed.ends.is_none());
    assert_eq!(timed.starts.as_deref(), Some("17:00"));
    // 17:00 in Berlin in winter is 16:00 UTC.
    let at = (20_788 + 27) * 86_400_000 + 16 * 3_600_000;
    assert_eq!((timed.start_ms, timed.end_ms), (at, at));
    // Outside the range there is nothing.
    assert!(
        calendar
            .entries_of("2026-12-29", "2026-12-30", AgendaKind::Task)
            .is_empty()
    );
}

#[test]
fn what_is_done_shows_where_it_was_done_and_a_paused_task_not_at_all() {
    let calendar = Calendar::new();
    let bin = calendar.chore(chore("Müll", Some("2026-12-24"), None));
    let paused = calendar.chore(chore("Pausiert", Some("2026-12-24"), None));
    calendar
        .core
        .pause_task(SPACE.to_owned(), paused, Some("2027-02-01".to_owned()))
        .unwrap();
    calendar.done(&bin);
    let found = calendar.entries_of("2026-12-24", "2026-12-31", AgendaKind::Task);
    let seen: Vec<_> = found
        .iter()
        .map(|(day, e)| (day.as_str(), e.series_day.as_str(), e.done))
        .collect();
    assert_eq!(
        seen,
        [
            ("2026-12-24", "2026-12-24", true),
            ("2026-12-31", "2026-12-31", false)
        ]
    );
}

#[test]
fn a_rotating_task_shows_whose_turn_it_is_in_the_forecast() {
    let calendar = Calendar::new();
    calendar.chore(TaskDraft {
        who: vec!["ann".to_owned(), "ben".to_owned()],
        rotates: true,
        ..chore("Spülen", Some("2026-12-24"), None)
    });
    calendar.chore(TaskDraft {
        who: vec!["ann".to_owned(), "ben".to_owned()],
        ..chore("Beide", Some("2026-12-24"), None)
    });
    let who: Vec<(String, Vec<String>)> = calendar
        .entries_of("2026-12-24", "2027-01-07", AgendaKind::Task)
        .into_iter()
        .filter(|(_, e)| e.title == "Spülen")
        .map(|(day, e)| (day, e.who))
        .collect();
    let one = |name: &str| vec![name.to_owned()];
    assert_eq!(
        who,
        [
            ("2026-12-24".to_owned(), one("ann")),
            ("2026-12-31".to_owned(), one("ben")),
            ("2027-01-07".to_owned(), one("ann")),
        ]
    );
    let both = calendar
        .entries_of("2026-12-24", "2026-12-24", AgendaKind::Task)
        .into_iter()
        .find(|(_, e)| e.title == "Beide")
        .unwrap();
    assert_eq!(both.1.who, ["ann", "ben"]);
}

#[test]
fn tasks_remind_at_their_time_or_at_eight_for_whom_they_concern() {
    let calendar = Calendar::new();
    let bath = calendar.chore(TaskDraft {
        who: vec!["ann".to_owned()],
        ..chore("Bad", Some("2026-12-25"), Some("17:00"))
    });
    let bin = calendar.chore(chore("Müll", Some("2026-12-25"), None));
    let today = calendar.chore(chore("Heute", Some("2026-12-24"), None));
    calendar.done(&today);
    let reminders =
        |person: &str| reminders_between(&calendar, person, "2026-12-24", "2026-12-27", BERLIN);
    assert_eq!(
        reminders("ann"),
        [
            (format!("task:{bin}:2026-12-25"), 86_400_000 + 7 * 3_600_000),
            (
                format!("task:{bath}:2026-12-25"),
                86_400_000 + 16 * 3_600_000
            ),
        ]
    );
    // The bath is ann's: ben is only told of what is anybody's.
    assert_eq!(
        reminders("ben"),
        [(format!("task:{bin}:2026-12-25"), 86_400_000 + 7 * 3_600_000)]
    );
    let all_day: Vec<bool> = calendar
        .core
        .reminders(
            SPACE.to_owned(),
            "ben".to_owned(),
            20_811 * 86_400_000,
            20_813 * 86_400_000,
            BERLIN.to_owned(),
        )
        .unwrap()
        .into_iter()
        .map(|r| r.all_day && r.kind == AgendaKind::Task)
        .collect();
    assert_eq!(all_day, [true]);
}
