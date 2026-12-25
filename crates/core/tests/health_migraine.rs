//! The migraine diary in the sealed vault: the attack functions that work
//! while the phone is locked and offline, two phones writing one attack, and
//! what a phone shows of medicines while it asks for the screen lock.

mod common;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::family::{Family, Member, rosa_and_ben};
use lafamilia_core::{
    AttackDraft, AttackState, CoreError, CycleDayDraft, CycleSettings, Effect, HealthArea,
    HealthPrefs, HealthProblem, HealthState, MedicationDraft, MigraineDoseDraft,
    MigraineMedicineDraft, MigraineNow, MigrainePerson, Pain, RepeatRule, Said, VaultEntry,
};
use lafamilia_crypto::Identity;
use lafamilia_model::{Day, Time, local_day, local_ms};
use serde_json::{Value, json};

const ZONE: &str = "Europe/Berlin";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

fn now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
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

/// Writes a record into the migraine vault of `person`, as only a test may.
fn put(member: &Member, person: &str, fields: Vec<(&str, Value)>) -> String {
    let vault = member.core.vault_of(person, HealthArea::Migraine).unwrap();
    let id = member.core.new_record_id().unwrap();
    member
        .core
        .vault_put(
            &vault,
            &id,
            fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        )
        .unwrap();
    id
}

fn turn_on(member: &Member, person: &str) {
    put(
        member,
        person,
        vec![
            ("kind", json!("migraine_settings")),
            ("enabled", json!(true)),
            ("since", json!("2026-01-01")),
            ("saved", json!(now())),
        ],
    );
}

fn medicine(member: &Member, person: &str, name: &str, counts: bool) -> String {
    put(
        member,
        person,
        vec![
            ("kind", json!("migraine_medicine")),
            ("name", json!(name)),
            ("dose", json!("400 mg")),
            ("counts", json!(counts)),
        ],
    )
}

/// What the migraine vault of `person` holds of one kind.
fn records(member: &Member, person: &str, kind: &str) -> Vec<VaultEntry> {
    let vault = member.core.vault_of(person, HealthArea::Migraine).unwrap();
    member
        .core
        .vault_records(&vault)
        .unwrap()
        .records
        .into_iter()
        .filter(|entry| entry.fields.get("kind") == Some(&json!(kind)))
        .collect()
}

fn attacks(member: &Member, person: &str) -> Vec<VaultEntry> {
    records(member, person, "migraine_attack")
}

fn start(member: &Member, person: &str, at: i64) -> String {
    member
        .core
        .migraine_start(person.to_owned(), at, ZONE.to_owned(), false)
        .unwrap()
}

fn id_of(key: &str) -> String {
    key.rsplit('|').next().unwrap().to_owned()
}

fn now_of(member: &Member) -> MigraineNow {
    member.core.migraine_now(now()).unwrap()
}

async fn rosa() -> (Family, Member, String) {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    turn_on(&rosa, &me);
    (family, rosa, me)
}

/// Rosa and a second phone of hers, both with the diary on and synced.
async fn two_phones() -> (Family, Member, Member, String) {
    let (family, one, me) = rosa().await;
    let two = family.another_phone(&one).await;
    one.sync().await;
    two.sync().await;
    (family, one, two, me)
}

async fn settle(phones: &[&Member]) {
    for _ in 0..3 {
        for phone in phones {
            phone.sync().await;
        }
    }
}

fn draft() -> AttackDraft {
    AttackDraft::default()
}

#[tokio::test]
async fn every_action_of_a_running_attack_works_locked_and_offline() {
    let (_family, rosa, me) = rosa().await;
    let ibuprofen = medicine(&rosa, &me, "Ibuprofen", true);
    rosa.core.health_lock();
    rosa.offline(true);
    let locked = |rosa: &Member| {
        assert_eq!(rosa.core.health_state().unwrap(), HealthState::Locked);
    };

    let began = now() - 3 * HOUR;
    let key = start(&rosa, &me, began);
    locked(&rosa);
    // A second tap is the same attack.
    assert_eq!(start(&rosa, &me, now() - HOUR), key);

    let mut says = draft();
    says.pain = Some(Pain::Severe);
    says.nausea = Some(Said::Yes);
    says.triggers = Some(vec!["sleep".to_owned(), "stress".to_owned()]);
    says.note = Some("after the flight".to_owned());
    rosa.core.migraine_note(key.clone(), says).unwrap();

    let dose = rosa
        .core
        .migraine_take(
            key.clone(),
            ibuprofen.clone(),
            now() - 150 * MINUTE,
            ZONE.to_owned(),
        )
        .unwrap();
    let unnamed = rosa
        .core
        .migraine_take(
            key.clone(),
            String::new(),
            now() - 100 * MINUTE,
            ZONE.to_owned(),
        )
        .unwrap();
    assert_ne!(dose, unnamed);

    let shown = now_of(&rosa);
    assert!(shown.enabled);
    assert_eq!(shown.running.len(), 1);
    let running = &shown.running[0];
    assert_eq!(
        (running.key.as_str(), running.person.as_str()),
        (key.as_str(), me.as_str())
    );
    assert_eq!(running.attack.state, AttackState::Running);
    assert_eq!(running.attack.pain, Pain::Severe);
    assert_eq!(running.attack.nausea, Said::Yes);
    assert_eq!(running.attack.triggers, ["sleep", "stress"]);
    assert_eq!(running.attack.note, "after the flight");
    assert_eq!(running.attack.doses.len(), 2);
    assert_eq!(running.attack.doses[0].name, "Ibuprofen");
    assert_eq!(running.medicines.len(), 1);
    // Two hours have passed since the first dose, and nobody answered.
    assert!(running.asks_effect);
    assert!(!running.can_cancel);
    assert!(!running.long);
    assert!(shown.next_change_ms.is_some());

    // One answer for all the doses that are due.
    rosa.core
        .migraine_effect(key.clone(), Effect::Better, now())
        .unwrap();
    let doses = &now_of(&rosa).running[0].attack.doses;
    assert_eq!(doses[0].effect, Effect::Better);
    assert_eq!(doses[1].effect, Effect::NotSaid);
    // Answered once, nothing waits and nothing is written.
    rosa.core
        .migraine_effect(key.clone(), Effect::None, now())
        .unwrap();
    assert_eq!(
        now_of(&rosa).running[0].attack.doses[0].effect,
        Effect::Better
    );
    // A wrong tap is taken back: the question is due again.
    rosa.core
        .migraine_effect(key.clone(), Effect::NotSaid, now())
        .unwrap();
    let shown = now_of(&rosa);
    assert_eq!(shown.running[0].attack.doses[0].effect, Effect::NotSaid);
    assert!(shown.running[0].asks_effect);
    rosa.core
        .migraine_effect(key.clone(), Effect::Better, now())
        .unwrap();

    rosa.core.migraine_untake(key.clone(), unnamed).unwrap();
    assert_eq!(now_of(&rosa).running[0].attack.doses.len(), 1);

    rosa.core.migraine_still(key.clone(), now()).unwrap();

    let ended = now() - MINUTE;
    rosa.core.migraine_end(key.clone(), ended).unwrap();
    assert!(now_of(&rosa).running.is_empty());
    assert!(is_invalid(rosa.core.migraine_still(key.clone(), now())));

    rosa.core.migraine_resume(key.clone()).unwrap();
    assert_eq!(now_of(&rosa).running.len(), 1);
    assert!(is_invalid(rosa.core.migraine_resume(key)));

    // One begun by mistake is taken back in its first ten minutes.
    std::thread::sleep(Duration::from_millis(5));
    let mistaken = rosa
        .core
        .migraine_start(me.clone(), now(), ZONE.to_owned(), true)
        .unwrap();
    assert_eq!(now_of(&rosa).running.len(), 1);
    assert!(now_of(&rosa).running[0].can_cancel);
    rosa.core.migraine_cancel(mistaken).unwrap();
    locked(&rosa);
    // The old attack was marked as one with no known end when the new one
    // began; taking the new one back takes that back, and the old one runs.
    rosa.core.health_unlock().unwrap();
    assert_eq!(attacks(&rosa, &me).len(), 1);
    assert_eq!(now_of(&rosa).running.len(), 1);
    let first = attacks(&rosa, &me)[0].id.clone();
    let vault = rosa.core.vault_of(&me, HealthArea::Migraine).unwrap().id;
    rosa.core
        .migraine_still(format!("mig|{vault}|{first}"), now())
        .unwrap();
    assert_eq!(now_of(&rosa).running.len(), 1);
}

#[tokio::test]
async fn an_attack_that_is_not_the_first_ten_minutes_old_cannot_be_taken_back() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 11 * MINUTE);
    assert!(is_invalid(rosa.core.migraine_cancel(key.clone())));
    assert_eq!(attacks(&rosa, &me).len(), 1);
}

#[tokio::test]
async fn a_new_attack_closes_the_open_one_without_an_end_and_does_not_swallow_it() {
    let (_family, rosa, me) = rosa().await;
    let first = start(&rosa, &me, now() - 5 * HOUR);
    // The old one was signed just now, so a new one cannot begin before.
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    rosa.core.migraine_note(first.clone(), says).unwrap();
    assert!(is_invalid(rosa.core.migraine_start(
        me.clone(),
        now() - HOUR,
        ZONE.to_owned(),
        true
    )));
    std::thread::sleep(Duration::from_millis(5));
    let second = rosa
        .core
        .migraine_start(me.clone(), now(), ZONE.to_owned(), true)
        .unwrap();
    assert_ne!(first, second);
    let shown = now_of(&rosa);
    assert_eq!(shown.running.len(), 1);
    assert_eq!(shown.running[0].key, second);
    // The first one stays as it was, without an end, and cannot be resumed.
    assert!(is_invalid(rosa.core.migraine_still(first.clone(), now())));
    assert!(is_invalid(rosa.core.migraine_resume(first)));
    // The end of the first is before the second begins.
    assert!(attacks(&rosa, &me).len() == 2);
}

#[tokio::test]
async fn an_end_before_the_start_or_after_the_next_attack_is_refused() {
    let (_family, rosa, me) = rosa().await;
    let first = start(&rosa, &me, now() - 6 * HOUR);
    assert!(is_invalid(
        rosa.core.migraine_end(first.clone(), now() - 7 * HOUR)
    ));
    assert!(is_invalid(
        rosa.core.migraine_end(first.clone(), now() + HOUR)
    ));
    std::thread::sleep(Duration::from_millis(5));
    let second_at = now() - 2 * HOUR;
    rosa.core
        .migraine_start(me.clone(), second_at, ZONE.to_owned(), true)
        .unwrap();
    assert!(is_invalid(
        rosa.core.migraine_end(first.clone(), second_at + MINUTE)
    ));
    rosa.core.migraine_end(first, second_at - MINUTE).unwrap();
}

#[tokio::test]
async fn two_phones_start_apart_and_one_ends_it() {
    let (family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    assert_ne!(key_one, key_two);
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;

    // Both records are there, and each phone sees one attack.
    for phone in [&one, &two] {
        assert_eq!(attacks(phone, &me).len(), 2);
        assert_eq!(now_of(phone).running.len(), 1);
    }
    two.core.migraine_end(key_two, now() - 10 * MINUTE).unwrap();
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        assert!(now_of(phone).running.is_empty());
        let held = attacks(phone, &me);
        assert_eq!(held.len(), 1);
        assert!(held[0].fields.get("end").and_then(Value::as_i64).unwrap() > 0);
    }
    drop(family);
}

