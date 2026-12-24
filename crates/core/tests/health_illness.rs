//! Illness and medication in the sealed vault: episodes and their timeline,
//! doses that ring while the phone is locked, two guardians giving one dose,
//! vaccinations, visits.

mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use common::family::{Family, Member, guardians_of_tom};
use lafamilia_core::{
    AgendaKind, CoreError, DoseState, EpisodeDraft, HealthArea, HealthPrefs, HealthProblem,
    MedicationDraft, MemberRole, Reminder, RepeatRule, SymptomDraft, TemperatureDraft,
    TimelineItem, VaccinationDraft, VaccinationState, VisitDraft,
};
use lafamilia_model::Day;

const TODAY: &str = "2026-12-24";

fn at(day: &str, hour: i64, minute: i64) -> i64 {
    let day: Day = day.parse().unwrap();
    day.epoch_days() * 86_400_000 + (hour * 60 + minute) * 60_000
}

fn problem_of<T: std::fmt::Debug>(result: Result<T, CoreError>) -> HealthProblem {
    match result.unwrap_err() {
        CoreError::Health { problem } => problem,
        other => panic!("not a health problem: {other}"),
    }
}

fn is_invalid<T: std::fmt::Debug>(result: Result<T, CoreError>) -> bool {
    matches!(result, Err(CoreError::Invalid { .. }))
}

fn episode(name: &str, from: &str, to: &str) -> EpisodeDraft {
    EpisodeDraft {
        id: String::new(),
        name: name.to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
        note: String::new(),
    }
}

fn symptom(episode: &str, name: &str, at: i64, severity: u8) -> SymptomDraft {
    SymptomDraft {
        id: String::new(),
        episode: episode.to_owned(),
        at,
        name: name.to_owned(),
        severity,
        note: String::new(),
    }
}

fn temperature(episode: &str, at: i64, centi: u32) -> TemperatureDraft {
    TemperatureDraft {
        id: String::new(),
        episode: episode.to_owned(),
        at,
        centi,
        note: String::new(),
    }
}

/// Ibuprofen twice a day from 24 December, reminding `remind`.
fn ibuprofen(remind: &[&str]) -> MedicationDraft {
    MedicationDraft {
        id: String::new(),
        name: "Ibuprofen".to_owned(),
        dose: "200 mg".to_owned(),
        times: vec!["20:00".to_owned(), "08:00".to_owned()],
        repeat: RepeatRule::Days { every: 1 },
        from: TODAY.to_owned(),
        to: String::new(),
        paused: false,
        remind: remind.iter().map(|id| (*id).to_owned()).collect(),
        note: String::new(),
    }
}

fn space(member: &Member) -> String {
    member.core.households().unwrap().remove(0).id
}

/// What rings for `member` on 24 December, in UTC.
fn reminders(member: &Member) -> Vec<Reminder> {
    member
        .core
        .reminders(
            space(member),
            member.id(),
            at(TODAY, 0, 0),
            at("2026-12-25", 0, 0),
            "UTC".to_owned(),
        )
        .unwrap()
}

fn doses(member: &Member, person: &str, day: &str) -> Vec<(String, DoseState, String)> {
    member
        .core
        .medication_day(person.to_owned(), day.to_owned())
        .unwrap()
        .into_iter()
        .map(|dose| (dose.time, dose.state, dose.by))
        .collect()
}

async fn rosa() -> (Family, Member, String) {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    (family, rosa, me)
}

