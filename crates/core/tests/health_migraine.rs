//! The migraine diary in the sealed vault: the attack functions that work
//! while the phone is locked and offline, two phones writing one attack, and
//! what a phone shows of medicines while it asks for the screen lock.

mod common;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::family::{Family, Member, rosa_and_ben};
use lafamilia_core::{
    AttackDraft, AttackState, CoreError, Effect, HealthArea, HealthPrefs, HealthProblem,
    HealthState, MigraineNow, Pain, Said, VaultEntry,
};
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
    assert!(is_invalid(rosa.core.migraine_effect(
        key.clone(),
        Effect::NotSaid,
        now()
    )));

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
    // began. It is left as that, and a tap that says it goes on takes it back.
    rosa.core.health_unlock().unwrap();
    assert_eq!(attacks(&rosa, &me).len(), 1);
    assert!(now_of(&rosa).running.is_empty());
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