#[tokio::test]
async fn tidying_up_on_both_phones_leaves_one_record_with_what_both_said() {
    let (_family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    assert_eq!(attacks(&one, &me).len(), 2);

    // Neither has seen the other's tidying up when it writes.
    one.offline(true);
    two.offline(true);
    let mut says = draft();
    says.pain = Some(Pain::Moderate);
    one.core.migraine_note(key_one.clone(), says).unwrap();
    let mut says = draft();
    says.side = Some(lafamilia_core::Side::Left);
    two.core.migraine_note(key_two.clone(), says).unwrap();
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;

    for phone in [&one, &two] {
        let held = attacks(phone, &me);
        assert_eq!(held.len(), 1);
        let kept = id_of(&key_one).min(id_of(&key_two));
        assert_eq!(held[0].id, kept);
        let other = id_of(&key_one).max(id_of(&key_two));
        assert_eq!(held[0].fields.get("joined"), Some(&json!([other])));
        let running = &now_of(phone).running[0].attack;
        assert_eq!(running.pain, Pain::Moderate);
        assert_eq!(running.side, lafamilia_core::Side::Left);
    }
}

#[tokio::test]
async fn a_tap_with_an_id_that_was_tidied_away_still_works() {
    let (_family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;

    // The phone with the smaller id tidies up, which deletes the other record.
    let (small, big, small_key, big_key) = if id_of(&key_one) < id_of(&key_two) {
        (&one, &two, key_one, key_two)
    } else {
        (&two, &one, key_two, key_one)
    };
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    small.core.migraine_note(small_key, says).unwrap();
    settle(&[small, big]).await;
    assert_eq!(attacks(big, &me).len(), 1);

    // The open quiet screen of the other phone still holds the old id.
    big.core.migraine_still(big_key.clone(), now()).unwrap();
    big.core
        .migraine_take(big_key.clone(), String::new(), now(), ZONE.to_owned())
        .unwrap();
    big.core.migraine_end(big_key, now() - MINUTE).unwrap();
    assert_eq!(attacks(big, &me).len(), 1);
}

#[tokio::test]
async fn an_edit_on_a_third_phone_after_a_deletion_is_joined_again() {
    let (family, one, two, me) = two_phones().await;
    let three = family.another_phone(&one).await;
    for phone in [&one, &two, &three] {
        phone.offline(false);
    }
    settle(&[&one, &two, &three]).await;

    one.offline(true);
    two.offline(true);
    three.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    let (small, big, small_key, big_key) = if id_of(&key_one) < id_of(&key_two) {
        (&one, &two, key_one, key_two)
    } else {
        (&two, &one, key_two, key_one)
    };
    // The third phone gets only the record that will be deleted.
    big.offline(false);
    three.offline(false);
    big.sync().await;
    three.sync().await;
    three.offline(true);
    small.offline(false);
    settle(&[small, big]).await;
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    small.core.migraine_note(small_key, says).unwrap();
    settle(&[small, big]).await;
    assert_eq!(attacks(small, &me).len(), 1);

    // Later, the third phone edits what it knows, and the record comes back.
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    three.core.migraine_note(big_key, says).unwrap();
    three.offline(false);
    settle(&[small, big, &three]).await;

    for phone in [small, big, &three] {
        let shown = now_of(phone);
        assert_eq!(shown.running.len(), 1);
        assert_eq!(shown.running[0].attack.pain, Pain::Severe);
    }
    // The next write puts it back into one record.
    let key = now_of(small).running[0].key.clone();
    small.core.migraine_still(key, now()).unwrap();
    assert_eq!(attacks(small, &me).len(), 1);
}

#[tokio::test]
async fn the_newer_strength_survives_an_edit_of_nausea() {
    let (_family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    // The record with the smaller id says the older, milder answer.
    let (small, big, small_key, big_key) = if id_of(&key_one) < id_of(&key_two) {
        (&one, &two, key_one, key_two)
    } else {
        (&two, &one, key_two, key_one)
    };
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    small.core.migraine_note(small_key.clone(), says).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    big.core.migraine_note(big_key, says).unwrap();
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    assert_eq!(now_of(small).running[0].attack.pain, Pain::Severe);

    let mut says = draft();
    says.nausea = Some(Said::Yes);
    small.core.migraine_note(small_key, says).unwrap();
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        let attack = &now_of(phone).running[0].attack;
        assert_eq!((attack.pain, attack.nausea), (Pain::Severe, Said::Yes));
    }
}

#[tokio::test]
async fn a_double_tap_on_a_dose_is_one_dose_and_two_phones_both_show() {
    let (_family, one, two, me) = two_phones().await;
    let ibuprofen = medicine(&one, &me, "Ibuprofen", true);
    let key = start(&one, &me, now() - 2 * HOUR);
    settle(&[&one, &two]).await;

    let at = now() - 10 * MINUTE;
    let first = one
        .core
        .migraine_take(key.clone(), ibuprofen.clone(), at, ZONE.to_owned())
        .unwrap();
    let again = one
        .core
        .migraine_take(key.clone(), ibuprofen.clone(), at + 30_000, ZONE.to_owned())
        .unwrap();
    assert_eq!(first, again);
    assert_eq!(records(&one, &me, "migraine_dose").len(), 1);
    // Another medicine, or the same one long after, is a dose of its own.
    let other = one
        .core
        .migraine_take(key.clone(), String::new(), at + 30_000, ZONE.to_owned())
        .unwrap();
    assert_ne!(first, other);
    let later = one
        .core
        .migraine_take(
            key.clone(),
            ibuprofen.clone(),
            at + 3 * MINUTE,
            ZONE.to_owned(),
        )
        .unwrap();
    assert_ne!(first, later);

    // Two phones that took it apart both show, they are never joined.
    settle(&[&one, &two]).await;
    one.offline(true);
    two.offline(true);
    let at = now() - 60_000;
    one.core
        .migraine_take(
            key.clone(),
            ibuprofen.clone(),
            at - 20 * MINUTE,
            ZONE.to_owned(),
        )
        .unwrap();
    two.core
        .migraine_take(key, ibuprofen, at - 20 * MINUTE + 1000, ZONE.to_owned())
        .unwrap();
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        assert_eq!(records(phone, &me, "migraine_dose").len(), 5);
        assert_eq!(now_of(phone).running[0].attack.doses.len(), 5);
    }
}

#[tokio::test]
async fn a_dose_that_does_not_belong_to_the_attack_is_refused() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 2 * HOUR);
    assert!(is_invalid(rosa.core.migraine_take(
        key.clone(),
        String::new(),
        now() - 5 * HOUR,
        ZONE.to_owned()
    )));
    assert!(is_invalid(rosa.core.migraine_take(
        key.clone(),
        "no-such-medicine".to_owned(),
        now(),
        ZONE.to_owned()
    )));
    assert!(is_invalid(rosa.core.migraine_take(
        key.clone(),
        String::new(),
        now() + HOUR,
        ZONE.to_owned()
    )));
    assert!(is_invalid(rosa.core.migraine_take(
        key,
        String::new(),
        now(),
        "Mars/Olympus".to_owned()
    )));
    assert!(records(&rosa, &me, "migraine_dose").is_empty());
}

#[tokio::test]
async fn records_that_are_malformed_are_left_out() {
    let (_family, rosa, me) = rosa().await;
    let good = now() - 2 * HOUR;
    let attack = |fields: Vec<(&str, Value)>| {
        let mut all = vec![("kind", json!("migraine_attack"))];
        all.extend(fields);
        put(&rosa, &me, all);
    };
    attack(vec![("start", json!("yesterday")), ("zone", json!(ZONE))]);
    attack(vec![
        ("start", json!(good)),
        ("zone", json!("Mars/Olympus")),
    ]);
    attack(vec![("start", json!(good)), ("zone", json!(7))]);
    attack(vec![
        ("start", json!(good)),
        ("end", json!(good - HOUR)),
        ("zone", json!(ZONE)),
    ]);
    attack(vec![("start", json!(-5)), ("zone", json!(ZONE))]);
    attack(vec![("zone", json!(ZONE))]);
    for fields in [
        vec![("at", json!("now")), ("zone", json!(ZONE))],
        vec![("at", json!(good)), ("zone", json!("nowhere"))],
    ] {
        let mut all = vec![("kind", json!("migraine_dose"))];
        all.extend(fields);
        put(&rosa, &me, all);
    }
    put(
        &rosa,
        &me,
        vec![("kind", json!("migraine_medicine")), ("name", json!(""))],
    );
    put(&rosa, &me, vec![("kind", json!("migraine_flavour"))]);
    assert!(now_of(&rosa).running.is_empty());

    // A good one beside them is the only attack there is.
    let key = start(&rosa, &me, good);
    let shown = now_of(&rosa);
    assert_eq!(shown.running.len(), 1);
    assert_eq!(shown.running[0].key, key);
    assert!(shown.running[0].attack.doses.is_empty());
    assert!(shown.running[0].medicines.is_empty());
    // A record of the same attack with an end that is none, and a fine one.
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    rosa.core.migraine_note(key, says).unwrap();
}

#[tokio::test]
async fn the_functions_are_refused_while_the_diary_is_off_for_a_reader_and_without_keys() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    // Off: nothing is written and nothing runs.
    assert!(is_invalid(rosa.core.migraine_start(
        me.clone(),
        now() - HOUR,
        ZONE.to_owned(),
        false
    )));
    let off = now_of(&rosa);
    assert!(!off.enabled);
    assert!(off.running.is_empty());

    turn_on(&rosa, &me);
    let key = start(&rosa, &me, now() - HOUR);

    // Somebody who is shared the diary reads it and writes nothing.
    rosa.share(&me, HealthArea::Migraine, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.refresh().await;
    assert_eq!(attacks(&ben, &me).len(), 1);
    assert_eq!(
        problem_of(
            ben.core
                .migraine_start(me.clone(), now(), ZONE.to_owned(), false)
        ),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(ben.core.migraine_still(key.clone(), now())),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(
            ben.core
                .migraine_take(key.clone(), String::new(), now(), ZONE.to_owned())
        ),
        HealthProblem::NotAllowed
    );
    let seen = now_of(&ben);
    assert!(!seen.enabled);
    assert!(seen.running.is_empty());
    assert_eq!(attacks(&rosa, &me).len(), 1);

    // A key of another kind of vault, a key that is none and one that names
    // an attack that is not there.
    let illness = rosa.core.vault_of(&me, HealthArea::Illness).unwrap();
    assert_eq!(
        problem_of(
            rosa.core
                .migraine_still(format!("mig|{}|abc", illness.id), now())
        ),
        HealthProblem::NotAllowed
    );
    assert!(is_invalid(
        rosa.core.migraine_still("nonsense".to_owned(), now())
    ));
    let vault = key.split('|').nth(1).unwrap();
    assert!(is_invalid(
        rosa.core.migraine_still(format!("mig|{vault}|nope"), now())
    ));

    // Without the keys on the phone.
    rosa.core.health_lock();
    rosa.phone.secrets.values.lock().unwrap().clear();
    assert_eq!(
        problem_of(rosa.core.migraine_now(now())),
        HealthProblem::NoKeys
    );
    assert_eq!(
        problem_of(rosa.core.migraine_still(key.clone(), now())),
        HealthProblem::NoKeys
    );
    assert_eq!(
        problem_of(rosa.core.migraine_start(me, now(), ZONE.to_owned(), false)),
        HealthProblem::NoKeys
    );
}

#[tokio::test]
async fn no_medicine_has_a_name_while_the_phone_asks_for_the_screen_lock() {
    let (_family, rosa, me) = rosa().await;
    let ibuprofen = medicine(&rosa, &me, "Ibuprofen", true);
    let key = start(&rosa, &me, now() - HOUR);
    rosa.core
        .migraine_take(
            key.clone(),
            ibuprofen.clone(),
            now() - 30 * MINUTE,
            ZONE.to_owned(),
        )
        .unwrap();
    let shown = |rosa: &Member| now_of(rosa);
    assert!(!shown(&rosa).names_hidden);
    assert!(shown(&rosa).own_enabled);

    rosa.core
        .set_health_prefs(HealthPrefs {
            discreet: true,
            ask_to_unlock: true,
        })
        .unwrap();
    // The session is open, so the person has unlocked: names are shown.
    let seen = shown(&rosa);
    assert!(!seen.names_hidden);
    assert_eq!(seen.running[0].medicines[0].name, "Ibuprofen");

    rosa.core.health_lock();
    let seen = shown(&rosa);
    assert!(seen.names_hidden);
    assert!(seen.discreet);
    assert_eq!(seen.running.len(), 1);
    assert!(seen.running[0].medicines.is_empty());
    let doses = &seen.running[0].attack.doses;
    assert_eq!(doses.len(), 1);
    assert_eq!((doses[0].name.as_str(), doses[0].dose.as_str()), ("", ""));
    // "A medicine was taken" is noted without a name, to be named later.
    rosa.core
        .migraine_take(key, String::new(), now() - MINUTE, ZONE.to_owned())
        .unwrap();
    assert_eq!(shown(&rosa).running[0].attack.doses.len(), 2);

    // With the setting off, a locked phone shows them.
    rosa.core
        .set_health_prefs(HealthPrefs {
            discreet: true,
            ask_to_unlock: false,
        })
        .unwrap();
    let seen = shown(&rosa);
    assert!(!seen.names_hidden);
    assert_eq!(seen.running[0].medicines[0].name, "Ibuprofen");
}