#[tokio::test]
async fn the_open_illness_shows_its_temperature_curve_and_symptoms_in_time_order() {
    let (_family, rosa, me) = rosa().await;
    let old = rosa
        .core
        .save_episode(me.clone(), episode("Flu", "2026-11-01", "2026-11-09"))
        .unwrap();
    let earlier = rosa
        .core
        .save_episode(me.clone(), episode("Cough", "2026-12-01", ""))
        .unwrap();
    let cold = rosa
        .core
        .save_episode(me.clone(), episode("Cold", "2026-12-22", ""))
        .unwrap();
    // Written out of order on purpose.
    for (hour, centi) in [(18, 3910), (8, 3720), (13, 3840)] {
        let draft = temperature(&cold, at("2026-12-23", hour, 0), centi);
        rosa.core.save_temperature(me.clone(), draft).unwrap();
    }
    for (name, hour, severity) in [("cough", 19, 2), ("fever", 7, 3), ("runny_nose", 12, 1)] {
        let draft = symptom(&cold, name, at("2026-12-23", hour, 0), severity);
        rosa.core.save_symptom(me.clone(), draft).unwrap();
    }
    // What belongs to another illness stays out.
    let draft = temperature(&old, at("2026-11-02", 9, 0), 4000);
    rosa.core.save_temperature(me.clone(), draft).unwrap();
    let draft = symptom(&earlier, "headache", at("2026-12-02", 9, 0), 1);
    rosa.core.save_symptom(me.clone(), draft).unwrap();

    let o = rosa
        .core
        .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        .unwrap();
    // Of two that go on, the one that began later.
    assert_eq!(o.episode.as_ref().unwrap().name, "Cold");
    let curve: Vec<u32> = o.temperatures.iter().map(|t| t.centi).collect();
    assert_eq!(curve, [3720, 3840, 3910]);
    let symptoms: Vec<&str> = o.symptoms.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(symptoms, ["fever", "runny_nose", "cough"]);
    assert!(o.can_write);

    // Closed, there is no open one.
    let mut closed = episode("Cold", "2026-12-22", "2026-12-24");
    closed.id = cold.clone();
    rosa.core.save_episode(me.clone(), closed).unwrap();
    rosa.core.delete_episode(me.clone(), earlier).unwrap();
    let o = rosa
        .core
        .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        .unwrap();
    assert!(o.episode.is_none() && o.temperatures.is_empty() && o.symptoms.is_empty());
    assert_eq!(rosa.core.episodes(me.clone()).unwrap().len(), 2);
}

#[tokio::test]
async fn an_episode_tells_symptoms_temperatures_visits_and_doses_in_one_timeline() {
    let (_family, rosa, me) = rosa().await;
    let cold = rosa
        .core
        .save_episode(me.clone(), episode("Cold", "2026-12-20", ""))
        .unwrap();
    let mut med = ibuprofen(&[]);
    med.from = "2026-12-20".to_owned();
    let med = rosa.core.save_medication(me.clone(), med).unwrap();
    rosa.core
        .save_temperature(
            me.clone(),
            temperature(&cold, at("2026-12-21", 12, 0), 3850),
        )
        .unwrap();
    rosa.core
        .save_symptom(
            me.clone(),
            symptom(&cold, "fever", at("2026-12-21", 8, 0), 2),
        )
        .unwrap();
    let visit = rosa
        .core
        .save_visit(
            me.clone(),
            VisitDraft {
                id: String::new(),
                episode: cold.clone(),
                at: at("2026-12-21", 16, 0),
                doctor: "Dr. Lind".to_owned(),
                reason: "fever".to_owned(),
                note: String::new(),
            },
        )
        .unwrap();
    let vault = rosa.core.vault_of(&me, HealthArea::Illness).unwrap();
    rosa.core
        .answer_dose(format!("med|{}|{med}|2026-12-21|08:00", vault.id), true)
        .unwrap();

    let detail = rosa.core.episode(me.clone(), cold.clone()).unwrap();
    assert_eq!(detail.episode.name, "Cold");
    let kinds: Vec<&str> = detail
        .timeline
        .iter()
        .map(|entry| match entry.item {
            TimelineItem::Symptom { .. } => "symptom",
            TimelineItem::Temperature { .. } => "temperature",
            TimelineItem::Visit { .. } => "visit",
            TimelineItem::Intake { .. } => "intake",
        })
        .collect();
    // The intake carries the moment it was given, which is now.
    assert_eq!(kinds, ["symptom", "temperature", "visit", "intake"]);
    assert!(
        detail
            .timeline
            .windows(2)
            .all(|pair| pair[0].at <= pair[1].at)
    );

    // Deleting the illness takes its symptoms and temperatures, and keeps
    // the visit without it.
    rosa.core.delete_episode(me.clone(), cold.clone()).unwrap();
    assert!(is_invalid(rosa.core.episode(me.clone(), cold.clone())));
    assert!(
        rosa.core
            .symptoms(me.clone(), cold.clone())
            .unwrap()
            .is_empty()
    );
    assert!(rosa.core.temperatures(me.clone(), cold).unwrap().is_empty());
    let visits = rosa
        .core
        .visits(
            me.clone(),
            "2026-12-01".to_owned(),
            "2026-12-31".to_owned(),
            "UTC".to_owned(),
        )
        .unwrap();
    assert_eq!(
        (visits[0].id.as_str(), visits[0].episode.as_str()),
        (visit.as_str(), "")
    );
}

