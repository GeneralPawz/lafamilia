//! The inventory on one phone: places, stock, best-before days, search and
//! scanning.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{Core, CoreError, ExpiryState, ItemDraft, PlaceKind, Scanned, place_label};

const SPACE: &str = "home";
const TODAY: &str = "2026-12-21";

fn space() -> String {
    SPACE.to_owned()
}

fn today() -> String {
    TODAY.to_owned()
}

/// A kitchen with a cupboard that holds a box.
struct Kitchen {
    _phone: Phone,
    core: Arc<Core>,
    room: String,
    cupboard: String,
    tin: String,
}

impl Kitchen {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        let room = core
            .add_room(space(), "Küche".to_owned(), 0, "medium".to_owned())
            .unwrap();
        let cupboard = core
            .add_furniture(space(), room.clone(), "cupboard".to_owned())
            .unwrap();
        let tin = core
            .save_box(space(), None, "Keksdose".to_owned(), Some(cupboard.clone()))
            .unwrap();
        Self {
            _phone: phone,
            core,
            room,
            cupboard,
            tin,
        }
    }

    fn add(&self, name: &str, quantity: f64, place: Option<&str>) -> String {
        self.core
            .save_item(space(), draft(name, quantity, place), today())
            .unwrap()
    }

    fn quantity(&self, item: &str) -> f64 {
        self.core
            .item(space(), item.to_owned(), today())
            .unwrap()
            .quantity
    }
}

fn draft(name: &str, quantity: f64, place: Option<&str>) -> ItemDraft {
    ItemDraft {
        photo: String::new(),
        id: String::new(),
        name: name.to_owned(),
        unit: String::new(),
        quantity,
        minimum: 0.0,
        best_before: None,
        barcode: String::new(),
        note: String::new(),
        place: place.map(str::to_owned),
    }
}

#[test]
fn things_lie_in_boxes_in_furniture_in_rooms() {
    let kitchen = Kitchen::new();
    let biscuits = kitchen.add("Kekse", 2.0, Some(&kitchen.tin));
    let core = &kitchen.core;

    let home = core.inventory_place(space(), None, today()).unwrap();
    assert_eq!(home.here, None);
    assert_eq!(home.places.len(), 1);
    assert_eq!(home.places[0].place.id, kitchen.room);
    assert_eq!(home.places[0].items, 1);

    let room = core
        .inventory_place(space(), Some(kitchen.room.clone()), today())
        .unwrap();
    assert_eq!(room.places[0].place.id, kitchen.cupboard);
    assert_eq!(room.places[0].place.kind, PlaceKind::Furniture);
    assert_eq!(room.places[0].place.shape, "cupboard");

    let tin = core
        .inventory_place(space(), Some(kitchen.tin.clone()), today())
        .unwrap();
    let here = tin.here.unwrap();
    assert_eq!(here.level, Some(0));
    let path: Vec<_> = here.path.iter().map(|step| step.id.as_str()).collect();
    assert_eq!(path, [kitchen.room.as_str(), kitchen.cupboard.as_str()]);
    assert_eq!(tin.items.len(), 1);
    assert_eq!(tin.items[0].id, biscuits);
    assert_eq!(tin.items[0].path.len(), 3);

    assert!(matches!(
        core.inventory_place(space(), Some("nowhere".to_owned()), today()),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn stock_is_counted_from_movements() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    let flour = kitchen.add("Mehl", 3.0, Some(&kitchen.cupboard));
    core.change_stock(space(), flour.clone(), -1.0, today())
        .unwrap();
    assert_eq!(kitchen.quantity(&flour), 2.0);
    assert!(matches!(
        core.change_stock(space(), flour.clone(), -3.0, today()),
        Err(CoreError::Invalid { .. })
    ));

    // Counting the shelf books the difference.
    let mut counted = draft("Mehl", 5.0, Some(&kitchen.cupboard));
    counted.id = flour.clone();
    counted.minimum = 6.0;
    core.save_item(space(), counted, today()).unwrap();
    assert_eq!(kitchen.quantity(&flour), 5.0);
    let low = core.low_stock(space(), today()).unwrap();
    assert_eq!(low.len(), 1);
    assert!(low[0].low);

    core.change_stock(space(), flour.clone(), 0.5, today())
        .unwrap();
    core.change_stock(space(), flour.clone(), 0.6, today())
        .unwrap();
    assert_eq!(kitchen.quantity(&flour), 6.1);
    assert!(core.low_stock(space(), today()).unwrap().is_empty());

    core.delete_item(space(), flour.clone()).unwrap();
    assert!(core.item(space(), flour, today()).is_err());
}

#[test]
fn what_expires_first_comes_first() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    for (name, date, quantity) in [
        ("Joghurt", "2026-12-24", 1.0),
        ("Milch", "2026-12-19", 1.0),
        ("Leer", "2026-12-18", 0.0),
        ("Reis", "2027-06-01", 1.0),
    ] {
        let mut item = draft(name, quantity, None);
        item.best_before = Some(date.to_owned());
        core.save_item(space(), item, today()).unwrap();
    }
    let soon = core.expiring_items(space(), today(), 30).unwrap();
    let names: Vec<_> = soon.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["Milch", "Joghurt"]);
    assert_eq!(soon[0].days_left, Some(-2));
    assert_eq!(soon[0].expiry, Some(ExpiryState::Expired));
    assert_eq!(soon[1].expiry, Some(ExpiryState::Soon));

    let mut wrong = draft("Käse", 1.0, None);
    wrong.best_before = Some("31.12.2026".to_owned());
    assert!(matches!(
        core.save_item(space(), wrong, today()),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn search_finds_things_by_any_of_their_words() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    kitchen.add("Haferkekse", 1.0, Some(&kitchen.tin));
    kitchen.add("Haferflocken", 1.0, Some(&kitchen.cupboard));
    let found = core
        .find_things(space(), "hafer keksdose".to_owned(), today())
        .unwrap();
    let names: Vec<_> = found.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["Haferkekse"]);
    let found = core
        .find_things(space(), "KEKS".to_owned(), today())
        .unwrap();
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.places.len(), 1);
    assert_eq!(found.places[0].place.id, kitchen.tin);
    assert!(
        core.find_things(space(), "  ".to_owned(), today())
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn a_scanned_code_is_a_place_a_known_product_or_a_new_one() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    let mut nutella = draft("Nuss-Nougat-Creme", 1.0, None);
    nutella.barcode = "4008400401621".to_owned();
    let id = core.save_item(space(), nutella, today()).unwrap();

    let scan = |code: String| core.scanned(space(), code, today()).unwrap();
    assert_eq!(
        scan(place_label(kitchen.tin.clone())),
        Scanned::Place {
            place: kitchen.tin.clone()
        }
    );
    assert_eq!(
        scan(" 4008400401621 ".to_owned()),
        Scanned::Item { item: id }
    );
    assert_eq!(
        scan("4000417025005".to_owned()),
        Scanned::Unknown {
            barcode: "4000417025005".to_owned()
        }
    );
    assert_eq!(scan(place_label("gone".to_owned())), Scanned::Gone);
}

#[test]
fn boxes_stay_a_tree() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    let inner = core
        .save_box(space(), None, "Innen".to_owned(), Some(kitchen.tin.clone()))
        .unwrap();
    let rejected = core.save_box(
        space(),
        Some(kitchen.tin.clone()),
        "Keksdose".to_owned(),
        Some(inner.clone()),
    );
    assert!(matches!(rejected, Err(CoreError::Invalid { .. })));

    // Deleting a box puts what was in it where the box was.
    let sweets = kitchen.add("Bonbons", 1.0, Some(&inner));
    core.delete_box(space(), kitchen.tin.clone()).unwrap();
    let cupboard = core
        .inventory_place(space(), Some(kitchen.cupboard.clone()), today())
        .unwrap();
    assert_eq!(cupboard.places.len(), 1);
    assert_eq!(cupboard.places[0].place.id, inner);
    assert_eq!(cupboard.places[0].items, 1);

    // Without the room, its furniture is gone: the box lies nowhere and
    // shows with the home.
    core.delete_room(space(), kitchen.room.clone()).unwrap();
    let home = core.inventory_place(space(), None, today()).unwrap();
    assert_eq!(home.places.len(), 1);
    assert_eq!(home.places[0].place.id, inner);
    let sweets = core.item(space(), sweets, today()).unwrap();
    assert_eq!(sweets.level, None);
    assert_eq!(sweets.path.len(), 1);
}