#[tokio::test]
async fn names_are_hidden_two_minutes_after_the_app_left_even_though_the_session_is_still_open() {
    let (_family, rosa, me) = rosa().await;
    medicine(&rosa, &me, "Ibuprofen", true);
    start(&rosa, &me, now() - HOUR);
    rosa.core
        .set_health_prefs(HealthPrefs {
            discreet: false,
            ask_to_unlock: true,
        })
        .unwrap();
    let left = now();
    rosa.core.health_left(left);
    let at = |ms: i64| rosa.core.migraine_now(left + ms).unwrap();
    assert!(!at(119_000).names_hidden);
    assert!(at(120_000).names_hidden);
    // A clock that went back is not trusted.
    assert!(at(-1).names_hidden);
    // Back on screen: the open session counts again.
    rosa.core.health_back();
    assert!(!at(10 * 60_000).names_hidden);
}

#[tokio::test]
async fn the_medicine_that_was_used_last_comes_first_and_at_most_five_are_offered() {
    let (_family, rosa, me) = rosa().await;
    let names = ["A", "B", "C", "D", "E", "F", "G"];
    let ids: Vec<String> = names
        .iter()
        .map(|n| medicine(&rosa, &me, n, true))
        .collect();
    let key = start(&rosa, &me, now() - 3 * HOUR);
    rosa.core
        .migraine_take(
            key.clone(),
            ids[6].clone(),
            now() - 2 * HOUR,
            ZONE.to_owned(),
        )
        .unwrap();
    rosa.core
        .migraine_take(key, ids[4].clone(), now() - HOUR, ZONE.to_owned())
        .unwrap();
    let offered: Vec<String> = now_of(&rosa).running[0]
        .medicines
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(offered, ["E", "G", "A", "B", "C"]);
}

#[tokio::test]
async fn an_attack_without_a_sign_for_a_day_is_unsure_and_asks_and_one_after_three_days_is_long() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 30 * HOUR);
    let shown = now_of(&rosa);
    assert_eq!(shown.running[0].attack.state, AttackState::Unsure);
    assert!(shown.running[0].end_needs_time);
    rosa.core.migraine_still(key.clone(), now()).unwrap();
    assert_eq!(now_of(&rosa).running[0].attack.state, AttackState::Running);
    rosa.core.migraine_end(key, now() - HOUR).unwrap();

    std::thread::sleep(Duration::from_millis(5));
    start(&rosa, &me, now());
    // Seen from a day later, nobody said more: asked, and then not running.
    let later = rosa.core.migraine_now(now() + 30 * HOUR).unwrap();
    assert_eq!(later.running[0].attack.state, AttackState::Unsure);
    let much_later = rosa.core.migraine_now(now() + 80 * HOUR).unwrap();
    assert!(much_later.running.is_empty());
}

#[tokio::test]
async fn a_record_holds_only_what_was_said_and_a_write_changes_only_what_differs() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 2 * HOUR);
    let fields =
        |rosa: &Member| -> Vec<String> { attacks(rosa, &me)[0].fields.keys().cloned().collect() };
    assert_eq!(fields(&rosa), ["kind", "saved", "start", "zone"]);
    rosa.core.migraine_still(key.clone(), now()).unwrap();
    assert_eq!(fields(&rosa), ["kind", "saved", "sign", "start", "zone"]);
    let mut says = draft();
    says.headache_only = Some(true);
    rosa.core.migraine_note(key.clone(), says).unwrap();
    assert!(fields(&rosa).contains(&"type".to_owned()));
    rosa.core.migraine_end(key.clone(), now() - MINUTE).unwrap();
    assert!(fields(&rosa).contains(&"end".to_owned()));
    // Taken back, the end is the zero that says it is not said.
    rosa.core.migraine_resume(key).unwrap();
    assert_eq!(attacks(&rosa, &me)[0].fields.get("end"), Some(&json!(0)));
}

// --- turning on, the page, the paper -------------------------------------------------------

const TODAY: &str = "2026-12-24";

/// A moment on a day, as `YYYY-MM-DD` and `HH:MM` in Berlin.
fn at(day: &str, time: &str) -> i64 {
    local_ms(
        day.parse::<Day>().unwrap(),
        time.parse::<Time>().unwrap(),
        ZONE,
    )
    .unwrap()
}

fn plus(day: &str, n: i64) -> String {
    day.parse::<Day>()
        .unwrap()
        .plus_days(n)
        .unwrap()
        .to_string()
}

async fn on(member: &Member, person: &str) {
    member
        .core
        .migraine_turn_on(person.to_owned(), TODAY.to_owned())
        .await
        .unwrap();
}

/// Rosa, with the diary turned on by the function that does it.
async fn rosa_on() -> (Family, Member, String) {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    on(&rosa, &me).await;
    (family, rosa, me)
}

fn overview(member: &Member, person: &str, now_ms: i64) -> lafamilia_core::MigraineOverview {
    member
        .core
        .migraine_overview(person.to_owned(), now_ms, ZONE.to_owned())
        .unwrap()
}

fn dose_draft(medicine: &str, when: i64) -> MigraineDoseDraft {
    MigraineDoseDraft {
        id: String::new(),
        medicine: medicine.to_owned(),
        name: "Ibuprofen".to_owned(),
        dose: "400 mg".to_owned(),
        counts: true,
        at: when,
        zone: ZONE.to_owned(),
        effect: Effect::NotSaid,
    }
}

fn save_dose(member: &Member, person: &str, when: i64) -> String {
    member
        .core
        .save_migraine_dose(person.to_owned(), dose_draft("", when))
        .unwrap()
}

/// What the migraine vault of `person` holds as one text, to look for what
/// must not be in it.
fn everything(member: &Member, person: &str) -> String {
    let vault = member.core.vault_of(person, HealthArea::Migraine).unwrap();
    let all = member.core.vault_records(&vault).unwrap().records;
    all.iter()
        .map(|entry| {
            let keys: Vec<&String> = entry.fields.keys().collect();
            format!("{keys:?} {}", serde_json::to_string(&entry.fields).unwrap())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rosa and Ben, and Tom whom both look after, set up when there were four
/// areas: his migraine vault is not there, and Ben's phone never knew it.
async fn tom_with_four_vaults() -> (Family, Member, Member, String) {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    rosa.refresh().await;
    ben.refresh().await;
    rosa.core
        .health_set_up_child(tom.clone(), vec![ben.id()])
        .await
        .unwrap();
    rosa.core
        .health_delete_vault(tom.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.refresh().await;
    (family, rosa, ben, tom)
}

#[tokio::test]
async fn turning_on_makes_the_vault_a_person_without_one_lacks_and_is_kept_by_the_earliest_day() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    // A person who used health before the area existed has four vaults.
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    assert!(rosa.core.vault_of(&me, HealthArea::Migraine).is_err());
    assert!(!rosa.core.migraine_now(now()).unwrap().enabled);
    assert_eq!(
        problem_of(
            rosa.core
                .migraine_start(me.clone(), now(), ZONE.to_owned(), false)
        ),
        HealthProblem::NotAllowed
    );

    on(&rosa, &me).await;
    let shown = overview(&rosa, &me, at(TODAY, "12:00"));
    assert!(shown.enabled && shown.can_write);
    assert_eq!(shown.since, TODAY);
    // Again is nothing, and an earlier day from another phone wins.
    on(&rosa, &me).await;
    assert_eq!(records(&rosa, &me, "migraine_settings").len(), 1);
    let two = family.another_phone(&rosa).await;
    rosa.sync().await;
    two.sync().await;
    two.core
        .migraine_turn_on(me.clone(), "2026-12-20".to_owned())
        .await
        .unwrap();
    rosa.core
        .migraine_turn_on(me.clone(), "2026-12-22".to_owned())
        .await
        .unwrap();
    settle(&[&rosa, &two]).await;
    for phone in [&rosa, &two] {
        assert_eq!(overview(phone, &me, at(TODAY, "12:00")).since, "2026-12-20");
    }

    // Turned off, the page is empty and nothing is written; what was kept
    // comes back with the diary.
    save_dose(&rosa, &me, at("2026-12-23", "08:00"));
    rosa.core.migraine_turn_off(me.clone()).unwrap();
    let off = overview(&rosa, &me, at(TODAY, "12:00"));
    assert!(!off.enabled && off.months.is_empty() && off.attacks.is_empty());
    assert!(is_invalid(rosa.core.migraine_start(
        me.clone(),
        now(),
        ZONE.to_owned(),
        false
    )));
    assert!(is_invalid(rosa.core.save_migraine_medicine(
        me.clone(),
        MigraineMedicineDraft {
            id: String::new(),
            name: "x".to_owned(),
            dose: String::new(),
            counts: true
        }
    )));
    assert!(!rosa.core.migraine_now(now()).unwrap().enabled);
    rosa.core.migraine_turn_off(me.clone()).unwrap();
    on(&rosa, &me).await;
    assert_eq!(
        overview(&rosa, &me, at(TODAY, "12:00"))
            .months
            .last()
            .unwrap()
            .painkiller_days,
        1
    );
}

#[tokio::test]
async fn a_child_who_has_four_vaults_gets_the_fifth_with_the_same_keepers() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    let readers = |member: &Member, area| -> Vec<String> {
        let mut names: Vec<String> = member
            .core
            .health_vaults()
            .unwrap()
            .into_iter()
            .filter(|v| v.person_id == tom && v.area == Some(area))
            .flat_map(|v| v.readers.into_iter().map(|r| r.name))
            .collect();
        names.sort();
        names
    };
    let illness = readers(&rosa, HealthArea::Illness);
    assert!(illness.contains(&"Ben".to_owned()));
    assert!(rosa.core.vault_of(&tom, HealthArea::Migraine).is_err());

    on(&rosa, &tom).await;
    assert_eq!(readers(&rosa, HealthArea::Migraine), illness);
    rosa.sync().await;
    ben.refresh().await;
    ben.sync().await;
    ben.sync().await;
    // The other guardian reads and writes it.
    assert!(overview(&ben, &tom, now()).enabled);
    let key = ben
        .core
        .migraine_start(tom.clone(), now() - HOUR, ZONE.to_owned(), false)
        .unwrap();
    ben.core.migraine_still(key, now()).unwrap();
    // Rosa's own diary is off: the child's is not a reason to begin one for her.
    ben.sync().await;
    rosa.sync().await;
    let seen = now_of(&rosa);
    assert!(seen.enabled && !seen.own_enabled && seen.running.len() == 1);
}

#[tokio::test]
async fn a_child_whose_other_keeper_has_a_changed_key_gets_the_vault_without_that_keeper() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    // The server says Ben has another key than the one Rosa pinned.
    let (real, evil) = (ben.id(), Identity::generate().unwrap().public().to_text());
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: lafamilia_api::Keys = serde_json::from_slice(&response.body).unwrap();
            for member in &mut keys.members {
                if member.person_id == real {
                    member.public_key.clone_from(&evil);
                }
            }
            response.body = serde_json::to_vec(&keys).unwrap();
        }
        response
    });
    rosa.core.refresh_households().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    on(&rosa, &tom).await;
    let readers: Vec<String> = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == tom && v.area == Some(HealthArea::Migraine))
        .flat_map(|v| v.readers.into_iter().map(|r| r.name))
        .collect();
    assert!(!readers.contains(&"Ben".to_owned()), "{readers:?}");
    assert!(overview(&rosa, &tom, now()).enabled);
    // He is added later, as any guardian is, once the key is accepted.
    rosa.phone.http.honest();
}