#[tokio::test]
async fn doses_ring_while_locked_and_stop_once_answered() {
    let (_family, rosa, me) = rosa().await;
    let med = rosa
        .core
        .save_medication(me.clone(), ibuprofen(&[&me]))
        .unwrap();
    let vault = rosa.core.vault_of(&me, HealthArea::Illness).unwrap();
    let key = |time: &str| format!("med|{}|{med}|{TODAY}|{time}", vault.id);

    // The app was closed and opened again: the phone is locked.
    rosa.core.health_lock();
    let locked = |core: &lafamilia_core::Core| {
        assert!(matches!(
            core.health_state().unwrap(),
            lafamilia_core::HealthState::Locked
        ));
    };
    locked(&rosa.core);
    let ringing = reminders(&rosa);
    assert_eq!(ringing.len(), 2);
    assert!(ringing.iter().all(|r| r.kind == AgendaKind::Medication));
    assert_eq!(
        ringing.iter().map(|r| r.key.clone()).collect::<Vec<_>>(),
        [key("08:00"), key("20:00")]
    );
    assert_eq!(ringing[0].id, key("08:00"));
    assert_eq!(ringing[0].at_ms, at(TODAY, 8, 0));
    assert_eq!(ringing[1].at_ms, at(TODAY, 20, 0));
    // Nothing of it was kept: the phone is still locked.
    locked(&rosa.core);

    // A restarted app, never unlocked, rings as well.
    let restarted = rosa.phone.start();
    assert_eq!(
        restarted
            .reminders(
                space(&rosa),
                me.clone(),
                at(TODAY, 0, 0),
                at("2026-12-25", 0, 0),
                "UTC".to_owned()
            )
            .unwrap()
            .len(),
        2
    );

    // Answering from the notification works while locked, and that dose
    // does not ring again; the other still does.
    rosa.core.answer_dose(key("08:00"), true).unwrap();
    locked(&rosa.core);
    let ringing = reminders(&rosa);
    assert_eq!(ringing.len(), 1);
    assert_eq!(ringing[0].key, key("20:00"));
    // Skipping stops it as well.
    rosa.core.answer_dose(key("20:00"), false).unwrap();
    assert!(reminders(&rosa).is_empty());

    rosa.core.health_unlock().unwrap();
    assert_eq!(
        doses(&rosa, &me, TODAY),
        [
            ("08:00".to_owned(), DoseState::Taken, me.clone()),
            ("20:00".to_owned(), DoseState::Skipped, me.clone()),
        ]
    );
    // The next day is open again, and rings.
    assert_eq!(doses(&rosa, &me, "2026-12-25")[0].1, DoseState::Open);
    assert!(doses(&rosa, &me, "2026-12-23").is_empty());
}

#[tokio::test]
async fn a_discreet_reminder_has_an_empty_title_until_the_person_turns_it_off() {
    let (_family, rosa, me) = rosa().await;
    rosa.core
        .save_medication(me.clone(), ibuprofen(&[&me]))
        .unwrap();
    assert_eq!(
        rosa.core.health_prefs().unwrap(),
        HealthPrefs {
            discreet: true,
            ask_to_unlock: false
        }
    );
    assert!(reminders(&rosa).iter().all(|r| r.title.is_empty()));

    rosa.core
        .set_health_prefs(HealthPrefs {
            discreet: false,
            ask_to_unlock: true,
        })
        .unwrap();
    rosa.core.health_lock();
    assert!(
        reminders(&rosa)
            .iter()
            .all(|r| r.title == "Ibuprofen 200 mg")
    );
    // Per phone, and kept over a restart.
    let again = rosa.phone.start();
    assert_eq!(
        again.health_prefs().unwrap(),
        HealthPrefs {
            discreet: false,
            ask_to_unlock: true
        }
    );
}