#[test]
fn the_model_marks_where_a_thing_is() {
    let kitchen = Kitchen::new();
    let core = &kitchen.core;
    let biscuits = kitchen.add("Kekse", 1.0, Some(&kitchen.tin));
    let plain = core.home_model(space(), None, None).unwrap();
    let marked = core.home_model(space(), None, Some(biscuits)).unwrap();
    assert_ne!(marked, plain);
    // Its box and its cupboard are where it is.
    let cupboard = core
        .home_model(space(), None, Some(kitchen.cupboard.clone()))
        .unwrap();
    assert_eq!(marked, cupboard);
    let nowhere = kitchen.add("Lose", 1.0, None);
    assert_eq!(
        core.home_model(space(), None, Some(nowhere)).unwrap(),
        plain
    );
}

#[test]
fn a_thing_carries_a_photo_which_an_edit_can_keep_replace_and_remove() {
    let kitchen = Kitchen::new();
    let photo = "a".repeat(64);
    let id = kitchen
        .core
        .save_item(
            space(),
            ItemDraft {
                photo: photo.clone(),
                ..draft("Mehl", 2.0, Some(&kitchen.tin))
            },
            today(),
        )
        .unwrap();
    let item = kitchen.core.item(space(), id.clone(), today()).unwrap();
    assert_eq!(item.photo, photo);

    // Saved again as it was shown, the photo stays.
    let same = ItemDraft {
        id: id.clone(),
        photo: item.photo.clone(),
        ..draft("Mehl", 2.0, Some(&kitchen.tin))
    };
    kitchen.core.save_item(space(), same, today()).unwrap();
    assert_eq!(
        kitchen
            .core
            .item(space(), id.clone(), today())
            .unwrap()
            .photo,
        photo
    );

    let gone = ItemDraft {
        id: id.clone(),
        ..draft("Mehl", 2.0, Some(&kitchen.tin))
    };
    kitchen.core.save_item(space(), gone, today()).unwrap();
    assert_eq!(
        kitchen
            .core
            .item(space(), id.clone(), today())
            .unwrap()
            .photo,
        ""
    );

    let bad = ItemDraft {
        photo: "not a photo".to_owned(),
        ..draft("Reis", 1.0, None)
    };
    assert!(matches!(
        kitchen.core.save_item(space(), bad, today()),
        Err(CoreError::Invalid { .. })
    ));
}