#[tokio::test]
async fn both_guardians_turn_it_on_at_once_and_one_vault_is_made() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    let (a, b) = tokio::join!(
        rosa.core.migraine_turn_on(tom.clone(), TODAY.to_owned()),
        ben.core.migraine_turn_on(tom.clone(), TODAY.to_owned())
    );
    a.unwrap();
    b.unwrap();
    for phone in [&rosa, &ben] {
        phone.sync().await;
    }
    for phone in [&rosa, &ben] {
        phone.refresh().await;
        let made = phone
            .core
            .health_vaults()
            .unwrap()
            .into_iter()
            .filter(|v| v.person_id == tom && v.area == Some(HealthArea::Migraine))
            .count();
        assert_eq!(made, 1);
        assert!(overview(phone, &tom, now()).enabled);
    }
}

#[tokio::test]
async fn a_guardian_who_keeps_nothing_is_told_why_and_a_stranger_is_refused() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    rosa.refresh().await;
    ben.refresh().await;
    // Only Rosa keeps Tom's vaults.
    rosa.core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap();
    rosa.core
        .health_delete_vault(tom.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    ben.refresh().await;
    // Ben may look after Tom, but holds none of his vaults: from his phone
    // that is a child nobody set up. Setting up is then refused by the server
    // as done already, which says why; nothing is made beside what is there.
    assert_eq!(
        problem_of(
            ben.core
                .migraine_turn_on(tom.clone(), TODAY.to_owned())
                .await
        ),
        HealthProblem::NotSetUp
    );
    // Somebody who is no guardian of Tom is refused up front.
    let guest = family
        .join(&rosa, "Gus", lafamilia_core::MemberRole::Child)
        .await;
    assert_eq!(
        problem_of(
            guest
                .core
                .migraine_turn_on(tom.clone(), TODAY.to_owned())
                .await
        ),
        HealthProblem::NotAllowed
    );
    // And a phone that is locked says so.
    rosa.core.health_lock();
    assert_eq!(
        problem_of(rosa.core.migraine_turn_on(tom, TODAY.to_owned()).await),
        HealthProblem::Locked
    );
}

#[tokio::test]
async fn an_attack_is_entered_afterwards_changed_and_taken_back_and_may_not_run_into_another() {
    let (_family, rosa, me) = rosa_on().await;
    let began = now() - 30 * HOUR;
    let mut first = draft();
    first.start = Some(began);
    first.zone = Some(ZONE.to_owned());
    first.end = Some(began + 4 * HOUR);
    first.pain = Some(Pain::Moderate);
    first.triggers = Some(vec!["stress".to_owned(), "sleep".to_owned()]);
    let id = rosa.core.save_migraine_attack(me.clone(), first).unwrap();

    // One that began inside it, one that begins before it ended, and one
    // that follows an open one closely, run into another.
    let mut inside = draft();
    inside.start = Some(began + HOUR);
    inside.zone = Some(ZONE.to_owned());
    assert!(is_invalid(
        rosa.core.save_migraine_attack(me.clone(), inside)
    ));
    let mut second = draft();
    second.start = Some(began + 6 * HOUR);
    second.zone = Some(ZONE.to_owned());
    second.end_unknown = Some(true);
    let second_id = rosa.core.save_migraine_attack(me.clone(), second).unwrap();
    // Its end cannot be put before its start, nor ahead of the clock.
    for end in [began + 5 * HOUR, now() + HOUR] {
        let mut bad = draft();
        bad.id = second_id.clone();
        bad.end = Some(end);
        assert!(is_invalid(rosa.core.save_migraine_attack(me.clone(), bad)));
    }
    // No start, no zone, a trigger that is none.
    for bad in [
        AttackDraft {
            start: Some(began),
            ..draft()
        },
        AttackDraft {
            id: id.clone(),
            triggers: Some(vec!["period".to_owned()]),
            ..draft()
        },
        AttackDraft {
            id: id.clone(),
            zone: Some("Mars/Olympus".to_owned()),
            ..draft()
        },
        AttackDraft {
            id: "nope".to_owned(),
            note: Some("x".to_owned()),
            ..draft()
        },
    ] {
        assert!(
            is_invalid(rosa.core.save_migraine_attack(me.clone(), bad.clone())),
            "{bad:?}"
        );
    }

    let shown = overview(&rosa, &me, now());
    assert_eq!(shown.attacks.len(), 2);
    let newest = &shown.attacks[0];
    assert_eq!(
        (newest.state, newest.end_unknown),
        (AttackState::Unended, true)
    );
    let oldest = &shown.attacks[1];
    assert_eq!(oldest.state, AttackState::Over);
    assert_eq!(oldest.minutes, Some(240));
    assert_eq!(oldest.triggers, ["sleep", "stress"]);
    // "When was it over?" is asked only of attacks that said nothing.
    assert!(shown.unended.is_empty());

    // The page edits an old one without moving its last sign.
    let mut edit = draft();
    edit.id = id.clone();
    edit.note = Some("the flight".to_owned());
    edit.headache_only = Some(true);
    rosa.core.save_migraine_attack(me.clone(), edit).unwrap();
    let again = &overview(&rosa, &me, now()).attacks[1];
    assert_eq!(
        (again.note.as_str(), again.headache_only),
        ("the flight", true)
    );
    assert_eq!(attacks(&rosa, &me).len(), 2);
    assert!(
        attacks(&rosa, &me)
            .iter()
            .all(|entry| !entry.fields.contains_key("sign"))
    );

    rosa.core
        .delete_migraine_attack(me.clone(), id.clone())
        .unwrap();
    assert!(is_invalid(rosa.core.delete_migraine_attack(me.clone(), id)));
    assert_eq!(overview(&rosa, &me, now()).attacks.len(), 1);
}

#[tokio::test]
async fn an_attack_nobody_ended_is_asked_about_and_an_end_closes_it() {
    let (_family, rosa, me) = rosa_on().await;
    let began = now() - 100 * HOUR;
    let key = start(&rosa, &me, began);
    let shown = overview(&rosa, &me, now());
    assert!(shown.running.is_empty());
    assert_eq!(shown.unended.len(), 1);
    assert_eq!(shown.unended[0].state, AttackState::Unended);
    rosa.core.migraine_end(key, began + 5 * HOUR).unwrap();
    assert!(overview(&rosa, &me, now()).unended.is_empty());
}

#[tokio::test]
async fn medicines_and_doses_are_kept_changed_and_counted_by_what_the_medicine_says() {
    let (_family, rosa, me) = rosa_on().await;
    let id = rosa
        .core
        .save_migraine_medicine(
            me.clone(),
            MigraineMedicineDraft {
                id: String::new(),
                name: " Ibuprofen ".to_owned(),
                dose: "400 mg".to_owned(),
                counts: true,
            },
        )
        .unwrap();
    for bad in ["", "   ", &"x".repeat(81)] {
        assert!(is_invalid(rosa.core.save_migraine_medicine(
            me.clone(),
            MigraineMedicineDraft {
                id: String::new(),
                name: bad.to_owned(),
                dose: String::new(),
                counts: true
            }
        )));
    }
    let listed = rosa.core.migraine_medicines(me.clone()).unwrap();
    assert_eq!(listed[0].name, "Ibuprofen");

    let june = at("2026-06-10", "09:00");
    let dose = rosa
        .core
        .save_migraine_dose(me.clone(), dose_draft(&id, june))
        .unwrap();
    // A dose without an attack, with a medicine of the diary or without one.
    save_dose(&rosa, &me, at("2026-06-11", "09:00"));
    let report = |rosa: &Member| {
        rosa.core
            .migraine_report(
                me.clone(),
                "2026-06-01".to_owned(),
                "2026-06-30".to_owned(),
                at("2026-07-01", "12:00"),
                ZONE.to_owned(),
                false,
                false,
            )
            .unwrap()
    };
    assert_eq!(report(&rosa).painkiller_days, 2);
    // A later change of the medicine applies to the old doses too.
    rosa.core
        .save_migraine_medicine(
            me.clone(),
            MigraineMedicineDraft {
                id: id.clone(),
                name: "Ibuprofen".to_owned(),
                dose: "400 mg".to_owned(),
                counts: false,
            },
        )
        .unwrap();
    assert_eq!(report(&rosa).painkiller_days, 1);
    let figures = report(&rosa).medicines;
    assert_eq!(figures.iter().map(|m| m.days).sum::<u32>(), 2);

    // The page changes a dose (and its effect), and takes one back; the one
    // who noted it stays.
    let mut edit = dose_draft(&id, june);
    edit.id = dose.clone();
    edit.effect = Effect::Free;
    rosa.core.save_migraine_dose(me.clone(), edit).unwrap();
    assert_eq!(
        records(&rosa, &me, "migraine_dose")
            .iter()
            .find(|d| d.id == dose)
            .unwrap()
            .fields
            .get("by"),
        Some(&json!(me))
    );
    for bad in [
        MigraineDoseDraft {
            medicine: "nope".to_owned(),
            ..dose_draft("", june)
        },
        MigraineDoseDraft {
            zone: "Mars/Olympus".to_owned(),
            ..dose_draft("", june)
        },
        dose_draft("", now() + HOUR),
        MigraineDoseDraft {
            id: "nope".to_owned(),
            ..dose_draft("", june)
        },
    ] {
        assert!(is_invalid(rosa.core.save_migraine_dose(me.clone(), bad)));
    }
    rosa.core
        .delete_migraine_dose(me.clone(), dose.clone())
        .unwrap();
    assert!(is_invalid(rosa.core.delete_migraine_dose(me.clone(), dose)));
    rosa.core
        .delete_migraine_medicine(me.clone(), id.clone())
        .unwrap();
    assert!(is_invalid(
        rosa.core.delete_migraine_medicine(me.clone(), id)
    ));
    assert!(rosa.core.migraine_medicines(me.clone()).unwrap().is_empty());
}

#[tokio::test]
async fn nine_ten_and_eleven_painkiller_days_in_a_month_and_the_last_thirty_days() {
    for (days, note) in [(9, false), (10, true), (11, true)] {
        let (_family, rosa, me) = rosa_on().await;
        // Two doses on some of the days: days are counted, not tablets.
        for n in 0..days {
            let day = plus("2026-03-03", n);
            save_dose(&rosa, &me, at(&day, "08:00"));
            if n % 3 == 0 {
                save_dose(&rosa, &me, at(&day, "20:00"));
            }
        }
        let now = at("2026-03-31", "18:00");
        let shown = overview(&rosa, &me, now);
        assert_eq!(shown.painkiller_days_lately, days as u32);
        assert_eq!(shown.painkiller_note, note, "{days}");
        let march = shown.months.last().unwrap();
        assert_eq!((march.year, march.month), (2026, 3));
        assert_eq!(march.painkiller_days, days as u32);
        assert_eq!(march.painkiller_note, note);
    }
}

#[tokio::test]
async fn the_first_partial_month_is_marked_and_older_months_show_only_what_they_hold() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    rosa.core
        .migraine_turn_on(me.clone(), "2026-03-12".to_owned())
        .await
        .unwrap();
    let mut says = draft();
    says.start = Some(at("2026-03-15", "08:00"));
    says.end = Some(at("2026-03-15", "12:00"));
    says.zone = Some(ZONE.to_owned());
    rosa.core.save_migraine_attack(me.clone(), says).unwrap();
    // A dose from before the diary was turned on has its month shown.
    save_dose(&rosa, &me, at("2026-01-20", "08:00"));
    let shown = overview(&rosa, &me, at("2026-04-02", "12:00"));
    let rows: Vec<(i32, u8, Option<u8>, u32)> = shown
        .months
        .iter()
        .map(|m| (m.year, m.month, m.since_day, m.attacks))
        .collect();
    assert_eq!(
        rows,
        [
            (2026, 1, None, 0),
            (2026, 3, Some(12), 1),
            (2026, 4, None, 0)
        ]
    );
    assert_eq!(shown.months[0].painkiller_days, 1);
}