#[tokio::test]
async fn only_those_named_are_reminded_and_a_paused_or_unscheduled_medicine_is_not_a_dose() {
    let (_family, rosa, ben, tom) = guardians_of_tom().await;
    let mut med = ibuprofen(&[&rosa.id()]);
    let id = rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    rosa.sync().await;
    ben.sync().await;
    // Ben looks after Tom as well, but is not asked to remind.
    assert_eq!(reminders(&rosa).len(), 2);
    assert!(reminders(&ben).is_empty());

    med.id = id;
    med.paused = true;
    rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    assert!(reminders(&rosa).is_empty());
    med.paused = false;
    med.times = vec![];
    rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    assert!(reminders(&rosa).is_empty());
    assert!(doses(&rosa, &tom, TODAY).is_empty());
    // A course that has ended, or has not begun.
    med.times = vec!["08:00".to_owned()];
    med.from = "2026-12-10".to_owned();
    med.to = "2026-12-23".to_owned();
    rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    assert!(reminders(&rosa).is_empty());
    med.to = String::new();
    med.from = "2026-12-25".to_owned();
    rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    assert!(reminders(&rosa).is_empty());
    // Every other day.
    med.from = "2026-12-23".to_owned();
    med.repeat = RepeatRule::Days { every: 2 };
    rosa.core.save_medication(tom.clone(), med.clone()).unwrap();
    assert!(reminders(&rosa).is_empty());
    med.from = "2026-12-22".to_owned();
    rosa.core.save_medication(tom, med).unwrap();
    assert_eq!(reminders(&rosa).len(), 1);
}

#[tokio::test]
async fn both_guardians_intakes_show_and_one_person_answering_twice_adds_nothing() {
    let (_family, rosa, ben, tom) = guardians_of_tom().await;
    let med = rosa
        .core
        .save_medication(tom.clone(), ibuprofen(&[&rosa.id(), &ben.id()]))
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    let rings = |member: &Member| {
        member
            .core
            .health_vaults()
            .unwrap()
            .into_iter()
            .find(|vault| vault.person_id == tom && vault.area == Some(HealthArea::Illness))
            .unwrap()
            .rings
    };
    assert!(rings(&rosa));
    assert!(
        !rings(&ben),
        "the screen can say that this phone will not ring"
    );
    ben.core.health_lock();
    // Rosa's phone rings, Ben's does not yet: the vault is Rosa's word
    // until Ben has checked her key (N-low: a first contact does not ring).
    assert_eq!(reminders(&rosa).len(), 2);
    assert!(reminders(&ben).is_empty());
    ben.core
        .health_verify(rosa.core.health_verify_code().unwrap())
        .unwrap();
    ben.core.health_unlock().unwrap();
    assert!(rings(&ben));
    ben.core.health_lock();
    // Both phones are asked then, Ben's although it is locked.
    assert_eq!(reminders(&ben).len(), 2);
    assert!(reminders(&ben).iter().all(|r| r.person == tom));

    let vault = rosa.core.vault_of(&tom, HealthArea::Illness).unwrap();
    let key = format!("med|{}|{med}|{TODAY}|08:00", vault.id);
    rosa.offline(true);
    ben.offline(true);
    rosa.core.answer_dose(key.clone(), true).unwrap();
    ben.core.answer_dose(key.clone(), true).unwrap();
    // The same person pressing again changes nothing.
    ben.core.answer_dose(key.clone(), true).unwrap();
    rosa.offline(false);
    ben.offline(false);
    for _ in 0..2 {
        rosa.sync().await;
        ben.sync().await;
    }

    let morning = |member: &Member| {
        let mut taken: Vec<_> = doses(member, &tom, TODAY)
            .into_iter()
            .filter(|(time, _, _)| time == "08:00")
            .collect();
        taken.sort_by(|a, b| a.2.cmp(&b.2));
        taken
    };
    let mut expected = vec![
        ("08:00".to_owned(), DoseState::Taken, rosa.id()),
        ("08:00".to_owned(), DoseState::Taken, ben.id()),
    ];
    expected.sort_by(|a, b| a.2.cmp(&b.2));
    ben.core.health_unlock().unwrap();
    assert_eq!(morning(&rosa), expected);
    assert_eq!(morning(&ben), expected);
    let keys: Vec<String> = ben
        .core
        .medication_day(tom.clone(), TODAY.to_owned())
        .unwrap()
        .into_iter()
        .filter(|dose| dose.time == "08:00")
        .map(|dose| dose.key)
        .collect();
    assert_eq!(keys, [key.clone(), key]);
    // The evening dose still rings for both.
    assert_eq!(reminders(&rosa).len(), 1);
    assert_eq!(reminders(&ben).len(), 1);
}

