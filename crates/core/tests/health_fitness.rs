//! Fitness in the sealed vault: workouts, weight, sleep and steps, what the
//! overview adds up, and what a health service's import may and may not do.

mod common;

use common::family::{Family, Member, rosa_and_ben};
use lafamilia_core::{
    CoreError, FitnessOverview, HealthArea, HealthProblem, ImportedData, ImportedEntry, SleepDraft,
    StepsDraft, WeightDraft, WorkoutDraft, workout_sports,
};
use lafamilia_model::Day;
use serde_json::json;

const TODAY: &str = "2026-12-24";

/// Milliseconds since 1970 at `hour:minute` UTC of a day.
fn at(day: &str, hour: i64, minute: i64) -> i64 {
    let day: Day = day.parse().unwrap();
    day.epoch_days() * 86_400_000 + (hour * 60 + minute) * 60_000
}

fn workout(sport: &str, day: &str, minutes: u32) -> WorkoutDraft {
    WorkoutDraft {
        id: String::new(),
        sport: sport.to_owned(),
        at: at(day, 7, 0),
        minutes,
        metres: 0,
        kcal: 0,
        effort: 0,
        note: String::new(),
        source: String::new(),
    }
}

fn weight(day: &str, grams: u32) -> WeightDraft {
    WeightDraft {
        id: String::new(),
        at: at(day, 8, 0),
        grams,
        note: String::new(),
        source: String::new(),
    }
}

fn sleep(from: i64, to: i64) -> SleepDraft {
    SleepDraft {
        id: String::new(),
        from,
        to,
        quality: 3,
        source: String::new(),
    }
}