#[tokio::test]
async fn somebody_shared_only_the_migraine_diary_sees_what_the_person_sees_and_nothing_else() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    on(&rosa, &me).await;
    // Rosa's other diaries hold things that must not turn up here.
    rosa.core
        .save_medication(
            me.clone(),
            MedicationDraft {
                id: String::new(),
                name: "Paracetamol".to_owned(),
                dose: "500 mg".to_owned(),
                times: Vec::new(),
                repeat: RepeatRule::Days { every: 1 },
                from: TODAY.to_owned(),
                to: String::new(),
                paused: false,
                remind: Vec::new(),
                note: String::new(),
            },
        )
        .unwrap();
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    let began = now() - 40 * HOUR;
    for n in 0..5 {
        rosa.core
            .save_cycle_day(
                me.clone(),
                CycleDayDraft {
                    day: local_day(began - 20 * 24 * HOUR, ZONE)
                        .unwrap()
                        .plus_days(n)
                        .unwrap()
                        .to_string(),
                    flow: Some(3),
                    symptoms: None,
                    mood: None,
                    centi: None,
                    lh: None,
                    pregnancy: None,
                    note: None,
                },
            )
            .unwrap();
    }
    let mut says = draft();
    says.start = Some(began);
    says.end = Some(began + 3 * HOUR);
    says.zone = Some(ZONE.to_owned());
    says.note = Some("visible to readers".to_owned());
    rosa.core.save_migraine_attack(me.clone(), says).unwrap();
    save_dose(&rosa, &me, began + HOUR);

    // The person herself: ideas from the illness diary, and cycle days.
    let ideas = rosa.core.migraine_medicine_ideas(me.clone()).unwrap();
    assert_eq!(ideas.len(), 1);
    assert_eq!(ideas[0].name, "Paracetamol");
    let (from, to) = (
        local_day(began, ZONE).unwrap().to_string(),
        local_day(began, ZONE).unwrap().to_string(),
    );
    let numbers = rosa
        .core
        .migraine_cycle_days(me.clone(), from.clone(), to.clone())
        .unwrap()
        .unwrap();
    assert_eq!(numbers[0].number, 21);

    rosa.share(&me, HealthArea::Migraine, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.refresh().await;
    let (a, b) = (overview(&rosa, &me, now()), overview(&ben, &me, now()));
    assert!(!b.can_write);
    assert_eq!(
        MigraineOverviewForCompare::from(&a),
        MigraineOverviewForCompare::from(&b)
    );
    let range = |member: &Member, cycle| {
        member.core.migraine_report(
            me.clone(),
            plus(&from, -30),
            plus(&to, 30),
            now(),
            ZONE.to_owned(),
            true,
            cycle,
        )
    };
    // The same paper, but the cycle day is Rosa's alone.
    let (paper, shared) = (range(&rosa, false).unwrap(), range(&ben, true).unwrap());
    assert_eq!(paper, shared);
    assert_eq!(paper.lines.len(), 1);
    assert_eq!(paper.lines[0].note, "visible to readers");
    assert_eq!(paper.lines[0].cycle_day, None);
    assert_eq!(range(&rosa, true).unwrap().lines[0].cycle_day, Some(21));
    assert_eq!(
        ben.core
            .migraine_cycle_days(me.clone(), from.clone(), to.clone())
            .unwrap(),
        None
    );
    // No ideas for him, and no figure of his includes her illness diary.
    assert_eq!(
        problem_of(ben.core.migraine_medicine_ideas(me.clone())),
        HealthProblem::NotAllowed
    );
    assert_eq!(a.medicines.len(), 0);
    // Notes are left out unless asked for.
    let plain = rosa
        .core
        .migraine_report(me.clone(), from, to, now(), ZONE.to_owned(), false, false)
        .unwrap();
    assert_eq!(plain.lines[0].note, "");
}

/// What two overviews must say the same of, whoever reads.
#[derive(Debug, PartialEq)]
struct MigraineOverviewForCompare(String);

impl From<&lafamilia_core::MigraineOverview> for MigraineOverviewForCompare {
    fn from(shown: &lafamilia_core::MigraineOverview) -> Self {
        let mut same = shown.clone();
        same.can_write = true;
        Self(format!("{same:?}"))
    }
}