#[tokio::test]
async fn taking_a_medicine_as_needed_is_noted_without_a_schedule() {
    let (_family, rosa, me) = rosa().await;
    let mut draft = ibuprofen(&[&me]);
    draft.times = vec![];
    let med = rosa.core.save_medication(me.clone(), draft).unwrap();
    // No times: no dose is due and none rings.
    assert!(reminders(&rosa).is_empty());
    rosa.core
        .take_as_needed(me.clone(), med.clone(), "UTC".to_owned())
        .unwrap();
    rosa.core
        .take_as_needed(me.clone(), med, "UTC".to_owned())
        .unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let today = Day::from_epoch_days(now / 86_400_000).unwrap().to_string();
    let given = rosa.core.medication_day(me.clone(), today).unwrap();
    assert_eq!(given.len(), 2);
    assert!(given.iter().all(|d| d.time.is_empty()
        && d.state == DoseState::Taken
        && d.by == me
        && d.name == "Ibuprofen"));
    // Taken by mistake: take it back.
    rosa.core
        .delete_intake(me.clone(), given[0].intake.clone())
        .unwrap();
    assert!(is_invalid(rosa.core.take_as_needed(
        me.clone(),
        "0123".to_owned(),
        "UTC".to_owned()
    )));
}

#[tokio::test]
async fn a_vaccination_is_overdue_soon_later_or_done_by_its_next_date() {
    let (_family, rosa, me) = rosa().await;
    let shot = |name: &str, day: &str, next: &str| VaccinationDraft {
        id: String::new(),
        name: name.to_owned(),
        day: day.to_owned(),
        batch: "B1".to_owned(),
        doctor: "Dr. Lind".to_owned(),
        next: next.to_owned(),
    };
    for draft in [
        shot("Flu", "2025-10-01", "2026-10-15"),
        shot("MMR", "2020-03-01", "2027-01-10"),
        shot("Hepatitis", "2026-06-01", "2027-06-01"),
        shot("Polio", "2010-01-01", ""),
        // A newer shot of the same takes the due date over.
        shot("Tetanus", "2016-05-01", "2026-05-01"),
        shot("Tetanus", "2026-05-01", "2036-05-01"),
    ] {
        rosa.core.save_vaccination(me.clone(), draft).unwrap();
    }
    let list = rosa
        .core
        .vaccinations(me.clone(), TODAY.to_owned())
        .unwrap();
    let state = |name: &str, day: &str| {
        let found = list
            .iter()
            .find(|v| v.name == name && v.day == day)
            .unwrap();
        (found.state, found.days_left)
    };
    assert_eq!(
        state("Flu", "2025-10-01"),
        (VaccinationState::Overdue, Some(-70))
    );
    assert_eq!(
        state("MMR", "2020-03-01"),
        (VaccinationState::Soon, Some(17))
    );
    assert_eq!(
        state("Hepatitis", "2026-06-01"),
        (VaccinationState::Later, Some(159))
    );
    assert_eq!(state("Polio", "2010-01-01"), (VaccinationState::Done, None));
    assert_eq!(
        state("Tetanus", "2016-05-01"),
        (VaccinationState::Done, None)
    );
    assert_eq!(state("Tetanus", "2026-05-01").0, VaccinationState::Later);
    // The latest shot first.
    assert_eq!(list[0].name, "Hepatitis");
    let overview = rosa
        .core
        .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        .unwrap();
    assert_eq!(overview.vaccinations, list);

    assert!(is_invalid(rosa.core.save_vaccination(
        me.clone(),
        shot("Flu", "2026-12-24", "2026-12-24")
    )));
}