fn steps(day: &str, count: u32) -> StepsDraft {
    StepsDraft {
        id: String::new(),
        day: day.to_owned(),
        count,
        source: String::new(),
    }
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

async fn rosa() -> (Family, Member, String) {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    (family, rosa, me)
}

fn overview(rosa: &Member, me: &str, today: &str) -> FitnessOverview {
    rosa.core
        .fitness_overview(me.to_owned(), today.to_owned(), "UTC".to_owned())
        .unwrap()
}

#[tokio::test]
async fn the_overview_adds_up_the_week_the_steps_the_weight_and_the_sleep() {
    let (_family, rosa, me) = rosa().await;
    let save = |draft| rosa.core.save_workout(me.clone(), draft).unwrap();
    // Thursday 24 December: this week began on Monday the 21st.
    save(workout("run", "2026-12-21", 30));
    save(workout("run", "2026-12-22", 20));
    save(workout("strength", "2026-12-22", 40));
    save(workout("walk", TODAY, 15));
    save(workout("swim", "2026-12-14", 30));
    save(workout("yoga", "2026-12-07", 20));
    // What lies ahead is not counted yet.
    save(workout("hike", "2026-12-26", 300));

    for (day, count) in [
        (TODAY, 4000),
        (TODAY, 6000),
        ("2026-12-23", 3000),
        ("2026-12-18", 1000),
        ("2026-12-17", 9999),
    ] {
        rosa.core.save_steps(me.clone(), steps(day, count)).unwrap();
    }

    for (day, grams) in [
        ("2026-11-20", 80_000),
        ("2026-11-25", 79_000),
        (TODAY, 78_500),
    ] {
        rosa.core
            .save_weight(me.clone(), weight(day, grams))
            .unwrap();
    }

    // Eight, seven and six hours.
    for (from, to) in [
        (at("2026-12-23", 23, 0), at(TODAY, 7, 0)),
        (at("2026-12-22", 23, 0), at("2026-12-23", 6, 0)),
        (at("2026-12-21", 23, 0), at("2026-12-22", 5, 0)),
    ] {
        rosa.core.save_sleep(me.clone(), sleep(from, to)).unwrap();
    }

    let o = overview(&rosa, &me, TODAY);
    assert_eq!(o.week_start, "2026-12-21");
    let per_day: Vec<u32> = o.minutes_per_day.iter().map(|d| d.minutes).collect();
    assert_eq!(per_day, [30, 60, 0, 15, 0, 0, 0]);
    assert_eq!(o.minutes_per_day[0].day, "2026-12-21");
    assert_eq!(o.minutes_per_day[6].day, "2026-12-27");
    assert_eq!(o.week_minutes, 105);
    let sports: Vec<(&str, u32)> = o
        .minutes_per_sport
        .iter()
        .map(|s| (s.sport.as_str(), s.minutes))
        .collect();
    assert_eq!(sports, [("run", 50), ("strength", 40), ("walk", 15)]);

    // Seven days up to today; of two counts for a day the larger.
    let counts: Vec<u32> = o.steps_per_day.iter().map(|d| d.count).collect();
    assert_eq!(counts, [1000, 0, 0, 0, 0, 3000, 6000]);
    assert_eq!(o.steps_per_day[0].day, "2026-12-18");
    assert_eq!(o.steps_per_day[6].day, TODAY);

    assert_eq!(o.weight.as_ref().unwrap().grams, 78_500);
    // From the first weight within 30 days (25 November), not the older one.
    assert_eq!(o.weight_change_grams, Some(-500));
    let series: Vec<u32> = o.weight_series.iter().map(|w| w.grams).collect();
    assert_eq!(series, [80_000, 79_000, 78_500]);

    let last = o.last_sleep.unwrap();
    assert_eq!(last.to, at(TODAY, 7, 0));
    assert_eq!(last.minutes, 480);
    assert_eq!(o.sleep_average_minutes, Some((480 + 420 + 360) / 3));

    assert_eq!(o.streak_weeks, 3);
    assert!(o.can_write);
}

#[tokio::test]
async fn a_week_that_has_no_workout_yet_does_not_end_the_streak_but_a_missed_one_does() {
    let (_family, rosa, me) = rosa().await;
    for day in ["2026-12-07", "2026-12-14", "2026-12-21"] {
        rosa.core
            .save_workout(me.clone(), workout("walk", day, 10))
            .unwrap();
    }
    // Monday 28 December: nothing yet this week, last week counts.
    assert_eq!(overview(&rosa, &me, "2026-12-28").streak_weeks, 3);
    assert_eq!(overview(&rosa, &me, "2026-12-27").streak_weeks, 3);
    // A whole week without: the streak is over.
    assert_eq!(overview(&rosa, &me, "2027-01-05").streak_weeks, 0);
    // Nothing at all: no weight, no sleep, an empty week.
    let empty = overview(&rosa, &me, "2026-01-05");
    assert_eq!(empty.week_minutes, 0);
    assert!(empty.weight.is_none() && empty.last_sleep.is_none());
    assert_eq!(empty.weight_change_grams, None);
    assert_eq!(empty.sleep_average_minutes, None);
}

#[tokio::test]
async fn a_single_weight_has_no_change_and_the_lists_come_back_latest_first() {
    let (_family, rosa, me) = rosa().await;
    rosa.core
        .save_weight(me.clone(), weight(TODAY, 70_000))
        .unwrap();
    let o = overview(&rosa, &me, TODAY);
    assert_eq!(o.weight_change_grams, None);
    assert_eq!(o.weight_series.len(), 1);

    let first = rosa
        .core
        .save_workout(me.clone(), workout("run", "2026-12-01", 30))
        .unwrap();
    rosa.core
        .save_workout(me.clone(), workout("walk", "2026-12-03", 20))
        .unwrap();
    let list = |from: &str, to: &str| {
        rosa.core
            .workouts(me.clone(), from.to_owned(), to.to_owned(), "UTC".to_owned())
            .unwrap()
    };
    let found = list("2026-12-01", "2026-12-31");
    assert_eq!(
        found.iter().map(|w| w.sport.as_str()).collect::<Vec<_>>(),
        ["walk", "run"]
    );
    assert_eq!(list("2026-12-02", "2026-12-31").len(), 1);

    // Saving with an id replaces; deleting removes.
    let mut edit = workout("cycle", "2026-12-01", 45);
    edit.id = first.clone();
    assert_eq!(rosa.core.save_workout(me.clone(), edit).unwrap(), first);
    let found = list("2026-12-01", "2026-12-01");
    assert_eq!((found[0].sport.as_str(), found[0].minutes), ("cycle", 45));
    rosa.core.delete_workout(me.clone(), first.clone()).unwrap();
    assert_eq!(list("2026-12-01", "2026-12-31").len(), 1);
    // What is gone cannot be edited or deleted again.
    assert!(is_invalid(rosa.core.delete_workout(me.clone(), first)));
    assert_eq!(workout_sports().len(), 9);
}

#[tokio::test]
async fn importing_twice_adds_nothing_and_a_bigger_step_count_adds_one() {
    let (_family, rosa, me) = rosa().await;
    let batch = |count: u32| {
        vec![
            ImportedEntry {
                source: "hc:run:1".to_owned(),
                data: ImportedData::Workout {
                    sport: "run".to_owned(),
                    at: at(TODAY, 6, 30),
                    minutes: 35,
                    metres: 6000,
                    kcal: 400,
                },
            },
            ImportedEntry {
                source: "hc:weight:1".to_owned(),
                data: ImportedData::Weight {
                    at: at(TODAY, 8, 0),
                    grams: 71_200,
                },
            },
            ImportedEntry {
                source: "hc:sleep:1".to_owned(),
                data: ImportedData::Sleep {
                    from: at("2026-12-23", 22, 30),
                    to: at(TODAY, 6, 30),
                },
            },
            ImportedEntry {
                source: "hc:steps:2026-12-24".to_owned(),
                data: ImportedData::Steps {
                    day: TODAY.to_owned(),
                    count,
                },
            },
            // The same id twice in one batch is one entry.
            ImportedEntry {
                source: "hc:weight:1".to_owned(),
                data: ImportedData::Weight {
                    at: at(TODAY, 8, 0),
                    grams: 71_200,
                },
            },
        ]
    };
    assert_eq!(
        rosa.core.fitness_import(me.clone(), batch(3000)).unwrap(),
        4
    );
    assert_eq!(
        rosa.core.fitness_import(me.clone(), batch(3000)).unwrap(),
        0
    );
    // The day's total grows: a larger count is news, a smaller one is not.
    assert_eq!(
        rosa.core.fitness_import(me.clone(), batch(5000)).unwrap(),
        1
    );
    assert_eq!(
        rosa.core.fitness_import(me.clone(), batch(4000)).unwrap(),
        0
    );

    let o = overview(&rosa, &me, TODAY);
    assert_eq!(o.week_minutes, 35);
    assert_eq!(o.steps_per_day[6].count, 5000);
    assert_eq!(o.weight.unwrap().grams, 71_200);
    assert_eq!(o.last_sleep.unwrap().minutes, 480);
    let run = &rosa
        .core
        .workouts(
            me.clone(),
            TODAY.to_owned(),
            TODAY.to_owned(),
            "UTC".to_owned(),
        )
        .unwrap()[0];
    assert_eq!(
        (run.metres, run.kcal, run.source.as_str()),
        (6000, 400, "hc:run:1")
    );

    // One bad entry adds none of the batch.
    let mut bad = batch(9000);
    bad[0].source = "hc:run:2".to_owned();
    bad.push(ImportedEntry {
        source: "hc:run:3".to_owned(),
        data: ImportedData::Workout {
            sport: "run".to_owned(),
            at: at(TODAY, 6, 30),
            minutes: 0,
            metres: 0,
            kcal: 0,
        },
    });
    assert!(is_invalid(rosa.core.fitness_import(me.clone(), bad)));
    assert_eq!(overview(&rosa, &me, TODAY).week_minutes, 35);
    assert!(is_invalid(rosa.core.fitness_import(
        me.clone(),
        vec![ImportedEntry {
            source: " ".to_owned(),
            data: ImportedData::Steps {
                day: TODAY.to_owned(),
                count: 1
            }
        }]
    )));
}

#[tokio::test]
async fn what_is_out_of_range_or_badly_written_is_refused() {
    let (_family, rosa, me) = rosa().await;
    let save = |draft: WorkoutDraft| rosa.core.save_workout(me.clone(), draft);
    assert!(is_invalid(save(workout("quidditch", TODAY, 30))));
    assert!(is_invalid(save(workout("run", TODAY, 0))));
    assert!(is_invalid(save(workout("run", TODAY, 1441))));
    let mut w = workout("run", TODAY, 30);
    w.effort = 6;
    assert!(is_invalid(save(w)));
    let mut w = workout("run", TODAY, 30);
    w.at = -1;
    assert!(is_invalid(save(w)));
    let mut w = workout("run", TODAY, 30);
    w.note = "x".repeat(501);
    assert!(is_invalid(save(w)));
    let mut w = workout("run", TODAY, 30);
    w.id = "0123".to_owned();
    assert!(is_invalid(save(w)));

    assert!(is_invalid(
        rosa.core.save_weight(me.clone(), weight(TODAY, 999))
    ));
    assert!(is_invalid(
        rosa.core.save_weight(me.clone(), weight(TODAY, 500_001))
    ));
    // A sleep ends after it began and lasts at most a day.
    let from = at("2026-12-23", 23, 0);
    assert!(is_invalid(
        rosa.core.save_sleep(me.clone(), sleep(from, from))
    ));
    assert!(is_invalid(
        rosa.core
            .save_sleep(me.clone(), sleep(from, from + 86_400_001))
    ));
    let mut s = sleep(from, from + 3_600_000);
    s.quality = 6;
    assert!(is_invalid(rosa.core.save_sleep(me.clone(), s)));
    assert!(is_invalid(
        rosa.core.save_steps(me.clone(), steps("2026-13-01", 5))
    ));
    assert!(is_invalid(
        rosa.core.save_steps(me.clone(), steps("24.12.2026", 5))
    ));
    assert!(is_invalid(
        rosa.core.save_steps(me.clone(), steps(TODAY, 200_001))
    ));

    // A day that is not one, and a range that is too long or backwards.
    assert!(is_invalid(rosa.core.fitness_overview(
        me.clone(),
        "tomorrow".to_owned(),
        "UTC".to_owned()
    )));
    let list = |from: &str, to: &str| {
        rosa.core
            .workouts(me.clone(), from.into(), to.into(), "UTC".to_owned())
    };
    assert!(is_invalid(list("2026-01-01", "2027-12-31")));
    assert!(is_invalid(list("2026-12-02", "2026-12-01")));
    // Nothing of it was written.
    assert!(list("2026-01-01", "2026-12-31").unwrap().is_empty());
}

#[tokio::test]
async fn a_record_that_is_malformed_or_unknown_is_left_out_of_the_list_not_the_list() {
    let (_family, rosa, me) = rosa().await;
    rosa.core
        .save_workout(me.clone(), workout("run", TODAY, 30))
        .unwrap();
    let vault = rosa.core.vault_of(&me, HealthArea::Fitness).unwrap();
    let put = |fields: Vec<(&str, serde_json::Value)>| {
        rosa.core
            .vault_put(
                &vault,
                &rosa.core.new_record_id().unwrap(),
                fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            )
            .unwrap();
    };
    put(vec![("kind", json!("workout")), ("minutes", json!("lots"))]);
    put(vec![("kind", json!("workout")), ("at", json!(1.5))]);
    put(vec![("kind", json!("weight")), ("grams", json!(-4))]);
    put(vec![("kind", json!("from_the_future")), ("x", json!(1))]);
    put(vec![("note", json!("no kind at all"))]);
    // An unknown sport from a newer app shows as "other".
    put(vec![
        ("kind", json!("workout")),
        ("sport", json!("curling")),
        ("at", json!(at(TODAY, 9, 0))),
        ("minutes", json!(20)),
    ]);
    let found = rosa
        .core
        .workouts(
            me.clone(),
            TODAY.to_owned(),
            TODAY.to_owned(),
            "UTC".to_owned(),
        )
        .unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().any(|w| w.sport == "other" && w.minutes == 20));
    assert_eq!(overview(&rosa, &me, TODAY).week_minutes, 50);
}