#[tokio::test]
async fn somebody_shared_only_the_forecast_gets_no_cycle_day() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    on(&rosa, &me).await;
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    rosa.share(&me, HealthArea::CycleForecast, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.refresh().await;
    assert_eq!(
        ben.core
            .migraine_cycle_days(me, TODAY.to_owned(), TODAY.to_owned())
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn the_cycle_day_is_computed_when_read_and_no_function_writes_one_into_the_diary() {
    let (_family, rosa, me) = rosa_on().await;
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: true })
        .unwrap();
    for n in 0..5 {
        rosa.core
            .save_cycle_day(
                me.clone(),
                CycleDayDraft {
                    day: plus("2026-11-26", n),
                    flow: Some(3),
                    symptoms: None,
                    mood: None,
                    centi: None,
                    lh: None,
                    pregnancy: None,
                    note: None,
                },
            )
            .unwrap();
    }
    // Every function, with the cycle diary there and asked for.
    let began = at("2026-12-22", "08:00");
    let key = rosa
        .core
        .migraine_start(me.clone(), began, ZONE.to_owned(), false)
        .unwrap();
    rosa.core.migraine_still(key.clone(), now()).unwrap();
    let medicine = rosa
        .core
        .save_migraine_medicine(
            me.clone(),
            MigraineMedicineDraft {
                id: String::new(),
                name: "Ibuprofen".to_owned(),
                dose: "400 mg".to_owned(),
                counts: true,
            },
        )
        .unwrap();
    rosa.core
        .migraine_take(key.clone(), medicine, began + HOUR, ZONE.to_owned())
        .unwrap();
    rosa.core.migraine_end(key, began + 6 * HOUR).unwrap();
    let days = rosa
        .core
        .migraine_cycle_days(me.clone(), "2026-12-20".to_owned(), "2026-12-24".to_owned())
        .unwrap()
        .unwrap();
    assert_eq!(
        days.iter()
            .map(|d| (d.day.as_str(), d.number))
            .collect::<Vec<_>>(),
        [
            ("2026-12-20", 25),
            ("2026-12-21", 26),
            ("2026-12-22", 27),
            ("2026-12-23", 28),
            ("2026-12-24", 29)
        ]
    );
    let paper = rosa
        .core
        .migraine_report(
            me.clone(),
            "2026-12-01".to_owned(),
            "2026-12-31".to_owned(),
            now(),
            ZONE.to_owned(),
            true,
            true,
        )
        .unwrap();
    assert_eq!(paper.lines[0].cycle_day, Some(27));
    overview(&rosa, &me, now());
    rosa.core
        .migraine_days(me.clone(), "2026-12-01".to_owned(), "2026-12-31".to_owned())
        .unwrap();
    rosa.core.migraine_medicine_ideas(me.clone()).unwrap();
    // The vault holds no cycle day, no period date and no word of either.
    let held = everything(&rosa, &me);
    for forbidden in ["2026-11-26", "2026-11-30", "cycle", "period", "flow"] {
        assert!(!held.contains(forbidden), "{forbidden}: {held}");
    }

    // A cycle diary that is turned off gives none.
    rosa.core
        .save_cycle_settings(me.clone(), CycleSettings { enabled: false })
        .unwrap();
    assert_eq!(
        rosa.core
            .migraine_cycle_days(me, "2026-12-20".to_owned(), "2026-12-24".to_owned())
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn the_calendar_marks_headache_migraine_and_painkiller_days() {
    let (_family, rosa, me) = rosa_on().await;
    let mut night = draft();
    night.start = Some(at("2026-05-04", "22:00"));
    night.end = Some(at("2026-05-05", "03:00"));
    night.zone = Some(ZONE.to_owned());
    rosa.core.save_migraine_attack(me.clone(), night).unwrap();
    let mut other = draft();
    other.start = Some(at("2026-05-07", "10:00"));
    other.end = Some(at("2026-05-07", "12:00"));
    other.zone = Some(ZONE.to_owned());
    other.headache_only = Some(true);
    rosa.core.save_migraine_attack(me.clone(), other).unwrap();
    save_dose(&rosa, &me, at("2026-05-05", "01:00"));
    save_dose(&rosa, &me, at("2026-05-06", "09:00"));
    let days = rosa
        .core
        .migraine_days(me.clone(), "2026-05-01".to_owned(), "2026-05-31".to_owned())
        .unwrap();
    let rows: Vec<(&str, bool, bool, bool)> = days
        .iter()
        .map(|d| (d.day.as_str(), d.headache, d.migraine, d.painkiller))
        .collect();
    assert_eq!(
        rows,
        [
            ("2026-05-04", true, true, false),
            ("2026-05-05", true, true, true),
            ("2026-05-06", false, false, true),
            ("2026-05-07", true, false, false),
        ]
    );
    assert!(is_invalid(rosa.core.migraine_days(
        me,
        "2026-01-01".to_owned(),
        "2027-12-31".to_owned()
    )));
}

#[tokio::test]
async fn the_overview_counts_triggers_effects_and_the_usual_length_and_only_from_this_diary() {
    let (_family, rosa, me) = rosa_on().await;
    let medicine = rosa
        .core
        .save_migraine_medicine(
            me.clone(),
            MigraineMedicineDraft {
                id: String::new(),
                name: "Ibuprofen".to_owned(),
                dose: "400 mg".to_owned(),
                counts: true,
            },
        )
        .unwrap();
    for (n, hours) in [2, 4, 6, 10].into_iter().enumerate() {
        let day = plus("2026-05-04", i64::try_from(n).unwrap() * 3);
        let mut attack = draft();
        attack.start = Some(at(&day, "09:00"));
        attack.end = Some(at(&day, "09:00") + hours * HOUR);
        attack.zone = Some(ZONE.to_owned());
        if n < 3 {
            attack.triggers = Some(vec!["sleep".to_owned()]);
        }
        rosa.core.save_migraine_attack(me.clone(), attack).unwrap();
        let mut dose = dose_draft(&medicine, at(&day, "09:30"));
        dose.effect = if n == 0 {
            Effect::Free
        } else {
            Effect::NotSaid
        };
        rosa.core.save_migraine_dose(me.clone(), dose).unwrap();
    }
    let shown = overview(&rosa, &me, at("2026-05-20", "12:00"));
    // The mean of the two in the middle, in minutes.
    assert_eq!(shown.median_minutes, Some(300));
    assert_eq!(shown.trigger_attacks, 4);
    assert_eq!(shown.triggers.len(), 1);
    assert_eq!(
        (shown.triggers[0].id.as_str(), shown.triggers[0].attacks),
        ("sleep", 3)
    );
    assert_eq!(
        (
            shown.effects.alone,
            shown.effects.answered,
            shown.effects.free
        ),
        (4, 1, 1)
    );
    assert_eq!(shown.medicines.len(), 1);
    let may = shown.months.last().unwrap();
    assert_eq!(
        (may.attacks, may.headache_days, may.migraine_days),
        (4, 4, 4)
    );
}

#[tokio::test]
async fn an_attack_that_was_entered_with_a_tidied_away_id_is_still_found() {
    let (_family, one, two, me) = two_phones().await;
    one.core
        .migraine_turn_on(me.clone(), TODAY.to_owned())
        .await
        .unwrap();
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    let gone = id_of(&key_one).max(id_of(&key_two));
    let (small, _big) = if id_of(&key_one) < id_of(&key_two) {
        (&one, &two)
    } else {
        (&two, &one)
    };
    let mut says = draft();
    says.note = Some("kept".to_owned());
    small
        .core
        .save_migraine_attack(
            me.clone(),
            AttackDraft {
                id: gone.clone(),
                ..says
            },
        )
        .unwrap();
    assert_eq!(attacks(small, &me).len(), 1);
    assert_eq!(overview(small, &me, now()).attacks[0].note, "kept");
    let kept = overview(small, &me, now()).attacks[0].id.clone();
    assert!(kept < gone);
    small.core.delete_migraine_attack(me.clone(), gone).unwrap();
    assert!(attacks(small, &me).is_empty());
}

// --- review: an older attack must not reach into a later one ------------------

fn running_keys(member: &Member) -> Vec<String> {
    now_of(member)
        .running
        .iter()
        .map(|r| r.key.clone())
        .collect()
}

#[tokio::test]
async fn a_tap_on_an_older_attack_does_not_swallow_the_later_one() {
    let (_family, rosa, me) = rosa().await;
    let old = start(&rosa, &me, now() - 5 * HOUR);
    rosa.core
        .migraine_take(
            old.clone(),
            String::new(),
            now() - 3 * HOUR,
            ZONE.to_owned(),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let new = rosa
        .core
        .migraine_start(me.clone(), now(), ZONE.to_owned(), true)
        .unwrap();
    // A stale quiet screen answers the old attack.
    rosa.core
        .migraine_effect(old.clone(), Effect::Better, now())
        .unwrap();
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    rosa.core.migraine_note(old.clone(), says).unwrap();
    rosa.core
        .migraine_take(old, String::new(), now() - 4 * HOUR, ZONE.to_owned())
        .unwrap();
    assert_eq!(running_keys(&rosa), [new]);
    assert_eq!(overview(&rosa, &me, now()).attacks.len(), 2);
}

#[tokio::test]
async fn an_older_forgotten_attack_is_not_joined_to_the_later_one_by_a_note() {
    let (_family, rosa, me) = rosa().await;
    let old = start(&rosa, &me, now() - 80 * HOUR);
    let new = start(&rosa, &me, now() - HOUR);
    assert_ne!(old, new);
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    rosa.core.migraine_note(old, says).unwrap();
    assert_eq!(overview(&rosa, &me, now()).attacks.len(), 2);
    assert_eq!(running_keys(&rosa), [new]);
}

#[tokio::test]
async fn an_earlier_start_that_runs_into_the_previous_attack_is_refused() {
    let (_family, rosa, me) = rosa().await;
    let mut first = draft();
    first.start = Some(now() - 10 * HOUR);
    first.zone = Some(ZONE.to_owned());
    first.end = Some(now() - 8 * HOUR);
    first.pain = Some(Pain::Severe);
    rosa.core.save_migraine_attack(me.clone(), first).unwrap();
    let key = start(&rosa, &me, now() - 2 * HOUR);
    let mut early = draft();
    early.start = Some(now() - 9 * HOUR);
    assert!(is_invalid(rosa.core.migraine_note(key.clone(), early)));
    assert_eq!(overview(&rosa, &me, now()).attacks.len(), 2);
    assert_eq!(attacks(&rosa, &me).len(), 2);
    let mut later = draft();
    later.start = Some(now() - 3 * HOUR);
    rosa.core.migraine_note(key, later).unwrap();
}

#[tokio::test]
async fn a_start_inside_an_attack_that_is_over_is_never_a_key_that_shows_nothing() {
    let (_family, rosa, me) = rosa().await;
    // Another phone's fast clock said the end four minutes ahead.
    let old = start(&rosa, &me, now() - 5 * HOUR);
    rosa.core
        .migraine_end(old.clone(), now() + 4 * MINUTE)
        .unwrap();
    assert!(running_keys(&rosa).is_empty());
    // A start that begins before the said end, a long time before it ended.
    let again = rosa
        .core
        .migraine_start(me.clone(), now(), ZONE.to_owned(), false);
    match again {
        Ok(key) => assert_eq!(running_keys(&rosa), [key]),
        Err(error) => assert!(matches!(error, CoreError::Invalid { .. })),
    }
    assert_eq!(attacks(&rosa, &me).len(), 1);

    // An attack over for a while: a start before its end is refused.
    let (_family, rosa, me) = rosa_on().await;
    let mut first = draft();
    first.start = Some(now() - 5 * HOUR);
    first.zone = Some(ZONE.to_owned());
    first.end = Some(now() - 5 * MINUTE);
    rosa.core.save_migraine_attack(me.clone(), first).unwrap();
    for new_one in [false, true] {
        assert!(is_invalid(rosa.core.migraine_start(
            me.clone(),
            now() - 15 * MINUTE,
            ZONE.to_owned(),
            new_one
        )));
    }
    assert_eq!(attacks(&rosa, &me).len(), 1);
    assert!(running_keys(&rosa).is_empty());
}

#[tokio::test]
async fn taking_back_a_new_attack_gives_the_old_one_back() {
    let (_family, rosa, me) = rosa().await;
    let old = start(&rosa, &me, now() - 5 * HOUR);
    std::thread::sleep(Duration::from_millis(5));
    let new = rosa
        .core
        .migraine_start(me.clone(), now(), ZONE.to_owned(), true)
        .unwrap();
    assert_eq!(running_keys(&rosa), std::slice::from_ref(&new));
    rosa.core.migraine_cancel(new).unwrap();
    assert_eq!(running_keys(&rosa), std::slice::from_ref(&old));
    assert_eq!(
        rosa.core
            .migraine_start(me.clone(), now(), ZONE.to_owned(), false)
            .unwrap(),
        old
    );
    assert_eq!(attacks(&rosa, &me).len(), 1);
}

#[tokio::test]
async fn an_attack_that_begins_ahead_of_the_clock_can_be_taken_back() {
    let (_family, rosa, me) = rosa().await;
    // Begun while another phone's clock ran a day fast.
    let id = put(
        &rosa,
        &me,
        vec![
            ("kind", json!("migraine_attack")),
            ("start", json!(now() + 24 * HOUR)),
            ("zone", json!(ZONE)),
            ("saved", json!(now())),
        ],
    );
    let vault = rosa.core.vault_of(&me, HealthArea::Migraine).unwrap().id;
    let key = format!("mig|{vault}|{id}");
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    assert!(is_invalid(rosa.core.migraine_note(key.clone(), says)));
    rosa.core.migraine_cancel(key).unwrap();
    assert!(attacks(&rosa, &me).is_empty());
}

// --- review: what two phones say, field by field -------------------------------

/// Two phones that began one attack apart, with the phone that holds the
/// record with the bigger id first.
async fn apart() -> (Family, Member, Member, String, String, String) {
    let (family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let key_two = start(&two, &me, now() - 95 * MINUTE);
    if id_of(&key_one) > id_of(&key_two) {
        (family, one, two, me, key_one, key_two)
    } else {
        (family, two, one, me, key_two, key_one)
    }
}

#[tokio::test]
async fn the_newer_strength_survives_an_edit_that_comes_back_from_a_phone_offline_since() {
    let (_family, big, small, _me, big_key, small_key) = apart().await;
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    big.core.migraine_note(big_key.clone(), says).unwrap();
    // Only the big phone's record has reached the server when the small phone
    // reads, says severe and tidies up: the record of the big phone is gone.
    big.offline(false);
    big.sync().await;
    big.offline(true);
    std::thread::sleep(Duration::from_millis(5));
    small.offline(false);
    small.sync().await;
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    small.core.migraine_note(small_key, says).unwrap();
    small.sync().await;
    // The big phone has heard of none of it and says nausea: its record comes
    // back with a newer write, and an older answer.
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.nausea = Some(Said::Yes);
    big.core.migraine_note(big_key, says).unwrap();
    big.offline(false);
    settle(&[&big, &small]).await;
    for phone in [&big, &small] {
        let attack = &now_of(phone).running[0].attack;
        assert_eq!((attack.pain, attack.nausea), (Pain::Severe, Said::Yes));
    }
}

#[tokio::test]
async fn a_phone_that_knew_both_records_does_not_make_an_old_answer_new() {
    let (_family, big, small, me, big_key, small_key) = apart().await;
    // The small phone says mild; the big one says severe, later.
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    small.core.migraine_note(small_key.clone(), says).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    big.core.migraine_note(big_key, says).unwrap();
    big.offline(false);
    small.offline(false);
    settle(&[&big, &small]).await;
    // Whoever tidies up writes the merged answers; saying nausea after that
    // changes nothing else.
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.nausea = Some(Said::Yes);
    small.core.migraine_note(small_key, says).unwrap();
    settle(&[&big, &small]).await;
    assert_eq!(attacks(&big, &me).len(), 1);
    for phone in [&big, &small] {
        assert_eq!(now_of(phone).running[0].attack.pain, Pain::Severe);
    }
}

#[tokio::test]
async fn a_mark_that_says_nothing_of_the_type_does_not_overrule_one_that_does() {
    let (_family, one, two, me) = two_phones().await;
    one.offline(true);
    two.offline(true);
    let key_one = start(&one, &me, now() - 100 * MINUTE);
    let mut says = draft();
    says.headache_only = Some(true);
    one.core.migraine_note(key_one, says).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    // The other phone only taps start, a moment later.
    start(&two, &me, now() - 99 * MINUTE);
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        assert!(now_of(phone).running[0].attack.headache_only);
    }
    // And a write that does not touch the type leaves it a headache.
    let key = now_of(&one).running[0].key.clone();
    let mut says = draft();
    says.nausea = Some(Said::Yes);
    one.core.migraine_note(key, says).unwrap();
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        assert!(now_of(phone).running[0].attack.headache_only);
    }
}

#[tokio::test]
async fn a_still_on_another_phone_after_a_new_attack_leaves_one_attack_that_runs() {
    let (_family, one, two, me) = two_phones().await;
    let old = start(&one, &me, now() - 20 * HOUR);
    settle(&[&one, &two]).await;
    one.offline(true);
    two.offline(true);
    std::thread::sleep(Duration::from_millis(5));
    one.core
        .migraine_start(me.clone(), now() - 10 * MINUTE, ZONE.to_owned(), true)
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    two.core.migraine_still(old, now()).unwrap();
    one.offline(false);
    two.offline(false);
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        let shown = now_of(phone);
        assert_eq!(shown.running.len(), 1);
        let mut says = draft();
        says.pain = Some(Pain::Mild);
        phone
            .core
            .migraine_note(shown.running[0].key.clone(), says)
            .unwrap();
        assert_eq!(now_of(phone).running.len(), 1);
    }
}

#[tokio::test]
async fn using_an_attack_after_saying_its_end_is_not_known_takes_that_back() {
    let (_family, rosa, me) = rosa_on().await;
    let began = now() - 14 * HOUR;
    let mut said = draft();
    said.start = Some(began);
    said.zone = Some(ZONE.to_owned());
    said.end_unknown = Some(true);
    let id = rosa.core.save_migraine_attack(me.clone(), said).unwrap();
    assert!(now_of(&rosa).running.is_empty());
    let vault = rosa.core.vault_of(&me, HealthArea::Migraine).unwrap().id;
    let key = format!("mig|{vault}|{id}");
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    std::thread::sleep(Duration::from_millis(5));
    rosa.core.migraine_note(key, says).unwrap();
    assert_eq!(now_of(&rosa).running.len(), 1);
}

#[tokio::test]
async fn correcting_a_wrong_date_is_not_refused_for_the_old_one() {
    let (_family, rosa, me) = rosa_on().await;
    let day = |ago: i64| now() - ago * 24 * HOUR;
    for ago in [20, 21] {
        let mut real = draft();
        real.start = Some(day(ago));
        real.zone = Some(ZONE.to_owned());
        real.end = Some(day(ago) + 2 * HOUR);
        rosa.core.save_migraine_attack(me.clone(), real).unwrap();
    }
    let mut wrong = draft();
    wrong.start = Some(day(10));
    wrong.zone = Some(ZONE.to_owned());
    wrong.end_unknown = Some(true);
    let id = rosa.core.save_migraine_attack(me.clone(), wrong).unwrap();
    // The right day lies before the real attack of 21 days ago and is refused
    // only for what it runs into: here it does not.
    let mut right = draft();
    right.id = id;
    right.start = Some(day(30));
    rosa.core.save_migraine_attack(me.clone(), right).unwrap();
    assert_eq!(overview(&rosa, &me, now()).attacks.len(), 3);
}

#[tokio::test]
async fn editing_one_attack_does_not_delete_a_record_that_lies_in_another() {
    let (_family, rosa, me) = rosa().await;
    let s = now() - 30 * HOUR;
    let record = |start: i64, end: Option<i64>, joined: Vec<String>, pain: &str| {
        let mut fields = vec![
            ("kind", json!("migraine_attack")),
            ("start", json!(start)),
            ("zone", json!(ZONE)),
            ("saved", json!(now())),
            ("pain", json!(pain)),
            ("joined", json!(joined)),
        ];
        if let Some(end) = end {
            fields.push(("end", json!(end)));
        }
        fields
    };
    let a = put(&rosa, &me, record(s, Some(s + 3 * HOUR), vec![], "severe"));
    // A record that was tidied into the later attack once, and came back with
    // another date: it lies inside the first attack now.
    let b = put(&rosa, &me, record(s + HOUR, None, vec![], ""));
    let c = put(&rosa, &me, record(s + 20 * HOUR, None, vec![b.clone()], ""));
    let vault = rosa.core.vault_of(&me, HealthArea::Migraine).unwrap().id;
    let mut says = draft();
    says.nausea = Some(Said::Yes);
    rosa.core
        .migraine_note(format!("mig|{vault}|{c}"), says)
        .unwrap();
    let ids: Vec<String> = attacks(&rosa, &me).iter().map(|e| e.id.clone()).collect();
    assert!(ids.contains(&a) && ids.contains(&b) && ids.contains(&c));
    let latest = overview(&rosa, &me, now()).attacks;
    let first = latest
        .iter()
        .find(|x| x.id == a.clone().min(b.clone()))
        .unwrap();
    assert_eq!(first.pain, Pain::Severe);
}

// --- review: medicines, notes, figures -------------------------------------------

#[tokio::test]
async fn taking_a_medicine_away_does_not_change_the_days_of_its_old_doses() {
    let (_family, rosa, me) = rosa_on().await;
    let save = |counts: bool, id: &str| {
        rosa.core
            .save_migraine_medicine(
                me.clone(),
                MigraineMedicineDraft {
                    id: id.to_owned(),
                    name: "Ibuprofen".to_owned(),
                    dose: "400 mg".to_owned(),
                    counts,
                },
            )
            .unwrap()
    };
    let id = save(true, "");
    let when = at("2026-12-20", "09:00");
    let dose = rosa
        .core
        .save_migraine_dose(me.clone(), dose_draft(&id, when))
        .unwrap();
    let lately = || overview(&rosa, &me, at("2026-12-24", "12:00")).painkiller_days_lately;
    assert_eq!(lately(), 1);
    save(false, &id);
    assert_eq!(lately(), 0);
    rosa.core
        .delete_migraine_medicine(me.clone(), id.clone())
        .unwrap();
    assert_eq!(lately(), 0);
    // The dose can still be changed with the id it gives back, and keeps its
    // name.
    let mut edit = dose_draft(&id, when + HOUR);
    edit.id = dose;
    edit.name = "something else".to_owned();
    edit.effect = Effect::Better;
    rosa.core.save_migraine_dose(me.clone(), edit).unwrap();
    let kept = records(&rosa, &me, "migraine_dose");
    assert_eq!(kept[0].fields.get("name"), Some(&json!("Ibuprofen")));
    assert_eq!(kept[0].fields.get("effect"), Some(&json!("better")));
    // A new dose of it is still refused.
    assert!(is_invalid(
        rosa.core
            .save_migraine_dose(me.clone(), dose_draft(&id, when))
    ));
}

#[tokio::test]
async fn a_note_is_not_shown_while_names_are_hidden() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - HOUR);
    let mut says = draft();
    says.note = Some("Sumatriptan nasal 20 mg genommen".to_owned());
    rosa.core.migraine_note(key, says).unwrap();
    rosa.core
        .set_health_prefs(HealthPrefs {
            discreet: false,
            ask_to_unlock: true,
        })
        .unwrap();
    assert_eq!(
        now_of(&rosa).running[0].attack.note,
        "Sumatriptan nasal 20 mg genommen"
    );
    rosa.core.health_lock();
    let seen = now_of(&rosa);
    assert!(seen.names_hidden);
    assert_eq!(seen.running[0].attack.note, "");
}