#[tokio::test]
async fn the_overview_lists_visits_from_today_on_and_medicines_still_in_course() {
    let (_family, rosa, me) = rosa().await;
    let visit = |hour: i64, day: &str, doctor: &str| VisitDraft {
        id: String::new(),
        episode: String::new(),
        at: at(day, hour, 0),
        doctor: doctor.to_owned(),
        reason: "check".to_owned(),
        note: String::new(),
    };
    for draft in [
        visit(9, "2026-12-30", "Dr. Late"),
        visit(9, "2026-12-23", "Dr. Past"),
        visit(15, TODAY, "Dr. Today"),
    ] {
        rosa.core.save_visit(me.clone(), draft).unwrap();
    }
    let mut ended = ibuprofen(&[]);
    ended.name = "Amoxicillin".to_owned();
    ended.from = "2026-12-10".to_owned();
    ended.to = "2026-12-20".to_owned();
    rosa.core.save_medication(me.clone(), ended).unwrap();
    rosa.core
        .save_medication(me.clone(), ibuprofen(&[]))
        .unwrap();
    let o = rosa
        .core
        .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        .unwrap();
    let doctors: Vec<&str> = o.visits.iter().map(|v| v.doctor.as_str()).collect();
    assert_eq!(doctors, ["Dr. Today", "Dr. Late"]);
    assert_eq!(o.medications.len(), 1);
    assert_eq!(o.medications[0].name, "Ibuprofen");
    assert_eq!(o.medications[0].times, ["08:00", "20:00"]);
    // Both are in the list of every medicine.
    assert_eq!(rosa.core.medications(me.clone()).unwrap().len(), 2);
    // An open dose is in today's doses.
    assert_eq!(o.doses.len(), 2);
    assert!(o.doses.iter().all(|d| d.state == DoseState::Open));
}

#[tokio::test]
async fn what_is_out_of_range_unknown_or_not_allowed_is_refused() {
    let (_family, rosa, me) = rosa().await;
    let cold = rosa
        .core
        .save_episode(me.clone(), episode("Cold", "2026-12-22", ""))
        .unwrap();
    let save_symptom = |d: SymptomDraft| rosa.core.save_symptom(me.clone(), d);
    let at_noon = at(TODAY, 12, 0);
    assert!(is_invalid(save_symptom(symptom(
        &cold, "sneezing", at_noon, 1
    ))));
    assert!(is_invalid(save_symptom(symptom(
        &cold, "cough", at_noon, 0
    ))));
    assert!(is_invalid(save_symptom(symptom(
        &cold, "cough", at_noon, 4
    ))));
    assert!(is_invalid(save_symptom(symptom(
        "0123", "cough", at_noon, 1
    ))));
    assert!(is_invalid(save_symptom(symptom("", "cough", at_noon, 1))));
    let save_temp = |d: TemperatureDraft| rosa.core.save_temperature(me.clone(), d);
    assert!(is_invalid(save_temp(temperature(&cold, at_noon, 2999))));
    assert!(is_invalid(save_temp(temperature(&cold, at_noon, 4501))));
    assert!(save_temp(temperature(&cold, at_noon, 3000)).is_ok());
    assert!(is_invalid(
        rosa.core.save_episode(me.clone(), episode("", TODAY, ""))
    ));
    assert!(is_invalid(
        rosa.core
            .save_episode(me.clone(), episode("x", "24.12.", ""))
    ));
    assert!(is_invalid(
        rosa.core
            .save_episode(me.clone(), episode("x", TODAY, "2026-12-23"))
    ));
    assert!(rosa.core.symptoms(me.clone(), cold).unwrap().is_empty());

    let save_med = |f: &dyn Fn(&mut MedicationDraft)| {
        let mut draft = ibuprofen(&[]);
        f(&mut draft);
        rosa.core.save_medication(me.clone(), draft)
    };
    // A medicine is not "after done", and has its times and days right.
    assert!(is_invalid(save_med(
        &|d| d.repeat = RepeatRule::AfterDone { days: 3 }
    )));
    assert!(is_invalid(save_med(
        &|d| d.repeat = RepeatRule::Days { every: 0 }
    )));
    assert!(is_invalid(
        save_med(&|d| d.times = vec!["25:00".to_owned()])
    ));
    assert!(is_invalid(save_med(
        &|d| d.times = vec!["8:00 am".to_owned()]
    )));
    assert!(is_invalid(save_med(&|d| {
        d.times = (0..13).map(|h| format!("{h:02}:00")).collect();
    })));
    assert!(is_invalid(save_med(&|d| d.to = "2026-12-01".to_owned())));
    assert!(is_invalid(save_med(&|d| d.from = "soon".to_owned())));
    assert!(is_invalid(save_med(&|d| d.name = " ".to_owned())));
    assert!(is_invalid(save_med(&|d| d.dose = "x".repeat(81))));
    assert!(is_invalid(save_med(&|d| d.remind = vec![String::new()])));
    assert!(rosa.core.medications(me.clone()).unwrap().is_empty());

    // Keys of doses that are not.
    let vault = rosa.core.vault_of(&me, HealthArea::Illness).unwrap();
    let med = rosa
        .core
        .save_medication(me.clone(), ibuprofen(&[]))
        .unwrap();
    for key in [
        "nonsense".to_owned(),
        format!("pill|{}|{med}|{TODAY}|08:00", vault.id),
        format!("med|{}|{med}|{TODAY}|8am", vault.id),
        format!("med|{}|{med}|soon|08:00", vault.id),
        format!("med|{}|{med}|{TODAY}|09:00", vault.id),
        format!("med|{}|0123|{TODAY}|08:00", vault.id),
    ] {
        assert!(is_invalid(rosa.core.answer_dose(key, true)), "a key");
    }
    // A vault that is none, or that is not an illness vault.
    let fitness = rosa.core.vault_of(&me, HealthArea::Fitness).unwrap();
    assert_eq!(
        problem_of(
            rosa.core
                .answer_dose(format!("med|{}|{med}|{TODAY}|08:00", fitness.id), true)
        ),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(
            rosa.core
                .answer_dose(format!("med|{}|{med}|{TODAY}|08:00", "0".repeat(32)), true)
        ),
        HealthProblem::NotAllowed
    );
}

