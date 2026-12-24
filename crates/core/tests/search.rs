//! The one search over everything a household keeps.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{Core, HitKind};
use serde_json::{Value, json};

const TODAY: &str = "2026-12-21";

struct Home {
    _phone: Phone,
    core: Arc<Core>,
}

impl Home {
    fn new(records: Vec<(&str, Value)>) -> Self {
        let phone = Phone::new();
        let core = phone.start();
        for (id, fields) in records {
            core.set_fields("home".to_owned(), id.to_owned(), fields.to_string())
                .unwrap();
        }
        Self {
            _phone: phone,
            core,
        }
    }

    fn find(&self, query: &str) -> Vec<(HitKind, String)> {
        self.core
            .search("home".to_owned(), query.to_owned(), TODAY.to_owned())
            .unwrap()
            .into_iter()
            .map(|hit| (hit.kind, hit.id))
            .collect()
    }

    fn ids(&self, query: &str) -> Vec<String> {
        self.find(query).into_iter().map(|(_, id)| id).collect()
    }
}

#[test]
fn a_thing_is_found_by_its_place_and_says_the_way_there() {
    let home = Home::new(vec![
        ("cellar", json!({"kind": "room", "name": "Keller"})),
        (
            "shelf",
            json!({"kind": "furniture", "name": "Regal", "room": "cellar"}),
        ),
        (
            "case",
            json!({"kind": "box", "name": "Werkzeugkiste", "place": "shelf"}),
        ),
        (
            "drill",
            json!({"kind": "item", "name": "Bohrmaschine", "place": "case"}),
        ),
    ]);
    let hits = home
        .core
        .search("home".into(), "bohr keller".into(), TODAY.into())
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Bohrmaschine");
    assert_eq!(hits[0].detail, "Keller › Regal › Werkzeugkiste");
    assert_eq!(hits[0].within.as_deref(), Some("case"));
}

#[test]
fn umlauts_accents_and_case_make_no_difference() {
    let home = Home::new(vec![
        ("a", json!({"kind": "recipe", "title": "Crème brûlée"})),
        ("b", json!({"kind": "task", "name": "Müll rausbringen"})),
    ]);
    assert_eq!(home.ids("creme"), ["a"]);
    assert_eq!(home.ids("MUELL"), ["b"]);
    assert_eq!(home.ids("müll"), ["b"]);
    assert_eq!(home.ids("mull"), ["b"]);
}

#[test]
fn a_written_out_umlaut_matches_no_letters_across_a_word() {
    let home = Home::new(vec![
        ("a", json!({"kind": "item", "name": "Olivenöl"})),
        ("b", json!({"kind": "contact", "name": "Frau Noether"})),
    ]);
    assert_eq!(home.ids("noe"), ["b"]);
    assert_eq!(home.ids("olivenöl"), ["a"]);
    assert_eq!(home.ids("olivenoel"), ["a"]);
    assert_eq!(home.ids("öl"), ["a"]);
}

#[test]
fn a_recipe_is_found_by_an_ingredient_and_a_task_by_a_step() {
    let home = Home::new(vec![
        ("curry", json!({"kind": "recipe", "title": "Linsencurry"})),
        (
            "i",
            json!({"kind": "ingredient", "recipe": "curry", "name": "Kokosmilch"}),
        ),
        ("bath", json!({"kind": "task", "name": "Bad putzen"})),
        (
            "s",
            json!({"kind": "step", "task": "bath", "name": "Waschbecken"}),
        ),
    ]);
    assert_eq!(home.find("kokos"), [(HitKind::Recipe, "curry".to_owned())]);
    assert_eq!(
        home.find("waschbecken"),
        [(HitKind::Task, "bath".to_owned())]
    );
}

#[test]
fn titles_come_before_mentions_and_what_has_passed_comes_last() {
    let event = |title: &str, day: &str, repeat: Value| {
        json!({"kind": "event", "title": title, "start_day": day, "end_day": day,
               "repeat": repeat, "until": ""})
    };
    let home = Home::new(vec![
        ("old", event("Zahnarzt", "2026-03-01", Value::Null)),
        ("next", event("Zahnarzt", "2026-12-28", Value::Null)),
        (
            "yearly",
            event("Kontrolle Zahnarzt", "2025-01-10", json!({"unit": "year"})),
        ),
        (
            "note",
            json!({"kind": "note", "text": "Bonusheft\nfür den Zahnarzt"}),
        ),
    ]);
    assert_eq!(home.ids("zahnarzt"), ["next", "yearly", "note", "old"]);
}

#[test]
fn a_password_is_never_searched() {
    let home = Home::new(vec![(
        "wifi",
        json!({"kind": "manual", "title": "WLAN", "text": "", "network": "Zuhause",
               "password": "geheim123"}),
    )]);
    assert!(home.ids("geheim").is_empty());
    assert_eq!(home.ids("wlan"), ["wifi"]);
}

#[test]
fn what_is_bought_already_and_an_empty_search_find_nothing() {
    let entry = |name: &str, done: Value| json!({"kind": "entry", "list": "shop", "name": name, "done_at": done});
    let home = Home::new(vec![
        ("shop", json!({"kind": "list", "name": "Einkauf"})),
        ("milk", entry("Milch", Value::Null)),
        ("oat", entry("Hafermilch", json!(1_700_000_000_000_i64))),
    ]);
    assert_eq!(home.ids("milch"), ["milk"]);
    assert!(home.ids("  ").is_empty());
    assert!(home.ids("—").is_empty());
}

#[test]
fn boxes_that_are_in_each_other_do_not_hang_the_search() {
    let home = Home::new(vec![
        ("a", json!({"kind": "box", "name": "Kiste A", "place": "b"})),
        ("b", json!({"kind": "box", "name": "Kiste B", "place": "a"})),
    ]);
    assert_eq!(home.ids("kiste").len(), 2);
}

#[test]
fn the_first_steps_are_ticked_off_by_doing_them_and_can_be_hidden() {
    let home = Home::new(vec![("bins", json!({"kind": "task", "name": "Müll"}))]);
    let steps = home.core.first_steps("home".to_owned()).unwrap();
    let done: Vec<&str> = steps
        .iter()
        .filter(|step| step.done)
        .map(|step| step.id.as_str())
        .collect();
    assert_eq!((steps.len(), done), (6, vec!["task"]));
    home.core.hide_first_steps().unwrap();
    assert!(home.core.first_steps("home".to_owned()).unwrap().is_empty());
}