#[tokio::test]
async fn two_unnamed_doses_a_minute_apart_are_two_and_a_double_tap_is_one() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 2 * HOUR);
    let take = |ago: i64| {
        rosa.core
            .migraine_take(key.clone(), String::new(), now() - ago, ZONE.to_owned())
            .unwrap()
    };
    let first = take(10 * MINUTE);
    assert_eq!(take(10 * MINUTE - 1_000), first);
    assert_ne!(take(9 * MINUTE), first);
}

#[tokio::test]
async fn the_medicines_are_empty_while_the_diary_is_off() {
    let (_family, rosa, me) = rosa_on().await;
    medicine(&rosa, &me, "Sumatriptan", true);
    assert_eq!(rosa.core.migraine_medicines(me.clone()).unwrap().len(), 1);
    rosa.core.migraine_turn_off(me.clone()).unwrap();
    assert!(rosa.core.migraine_medicines(me.clone()).unwrap().is_empty());
}

#[tokio::test]
async fn the_overview_and_the_report_judge_a_dose_standing_alone_among_all_doses() {
    let (_family, rosa, me) = rosa_on().await;
    // The window of the overview begins on the first day of the month twelve
    // months back: 2026-01-01 at 2026-12-24.
    save_dose(&rosa, &me, at("2025-12-31", "23:30"));
    save_dose(&rosa, &me, at("2026-01-01", "00:30"));
    let seen = overview(&rosa, &me, at("2026-12-24", "12:00"));
    assert_eq!(seen.effects.alone, 0);
    let report = rosa
        .core
        .migraine_report(
            me.clone(),
            "2026-01-01".to_owned(),
            "2026-01-31".to_owned(),
            at("2026-12-24", "12:00"),
            ZONE.to_owned(),
            false,
            false,
        )
        .unwrap();
    assert!(report.medicines.iter().all(|m| m.effects.alone == 0));
}

#[tokio::test]
async fn a_dose_dated_far_ahead_does_not_make_the_overview_slow_or_long() {
    let (_family, rosa, me) = rosa_on().await;
    put(
        &rosa,
        &me,
        vec![
            ("kind", json!("migraine_dose")),
            ("name", json!("x")),
            ("at", json!(250_000_000_000_000_i64)),
            ("zone", json!(ZONE)),
            ("counts", json!(true)),
        ],
    );
    let began = std::time::Instant::now();
    let seen = overview(&rosa, &me, at("2026-12-24", "12:00"));
    assert!(seen.months.len() <= 13);
    assert!(began.elapsed() < Duration::from_secs(5));
}

// --- review: the keepers of a child's new vault ----------------------------------------

fn migraine_vaults_of(member: &Member, person: &str) -> usize {
    member
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == person && v.area == Some(HealthArea::Migraine))
        .count()
}

#[tokio::test]
async fn a_vault_of_the_child_that_does_not_open_stops_the_new_one() {
    let (_family, rosa, _ben, tom) = tom_with_four_vaults().await;
    // The server shows Rosa's phone grants that do not open, as it would
    // after rosters it does not let her read: her phone must not sign a new
    // vault from rosters that may name somebody who was taken out.
    let child = tom.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: lafamilia_api::Vaults =
                serde_json::from_slice(&response.body).unwrap();
            for vault in listing.vaults.iter_mut().filter(|v| v.person_id == child) {
                vault.grant = Some(base64::Engine::encode(
                    &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                    [1u8; 82],
                ));
            }
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(
            rosa.core
                .migraine_turn_on(tom.clone(), TODAY.to_owned())
                .await
        ),
        HealthProblem::Unreadable
    );
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(migraine_vaults_of(&rosa, &tom), 0);
}

#[tokio::test]
async fn a_keeper_whose_role_changed_does_not_stop_the_diary_and_is_left_out() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    let house = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .set_role(house, ben.id(), lafamilia_core::MemberRole::Teen)
        .await
        .unwrap();
    rosa.refresh().await;
    on(&rosa, &tom).await;
    let readers: Vec<String> = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == tom && v.area == Some(HealthArea::Migraine))
        .flat_map(|v| v.readers.into_iter().map(|r| r.name))
        .collect();
    assert!(!readers.contains(&"Ben".to_owned()), "{readers:?}");
    assert!(overview(&rosa, &tom, now()).enabled);
}

#[tokio::test]
async fn a_child_nobody_set_up_is_not_set_up_by_turning_the_diary_on() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    rosa.refresh().await;
    ben.refresh().await;
    assert_eq!(
        problem_of(
            rosa.core
                .migraine_turn_on(tom.clone(), TODAY.to_owned())
                .await
        ),
        HealthProblem::NotSetUp
    );
    // Ben can still be named when it is set up properly.
    rosa.core
        .health_set_up_child(tom, vec![ben.id()])
        .await
        .unwrap();
}

#[tokio::test]
async fn the_other_guardian_stays_a_keeper_when_the_illness_vault_of_the_child_was_erased() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    rosa.core
        .health_delete_vault(tom.clone(), HealthArea::Illness)
        .await
        .unwrap();
    rosa.sync().await;
    rosa.refresh().await;
    ben.sync().await;
    ben.refresh().await;
    on(&rosa, &tom).await;
    let readers: Vec<String> = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == tom && v.area == Some(HealthArea::Migraine))
        .flat_map(|v| v.readers.into_iter().map(|r| r.name))
        .collect();
    assert!(readers.contains(&"Ben".to_owned()), "{readers:?}");
    // Only the Migraine area was made: the erased vault stays erased.
    let illness = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == tom && v.area == Some(HealthArea::Illness))
        .count();
    assert_eq!(illness, 0);
}

#[tokio::test]
async fn turning_on_a_vault_the_server_lost_is_not_success() {
    let (_family, rosa, me) = rosa_on().await;
    let two = _family.another_phone(&rosa).await;
    rosa.sync().await;
    two.sync().await;
    // Phone one erases the diary; phone two still holds it.
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    rosa.sync().await;
    two.core.health_refresh().await.unwrap();
    let shown = two
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.person_id == me && v.area == Some(HealthArea::Migraine))
        .map(|v| v.problem);
    assert_eq!(shown, Some(Some(HealthProblem::Missing)));
    // Where two sees the vault as lost, turning on says so: entries made now
    // would go nowhere.
    assert_eq!(
        problem_of(
            two.core
                .migraine_turn_on(me.clone(), TODAY.to_owned())
                .await
        ),
        HealthProblem::Missing
    );
    // Once phone one made a new vault, two takes that one.
    rosa.core
        .migraine_turn_on(me.clone(), TODAY.to_owned())
        .await
        .unwrap();
    rosa.sync().await;
    two.core
        .migraine_turn_on(me.clone(), TODAY.to_owned())
        .await
        .unwrap();
    assert!(overview(&two, &me, now()).enabled);
}

/// What the record of an attack holds of a field, `None` if it holds none.
fn held(member: &Member, person: &str, field: &str) -> Option<Value> {
    let all = attacks(member, person);
    assert_eq!(all.len(), 1);
    all[0].fields.get(field).cloned()
}

#[tokio::test]
async fn an_answer_is_taken_back_and_nothing_else_changes() {
    let (_family, rosa, me) = rosa().await;
    let key = start(&rosa, &me, now() - 30 * MINUTE);
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    says.side = Some(lafamilia_core::Side::Left);
    says.aura = Some(Said::Yes);
    says.nausea = Some(Said::No);
    says.light = Some(Said::Yes);
    says.sound = Some(Said::Yes);
    rosa.core.migraine_note(key.clone(), says).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut back = draft();
    back.pain = Some(Pain::NotSaid);
    back.side = Some(lafamilia_core::Side::NotSaid);
    back.aura = Some(Said::NotSaid);
    back.nausea = Some(Said::NotSaid);
    back.light = Some(Said::NotSaid);
    rosa.core.migraine_note(key.clone(), back).unwrap();
    let attack = &now_of(&rosa).running[0].attack;
    assert_eq!(attack.pain, Pain::NotSaid);
    assert_eq!(attack.side, lafamilia_core::Side::NotSaid);
    assert_eq!(attack.aura, Said::NotSaid);
    assert_eq!(attack.nausea, Said::NotSaid);
    assert_eq!(attack.light, Said::NotSaid);
    // What was not touched stays.
    assert_eq!(attack.sound, Said::Yes);
    // Stored as "not said", with its time.
    assert_eq!(held(&rosa, &me, "pain"), Some(json!("")));
    assert!(held(&rosa, &me, "said_pain").is_some());
    // Taking back what is not said already is no new answer.
    let mut nothing = draft();
    nothing.pain = Some(Pain::NotSaid);
    let before = held(&rosa, &me, "said_pain");
    rosa.core.migraine_note(key.clone(), nothing).unwrap();
    assert_eq!(held(&rosa, &me, "said_pain"), before);
    // And an answer can be said again.
    let mut again = draft();
    again.pain = Some(Pain::Mild);
    rosa.core.migraine_note(key, again).unwrap();
    assert_eq!(now_of(&rosa).running[0].attack.pain, Pain::Mild);
}