#[tokio::test]
async fn a_locked_phone_a_missing_set_up_and_a_missing_key_give_tidy_errors_and_no_reminders() {
    let (family, rosa) = Family::start().await;
    let me = rosa.id();
    assert_eq!(
        problem_of(
            rosa.core
                .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        ),
        HealthProblem::NotSetUp
    );
    // Nobody has keys yet: nothing rings and nothing fails.
    assert!(reminders(&rosa).is_empty());

    rosa.set_up().await;
    rosa.core
        .save_medication(me.clone(), ibuprofen(&[&me]))
        .unwrap();
    rosa.core.health_lock();
    assert_eq!(
        problem_of(rosa.core.medication_day(me.clone(), TODAY.to_owned())),
        HealthProblem::Locked
    );
    assert_eq!(
        problem_of(rosa.core.save_episode(me.clone(), episode("x", TODAY, ""))),
        HealthProblem::Locked
    );
    assert_eq!(reminders(&rosa).len(), 2);

    // The identity is gone from the phone: no reminders, no failure.
    rosa.phone.secrets.values.lock().unwrap().clear();
    let without_keys = rosa.phone.start();
    let rings = without_keys
        .reminders(
            space(&rosa),
            me.clone(),
            at(TODAY, 0, 0),
            at("2026-12-25", 0, 0),
            "UTC".to_owned(),
        )
        .unwrap();
    assert!(rings.is_empty());
    assert_eq!(
        problem_of(without_keys.medication_day(me.clone(), TODAY.to_owned())),
        HealthProblem::NoKeys
    );

    // Somebody who was given no key for this vault.
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    ben.set_up().await;
    ben.refresh().await;
    assert_eq!(
        problem_of(
            ben.core
                .illness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        ),
        HealthProblem::NotAllowed
    );
    // Reminders are for the signed-in person only.
    let others = ben
        .core
        .reminders(
            space(&ben),
            me,
            at(TODAY, 0, 0),
            at("2026-12-25", 0, 0),
            "UTC".to_owned(),
        )
        .unwrap();
    assert!(others.is_empty());
}