#[tokio::test]
async fn a_locked_phone_a_missing_set_up_and_a_vault_nobody_gave_a_key_for_say_so() {
    let (family, rosa) = Family::start().await;
    let me = rosa.id();
    // Before set-up.
    assert_eq!(
        problem_of(
            rosa.core
                .fitness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        ),
        HealthProblem::NotSetUp
    );
    rosa.set_up().await;
    rosa.core.save_steps(me.clone(), steps(TODAY, 10)).unwrap();
    rosa.core.health_lock();
    assert_eq!(
        problem_of(
            rosa.core
                .fitness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        ),
        HealthProblem::Locked
    );
    assert_eq!(
        problem_of(rosa.core.save_steps(me.clone(), steps(TODAY, 20))),
        HealthProblem::Locked
    );
    rosa.core.health_unlock().unwrap();
    assert_eq!(overview(&rosa, &me, TODAY).steps_per_day[6].count, 10);

    // Somebody who was given no key for it.
    let ben = family
        .join(&rosa, "Ben", lafamilia_core::MemberRole::Adult)
        .await;
    ben.set_up().await;
    ben.refresh().await;
    assert_eq!(
        problem_of(
            ben.core
                .fitness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        ),
        HealthProblem::NotAllowed
    );
    // A phone that has no keys of its own.
    let two = family.another_phone(&rosa).await;
    two.core.health_lock();
    assert_eq!(
        problem_of(two.core.workouts(
            me.clone(),
            TODAY.to_owned(),
            TODAY.to_owned(),
            "UTC".to_owned()
        )),
        HealthProblem::Locked
    );
}