#[tokio::test]
async fn an_answer_taken_back_on_one_phone_wins_over_the_older_one_on_the_other() {
    let (_family, one, two, me) = two_phones().await;
    let key = start(&one, &me, now() - 60 * MINUTE);
    settle(&[&one, &two]).await;
    let mut says = draft();
    says.pain = Some(Pain::Severe);
    says.nausea = Some(Said::Yes);
    one.core.migraine_note(key.clone(), says).unwrap();
    settle(&[&one, &two]).await;
    // The second phone takes the answer back; the first has not heard of it
    // when it says another one, which is older than the taking back.
    two.offline(true);
    std::thread::sleep(Duration::from_millis(5));
    let mut back = draft();
    back.pain = Some(Pain::NotSaid);
    two.core
        .migraine_note(running_keys(&two)[0].clone(), back)
        .unwrap();
    two.offline(false);
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        let attack = &now_of(phone).running[0].attack;
        assert_eq!(attack.pain, Pain::NotSaid);
        assert_eq!(attack.nausea, Said::Yes);
    }
    // A later answer on the first phone is an answer again, on both.
    std::thread::sleep(Duration::from_millis(5));
    let mut says = draft();
    says.pain = Some(Pain::Moderate);
    one.core
        .migraine_note(running_keys(&one)[0].clone(), says)
        .unwrap();
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        assert_eq!(now_of(phone).running[0].attack.pain, Pain::Moderate);
    }
}

#[tokio::test]
async fn an_answer_taken_back_stays_back_when_two_records_are_tidied_up() {
    let (_family, big, small, me, big_key, small_key) = apart().await;
    let mut says = draft();
    says.pain = Some(Pain::Mild);
    big.core.migraine_note(big_key, says).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let mut back = draft();
    back.pain = Some(Pain::NotSaid);
    // The small phone's record holds no pain at all: taking back what it does
    // not hold is no change, so the mild answer is only taken back by a phone
    // that has it. Here it first learns of it.
    big.offline(false);
    small.offline(false);
    settle(&[&big, &small]).await;
    small.core.migraine_note(small_key, back).unwrap();
    settle(&[&big, &small]).await;
    assert_eq!(attacks(&big, &me).len(), 1);
    for phone in [&big, &small] {
        assert_eq!(now_of(phone).running[0].attack.pain, Pain::NotSaid);
    }
}

#[tokio::test]
async fn the_effect_of_a_dose_is_taken_back_on_every_phone() {
    let (_family, one, two, me) = two_phones().await;
    let key = start(&one, &me, now() - 4 * HOUR);
    let medicine = medicine(&one, &me, "Ibuprofen", true);
    one.core
        .migraine_take(key.clone(), medicine, now() - 3 * HOUR, ZONE.to_owned())
        .unwrap();
    one.core
        .migraine_effect(key.clone(), Effect::Free, now())
        .unwrap();
    settle(&[&one, &two]).await;
    assert_eq!(now_of(&two).running[0].attack.doses[0].effect, Effect::Free);
    std::thread::sleep(Duration::from_millis(5));
    two.core
        .migraine_effect(running_keys(&two)[0].clone(), Effect::NotSaid, now())
        .unwrap();
    settle(&[&one, &two]).await;
    for phone in [&one, &two] {
        let shown = now_of(phone);
        assert_eq!(shown.running[0].attack.doses[0].effect, Effect::NotSaid);
        assert!(shown.running[0].asks_effect);
    }
    // Nothing to take back and nothing written the second time.
    let before = records(&one, &me, "migraine_dose")[0].fields.clone();
    one.core
        .migraine_effect(key, Effect::NotSaid, now())
        .unwrap();
    assert_eq!(records(&one, &me, "migraine_dose")[0].fields, before);
}

#[tokio::test]
async fn a_migraine_vault_taken_on_the_servers_word_does_not_ring_until_the_keepers_key_is_checked()
{
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    on(&rosa, &tom).await;
    rosa.sync().await;
    ben.refresh().await;
    ben.sync().await;
    ben.sync().await;
    let rings = |member: &Member| {
        member
            .core
            .health_vaults()
            .unwrap()
            .into_iter()
            .find(|vault| vault.person_id == tom && vault.area == Some(HealthArea::Migraine))
            .unwrap()
            .rings
    };
    // Rosa made it herself; Ben has only the server's word for it, so the
    // page can say that his phone shows nothing of a running attack.
    assert!(rings(&rosa));
    assert!(!rings(&ben));
    ben.core.health_lock();
    ben.core
        .health_verify(rosa.core.health_verify_code().unwrap())
        .unwrap();
    ben.core.health_unlock().unwrap();
    assert!(rings(&ben));
}

fn person<'a>(people: &'a [MigrainePerson], id: &str) -> &'a MigrainePerson {
    people.iter().find(|p| p.person_id == id).unwrap()
}

#[tokio::test]
async fn the_page_knows_for_whom_it_opens_without_guessing_from_errors() {
    let (_family, rosa, ben, tom) = tom_with_four_vaults().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());

    // Oneself first, then the others; her own diary is off, Tom has none yet.
    let people = rosa.core.migraine_people().unwrap();
    assert_eq!(
        people.iter().map(|p| &p.person_id).collect::<Vec<_>>(),
        [&rosa_id, &tom]
    );
    let mine = person(&people, &rosa_id);
    assert!(mine.usable && mine.can_turn_on && mine.problem.is_none());
    let child = person(&people, &tom);
    assert_eq!(child.name, "Tom");
    assert!(!child.usable && child.can_turn_on);
    assert_eq!(child.keepers, ["Ben"]);

    // Turned on, there is nothing left to turn on, and Tom opens.
    on(&rosa, &rosa_id).await;
    on(&rosa, &tom).await;
    let people = rosa.core.migraine_people().unwrap();
    for id in [&rosa_id, &tom] {
        let one = person(&people, id);
        assert!(one.usable && !one.can_turn_on && one.keepers.is_empty());
    }
    // Turned off again, it can be turned on again.
    rosa.core.migraine_turn_off(tom.clone()).unwrap();
    let people = rosa.core.migraine_people().unwrap();
    assert!(person(&people, &tom).usable && person(&people, &tom).can_turn_on);

    // The other guardian sees Tom's vault as soon as it is there, and that his
    // own may be turned on.
    rosa.sync().await;
    ben.refresh().await;
    ben.sync().await;
    ben.sync().await;
    let people = ben.core.migraine_people().unwrap();
    assert_eq!(people[0].person_id, ben_id);
    assert!(person(&people, &tom).usable && person(&people, &tom).can_turn_on);
}

#[tokio::test]
async fn somebody_who_only_reads_cannot_turn_the_diary_on_and_a_stranger_is_not_listed() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    turn_on(&rosa, &me);
    // Before it is shared, Ben's list is his own diary only.
    let people = ben.core.migraine_people().unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].person_id, ben.id());

    rosa.share(&me, HealthArea::Migraine, &ben).await;
    rosa.sync().await;
    ben.sync().await;
    ben.refresh().await;
    let people = ben.core.migraine_people().unwrap();
    assert_eq!(people.len(), 2);
    let hers = person(&people, &me);
    assert!(hers.usable);
    assert!(!hers.can_turn_on, "a reader writes nothing");
}

#[tokio::test]
async fn every_dose_of_a_range_is_listed_also_outside_an_attack_and_can_be_changed_and_deleted() {
    let (_family, rosa, me) = rosa_on().await;
    let day = "2026-12-10";
    let (from, to) = (day.to_owned(), plus(day, 1));
    assert!(
        rosa.core
            .migraine_doses(me.clone(), from.clone(), to.clone())
            .unwrap()
            .is_empty()
    );
    // One in an attack, one alone, one on the day after, one far outside.
    rosa.core
        .save_migraine_attack(
            me.clone(),
            AttackDraft {
                start: Some(at(day, "08:00")),
                end: Some(at(day, "12:00")),
                zone: Some(ZONE.to_owned()),
                ..draft()
            },
        )
        .unwrap();
    let inside = save_dose(&rosa, &me, at(day, "09:00"));
    let alone = save_dose(&rosa, &me, at(day, "20:00"));
    let next = save_dose(&rosa, &me, at(&plus(day, 1), "07:00"));
    save_dose(&rosa, &me, at(&plus(day, -30), "07:00"));
    let found = rosa
        .core
        .migraine_doses(me.clone(), from.clone(), to.clone())
        .unwrap();
    assert_eq!(
        found.iter().map(|d| &d.id).collect::<Vec<_>>(),
        [&inside, &alone, &next]
    );
    // One day only.
    let one = rosa
        .core
        .migraine_doses(me.clone(), day.to_owned(), day.to_owned())
        .unwrap();
    assert_eq!(one.len(), 2);
    assert_eq!(one[0].name, "Ibuprofen");

    // The one that stands alone is wrong: it is changed, then deleted.
    let mut again = dose_draft("", at(day, "21:00"));
    again.id = alone.clone();
    again.name = "Paracetamol".to_owned();
    rosa.core.save_migraine_dose(me.clone(), again).unwrap();
    let found = rosa
        .core
        .migraine_doses(me.clone(), from.clone(), to.clone())
        .unwrap();
    assert_eq!(found[1].name, "Paracetamol");
    rosa.core.delete_migraine_dose(me.clone(), alone).unwrap();
    assert_eq!(
        rosa.core
            .migraine_doses(me.clone(), from.clone(), to.clone())
            .unwrap()
            .len(),
        2
    );
    // A range that is not one, or too long.
    assert!(is_invalid(rosa.core.migraine_doses(
        me.clone(),
        to.clone(),
        from.clone()
    )));
    assert!(is_invalid(rosa.core.migraine_doses(
        me.clone(),
        "2020-01-01".to_owned(),
        "2026-12-31".to_owned()
    )));
    // Off: nothing.
    rosa.core.migraine_turn_off(me.clone()).unwrap();
    assert!(rosa.core.migraine_doses(me, from, to).unwrap().is_empty());
}

#[tokio::test]
async fn the_report_tells_an_end_that_is_not_known_from_one_that_was_never_said() {
    let (_family, rosa, me) = rosa_on().await;
    let day = "2026-12-10";
    let save = |offset: i64, end: Option<&str>, unknown: bool| {
        rosa.core
            .save_migraine_attack(
                me.clone(),
                AttackDraft {
                    start: Some(at(&plus(day, offset), "06:00")),
                    end: end.map(|end| at(&plus(day, offset), end)),
                    end_unknown: unknown.then_some(true),
                    zone: Some(ZONE.to_owned()),
                    ..draft()
                },
            )
            .unwrap();
    };
    save(0, Some("07:00"), false);
    save(2, None, true);
    save(4, None, false);
    save(6, None, false);
    let report = rosa
        .core
        .migraine_report(
            me.clone(),
            plus(day, -1),
            plus(day, 7),
            at(&plus(day, 8), "12:00"),
            ZONE.to_owned(),
            false,
            false,
        )
        .unwrap();
    assert_eq!(report.attacks, 4);
    assert_eq!((report.without_end, report.end_unknown), (2, 1));
    let marks: Vec<(bool, bool)> = report
        .lines
        .iter()
        .map(|line| (line.end.is_some(), line.end_unknown))
        .collect();
    assert_eq!(
        marks,
        [(true, false), (false, true), (false, false), (false, false)]
    );
}