#[tokio::test]
async fn a_partner_who_is_shared_the_fitness_vault_reads_it_and_cannot_write() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .save_workout(me.clone(), workout("run", TODAY, 30))
        .unwrap();
    rosa.share(&me, HealthArea::Fitness, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    let theirs = ben
        .core
        .fitness_overview(me.clone(), TODAY.to_owned(), "UTC".to_owned())
        .unwrap();
    assert_eq!(theirs.week_minutes, 30);
    assert!(!theirs.can_write);
    assert_eq!(
        problem_of(ben.core.save_workout(me.clone(), workout("run", TODAY, 5))),
        HealthProblem::NotAllowed
    );
}

#[tokio::test]
async fn a_day_begins_at_midnight_where_the_person_is() {
    let (_family, rosa, _ben) = rosa_and_ben().await;
    let me = rosa.id();
    let mut late = workout("run", "2026-12-20", 30);
    late.at = at("2026-12-20", 23, 30);
    rosa.core.save_workout(me.clone(), late).unwrap();
    let week = |zone: &str| {
        rosa.core
            .fitness_overview(me.clone(), TODAY.to_owned(), zone.to_owned())
            .unwrap()
            .week_minutes
    };
    assert_eq!(week("UTC"), 0);
    assert_eq!(week("Europe/Berlin"), 30);
    let refused =
        rosa.core
            .fitness_overview(me.clone(), TODAY.to_owned(), "Nowhere/Town".to_owned());
    assert!(matches!(refused, Err(CoreError::Invalid { .. })));
}
