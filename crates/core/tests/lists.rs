//! Lists on one phone: shopping by the sections of a shop, quick entry that
//! adds up, history and suggestions, finishing a shop into the inventory,
//! custom lists and wishlists without a server.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{
    Core, CoreError, EntryDraft, EntryInfo, IngredientDraft, ItemDraft, ListDraft, ListInfo,
    ListKind, Need, RecipeDraft, shop_sections,
};

const SPACE: &str = "home";
const TODAY: &str = "2026-12-21";
const ROSA: &str = "person-rosa";

struct Home {
    _phone: Phone,
    core: Arc<Core>,
    shopping: String,
}

impl Home {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        let shopping = core
            .shopping_list(SPACE.to_owned(), "Einkauf".to_owned())
            .unwrap();
        Self {
            _phone: phone,
            core,
            shopping,
        }
    }

    fn quick(&self, line: &str) -> String {
        self.core
            .add_quick(
                SPACE.to_owned(),
                self.shopping.clone(),
                line.to_owned(),
                ROSA.to_owned(),
            )
            .unwrap()
    }

    fn open(&self, list: &str) -> Vec<EntryInfo> {
        self.core
            .list(SPACE.to_owned(), list.to_owned())
            .unwrap()
            .open
            .into_iter()
            .flat_map(|section| section.entries)
            .collect()
    }

    fn names(&self, list: &str) -> Vec<String> {
        self.open(list).into_iter().map(|e| e.name).collect()
    }

    fn entry(&self, list: &str, name: &str) -> EntryInfo {
        self.open(list)
            .into_iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("no open {name}"))
    }

    fn make_list(&self, name: &str, kind: ListKind, owner: Option<&str>) -> String {
        self.core
            .save_list(
                SPACE.to_owned(),
                ListDraft {
                    id: String::new(),
                    name: name.to_owned(),
                    kind,
                    owner: owner.map(str::to_owned),
                    icon: "bag".to_owned(),
                },
            )
            .unwrap()
    }

    fn save(&self, draft: EntryDraft) -> Result<String, CoreError> {
        self.core.save_entry(SPACE.to_owned(), draft)
    }

    fn tick(&self, id: &str, done: bool) {
        self.core
            .tick_entry(SPACE.to_owned(), id.to_owned(), ROSA.to_owned(), done)
            .unwrap();
    }

    /// The id of a ticked entry, by name.
    fn entry_id_of_ticked(&self, name: &str) -> String {
        self.core
            .list(SPACE.to_owned(), self.shopping.clone())
            .unwrap()
            .done
            .into_iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("no ticked {name}"))
            .id
    }

    fn lists(&self) -> Vec<ListInfo> {
        self.core.lists(SPACE.to_owned(), ROSA.to_owned()).unwrap()
    }
}

fn draft(list: &str, name: &str) -> EntryDraft {
    EntryDraft {
        id: String::new(),
        list: list.to_owned(),
        name: name.to_owned(),
        quantity: None,
        unit: String::new(),
        note: String::new(),
        link: String::new(),
        price: None,
        stars: 0,
        section: String::new(),
        item: None,
        by: ROSA.to_owned(),
    }
}

fn reason(error: CoreError) -> String {
    match error {
        CoreError::Invalid { reason } => reason,
        other => panic!("not a refusal: {other:?}"),
    }
}

#[test]
fn the_shopping_list_is_made_once_with_the_same_id_on_every_phone() {
    let home = Home::new();
    assert_eq!(home.shopping, "shopping");
    let again = home
        .core
        .shopping_list(SPACE.to_owned(), "Anders".to_owned())
        .unwrap();
    assert_eq!(again, "shopping");
    let lists = home.lists();
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].name, "Einkauf");
    assert_eq!(lists[0].kind, ListKind::Shopping);
    // Another phone makes the very same record.
    let other = Home::new();
    assert_eq!(other.shopping, home.shopping);
}

#[test]
fn the_sections_of_a_shop_are_in_the_order_of_a_walk() {
    let sections = shop_sections();
    assert_eq!(sections.len(), 15);
    assert_eq!(sections.first().map(String::as_str), Some("produce"));
    assert_eq!(sections.last().map(String::as_str), Some("other"));
}

#[test]
fn lists_come_shopping_first_then_custom_then_wishes_each_by_name() {
    let home = Home::new();
    home.make_list("Zelten", ListKind::Custom, None);
    home.make_list("Bücher", ListKind::Custom, None);
    home.make_list("Wünsche von Zoë", ListKind::Wishes, Some("person-zoe"));
    home.make_list("Wünsche von Rosa", ListKind::Wishes, Some(ROSA));
    let names: Vec<String> = home.lists().into_iter().map(|list| list.name).collect();
    assert_eq!(
        names,
        [
            "Einkauf",
            "Bücher",
            "Zelten",
            "Wünsche von Rosa",
            "Wünsche von Zoë"
        ]
    );
}

#[test]
fn a_shopping_list_shows_the_open_entries_by_the_sections_of_a_shop() {
    let home = Home::new();
    for line in ["Zahnpasta", "Milch", "Äpfel", "Brot", "Dings"] {
        home.quick(line);
    }
    let view = home
        .core
        .list(SPACE.to_owned(), home.shopping.clone())
        .unwrap();
    let sections: Vec<&str> = view.open.iter().map(|s| s.section.as_str()).collect();
    assert_eq!(sections, ["produce", "bakery", "dairy", "hygiene", "other"]);
    assert_eq!(view.open[0].entries[0].name, "Äpfel");
    assert_eq!(view.open[0].entries[0].section, "produce");
    assert_eq!((view.info.open, view.info.done), (5, 0));
}

#[test]
fn a_chosen_section_beats_the_guess() {
    let home = Home::new();
    let mut milk = draft(&home.shopping, "Milch");
    milk.section = "baby".to_owned();
    home.save(milk).unwrap();
    assert_eq!(home.entry(&home.shopping, "Milch").section, "baby");
    let mut wrong = draft(&home.shopping, "Brot");
    wrong.section = "aisle 7".to_owned();
    assert!(reason(home.save(wrong).unwrap_err()).contains("section"));
}

#[test]
fn a_line_adds_up_with_an_open_entry_of_the_same_name() {
    let home = Home::new();
    let first = home.quick("Milch");
    let second = home.quick("milch");
    assert_eq!(first, second);
    assert_eq!(home.entry(&home.shopping, "Milch").quantity, Some(2.0));
    home.quick("3 Milch");
    assert_eq!(home.entry(&home.shopping, "Milch").quantity, Some(5.0));
    assert_eq!(home.names(&home.shopping), ["Milch"]);
}

#[test]
fn grams_and_kilograms_and_millilitres_and_litres_are_added_with_conversion() {
    let home = Home::new();
    home.quick("500 g Mehl");
    home.quick("1 kg Mehl");
    let flour = home.entry(&home.shopping, "Mehl");
    assert_eq!((flour.quantity, flour.unit.as_str()), (Some(1.5), "kg"));
    home.quick("200 g Mehl");
    let flour = home.entry(&home.shopping, "Mehl");
    assert_eq!((flour.quantity, flour.unit.as_str()), (Some(1.7), "kg"));

    home.quick("250 ml Milch");
    home.quick("1 l Milch");
    let milk = home.entry(&home.shopping, "Milch");
    assert_eq!((milk.quantity, milk.unit.as_str()), (Some(1.25), "l"));

    home.quick("200 g Butter");
    home.quick("300 g Butter");
    let butter = home.entry(&home.shopping, "Butter");
    assert_eq!((butter.quantity, butter.unit.as_str()), (Some(500.0), "g"));
}

#[test]
fn things_that_cannot_be_added_stay_apart() {
    let home = Home::new();
    home.quick("500 g Käse");
    home.quick("2 Packungen Käse");
    home.quick("1 l Käse");
    assert_eq!(home.names(&home.shopping).len(), 3);
}

#[test]
fn a_ticked_entry_is_not_added_to() {
    let home = Home::new();
    let milk = home.quick("Milch");
    home.tick(&milk, true);
    let again = home.quick("Milch");
    assert_ne!(milk, again);
    assert_eq!(home.entry(&home.shopping, "Milch").id, again);
}

#[test]
fn a_line_with_nothing_to_buy_is_refused() {
    let home = Home::new();
    for line in ["", "   "] {
        let result = home.core.add_quick(
            SPACE.to_owned(),
            home.shopping.clone(),
            line.to_owned(),
            ROSA.to_owned(),
        );
        assert!(matches!(result, Err(CoreError::Invalid { .. })), "{line:?}");
    }
    assert!(
        home.core
            .add_quick(
                SPACE.to_owned(),
                "no-list".to_owned(),
                "Milch".to_owned(),
                ROSA.to_owned()
            )
            .is_err()
    );
}

#[test]
fn ticking_moves_an_entry_down_and_unticking_brings_it_back() {
    let home = Home::new();
    let milk = home.quick("Milch");
    home.quick("Brot");
    home.tick(&milk, true);
    let view = home
        .core
        .list(SPACE.to_owned(), home.shopping.clone())
        .unwrap();
    assert_eq!(view.done.len(), 1);
    assert_eq!(view.done[0].done_by.as_deref(), Some(ROSA));
    assert!(view.done[0].done_at.is_some());
    assert_eq!((view.info.open, view.info.done), (1, 1));
    // Ticking twice changes nothing.
    let at = view.done[0].done_at;
    home.tick(&milk, true);
    let view = home
        .core
        .list(SPACE.to_owned(), home.shopping.clone())
        .unwrap();
    assert_eq!(view.done[0].done_at, at);
    home.tick(&milk, false);
    let view = home
        .core
        .list(SPACE.to_owned(), home.shopping.clone())
        .unwrap();
    assert!(view.done.is_empty());
    assert_eq!(view.info.open, 2);
}

#[test]
fn an_entry_is_checked_before_it_is_kept() {
    let home = Home::new();
    let list = &home.shopping;
    let mut link = draft(list, "Buch");
    for wrong in ["javascript:alert(1)", "ftp://x.org/a", "x.org"] {
        link.link = wrong.to_owned();
        assert!(reason(home.save(link.clone()).unwrap_err()).contains("link"));
    }
    let mut zero = draft(list, "Buch");
    zero.quantity = Some(0.0);
    assert!(home.save(zero).is_err());
    let mut stars = draft(list, "Buch");
    stars.stars = 2;
    assert!(reason(home.save(stars).unwrap_err()).contains("wish"));
    let mut price = draft(list, "Buch");
    price.price = Some(5.0);
    assert!(home.save(price).is_err());
    let mut ghost = draft(list, "Buch");
    ghost.item = Some("nothing".to_owned());
    assert!(home.save(ghost).is_err());
    assert!(home.save(draft(list, "   ")).is_err());
    assert!(home.save(draft("no-list", "Buch")).is_err());
    assert!(home.names(list).is_empty());
}

#[test]
fn a_wish_has_stars_a_price_and_a_link() {
    let home = Home::new();
    let list = home.make_list("Wünsche", ListKind::Wishes, Some(ROSA));
    let mut wish = draft(&list, "Fahrradhelm");
    wish.stars = 3;
    wish.price = Some(49.9);
    wish.link = "https://example.org/helm".to_owned();
    wish.note = "Größe M".to_owned();
    let id = home.save(wish.clone()).unwrap();
    let shown = home.entry(&list, "Fahrradhelm");
    assert_eq!(shown.id, id);
    assert_eq!((shown.stars, shown.price), (3, Some(49.9)));
    assert_eq!(shown.link, "https://example.org/helm");
    assert_eq!(shown.section, "");
    wish.stars = 4;
    assert!(home.save(wish).is_err());
}

#[test]
fn a_wishlist_belongs_to_somebody_and_other_lists_to_nobody() {
    let home = Home::new();
    let save = |kind, owner: Option<&str>| {
        home.core.save_list(
            SPACE.to_owned(),
            ListDraft {
                id: String::new(),
                name: "Liste".to_owned(),
                kind,
                owner: owner.map(str::to_owned),
                icon: String::new(),
            },
        )
    };
    assert!(save(ListKind::Wishes, None).is_err());
    assert!(save(ListKind::Wishes, Some(" ")).is_err());
    assert!(save(ListKind::Custom, Some(ROSA)).is_err());
    assert!(save(ListKind::Custom, None).is_ok());
    assert!(save(ListKind::Wishes, Some(ROSA)).is_ok());
}

#[test]
fn a_list_keeps_its_kind_and_an_entry_its_list() {
    let home = Home::new();
    let list = home.make_list("Zelten", ListKind::Custom, None);
    let result = home.core.save_list(
        SPACE.to_owned(),
        ListDraft {
            id: list.clone(),
            name: "Zelten".to_owned(),
            kind: ListKind::Shopping,
            owner: None,
            icon: String::new(),
        },
    );
    assert!(reason(result.unwrap_err()).contains("kind"));
    let id = home.save(draft(&list, "Zelt")).unwrap();
    let mut moved = draft(&home.shopping, "Zelt");
    moved.id = id;
    assert!(reason(home.save(moved).unwrap_err()).contains("list"));
}

#[test]
fn an_entry_can_be_moved_before_another_and_to_the_end() {
    let home = Home::new();
    let list = home.make_list("Packen", ListKind::Custom, None);
    let ids: Vec<String> = ["a", "b", "c", "d"]
        .iter()
        .map(|name| home.save(draft(&list, name)).unwrap())
        .collect();
    let mv = |id: &str, before: Option<&String>| {
        home.core
            .move_entry(SPACE.to_owned(), id.to_owned(), before.cloned())
    };
    assert_eq!(home.names(&list), ["a", "b", "c", "d"]);
    mv(&ids[3], Some(&ids[0])).unwrap();
    assert_eq!(home.names(&list), ["d", "a", "b", "c"]);
    mv(&ids[0], Some(&ids[2])).unwrap();
    assert_eq!(home.names(&list), ["d", "b", "a", "c"]);
    mv(&ids[3], None).unwrap();
    assert_eq!(home.names(&list), ["b", "a", "c", "d"]);
    assert!(mv(&ids[0], Some(&"nowhere".to_owned())).is_err());
    // Another list's entry is no place to go.
    let other = home.make_list("Anders", ListKind::Custom, None);
    let foreign = home.save(draft(&other, "x")).unwrap();
    assert!(mv(&ids[0], Some(&foreign)).is_err());
}

#[test]
fn moving_again_and_again_into_one_gap_keeps_the_order() {
    let home = Home::new();
    let list = home.make_list("Packen", ListKind::Custom, None);
    home.save(draft(&list, "a")).unwrap();
    let z = home.save(draft(&list, "z")).unwrap();
    let movers: Vec<String> = (1..=60)
        .map(|n| home.save(draft(&list, &format!("m{n}"))).unwrap())
        .collect();
    // Every mover goes before the one moved last, so the gap right behind
    // "a" is halved sixty times.
    let mut before = z;
    for mover in &movers {
        home.core
            .move_entry(SPACE.to_owned(), mover.clone(), Some(before))
            .unwrap();
        before = mover.clone();
    }
    let mut expected = vec!["a".to_owned()];
    expected.extend((1..=60).rev().map(|n| format!("m{n}")));
    expected.push("z".to_owned());
    assert_eq!(home.names(&list), expected);
}

#[test]
fn deleting_a_list_deletes_its_entries() {
    let home = Home::new();
    let list = home.make_list("Zelten", ListKind::Custom, None);
    let entry = home.save(draft(&list, "Zelt")).unwrap();
    home.core
        .delete_list(SPACE.to_owned(), list.clone())
        .unwrap();
    assert!(home.core.list(SPACE.to_owned(), list).is_err());
    assert!(home.core.delete_entry(SPACE.to_owned(), entry).is_err());
    assert_eq!(home.lists().len(), 1);
}

/// Buys these (each line once per round) and finishes the shop.
fn buy(home: &Home, lines: &[&str]) {
    for line in lines {
        let id = home.quick(line);
        home.tick(&id, true);
    }
    home.core
        .finish_shopping(SPACE.to_owned(), home.shopping.clone(), ROSA.to_owned())
        .unwrap();
}

fn suggest(home: &Home, prefix: &str, limit: u32) -> Vec<String> {
    home.core
        .suggestions(
            SPACE.to_owned(),
            home.shopping.clone(),
            prefix.to_owned(),
            limit,
        )
        .unwrap()
}

#[test]
fn what_was_bought_is_suggested_most_often_first_then_the_latest() {
    let home = Home::new();
    assert!(suggest(&home, "", 10).is_empty());
    buy(&home, &["Milch", "Mandarinen", "Butter", "Bio-Vollmilch"]);
    buy(&home, &["Milch", "Mandarinen"]);
    buy(&home, &["Milch"]);
    assert_eq!(
        suggest(&home, "", 10),
        ["Milch", "Mandarinen", "Bio-Vollmilch", "Butter"]
    );
    assert_eq!(suggest(&home, "", 2), ["Milch", "Mandarinen"]);
    assert!(suggest(&home, "", 0).is_empty());
}

#[test]
fn a_prefix_has_to_start_a_word_whatever_the_case() {
    let home = Home::new();
    buy(&home, &["Milch", "Mandarinen", "Bio-Vollmilch", "Käse"]);
    assert_eq!(suggest(&home, "MIL", 10), ["Milch"]);
    assert_eq!(suggest(&home, "vol", 10), ["Bio-Vollmilch"]);
    assert_eq!(suggest(&home, "bio v", 10), ["Bio-Vollmilch"]);
    assert_eq!(suggest(&home, "ma", 10), ["Mandarinen"]);
    assert_eq!(suggest(&home, "kaese", 10), ["Käse"]);
    assert!(suggest(&home, "ilch", 10).is_empty());
    assert!(suggest(&home, "zzz", 10).is_empty());
}

#[test]
fn what_is_open_on_the_list_is_not_suggested() {
    let home = Home::new();
    buy(&home, &["Milch", "Butter"]);
    home.quick("milch");
    assert_eq!(suggest(&home, "", 10), ["Butter"]);
}

#[test]
fn what_was_bought_for_one_list_is_not_suggested_on_another() {
    let home = Home::new();
    let other = home.make_list("Wocheneinkauf", ListKind::Shopping, None);
    buy(&home, &["Milch"]);
    let found = home
        .core
        .suggestions(SPACE.to_owned(), other, String::new(), 10)
        .unwrap();
    assert!(found.is_empty());
}

#[test]
fn finishing_removes_the_ticked_entries_and_keeps_the_rest() {
    let home = Home::new();
    let milk = home.quick("Milch");
    home.quick("Brot");
    home.tick(&milk, true);
    let stocked = home
        .core
        .finish_shopping(SPACE.to_owned(), home.shopping.clone(), ROSA.to_owned())
        .unwrap();
    assert_eq!(stocked, 0);
    assert_eq!(home.names(&home.shopping), ["Brot"]);
    let view = home
        .core
        .list(SPACE.to_owned(), home.shopping.clone())
        .unwrap();
    assert!(view.done.is_empty());
    // One record of history per product, however often and however typed.
    buy(&home, &["milch"]);
    let history: Vec<_> = home
        .core
        .records(SPACE.to_owned())
        .unwrap()
        .into_iter()
        .filter(|record| record.fields_json.contains("\"bought\""))
        .collect();
    assert_eq!(history.len(), 1);
    assert!(history[0].fields_json.contains("\"count\":2"));
}

fn supply(home: &Home, name: &str, unit: &str, quantity: f64, minimum: f64) -> String {
    home.core
        .save_item(
            SPACE.to_owned(),
            ItemDraft {
                photo: String::new(),
                id: String::new(),
                name: name.to_owned(),
                unit: unit.to_owned(),
                quantity,
                minimum,
                best_before: None,
                barcode: String::new(),
                note: String::new(),
                place: None,
            },
            TODAY.to_owned(),
        )
        .unwrap()
}

fn stock_of(home: &Home, item: &str) -> f64 {
    home.core
        .item(SPACE.to_owned(), item.to_owned(), TODAY.to_owned())
        .unwrap()
        .quantity
}

fn add_low(home: &Home, list: &str) -> u32 {
    home.core
        .add_low_stock(
            SPACE.to_owned(),
            list.to_owned(),
            ROSA.to_owned(),
            TODAY.to_owned(),
        )
        .unwrap()
}

#[test]
fn supplies_below_their_minimum_are_added_once_with_what_is_missing() {
    let home = Home::new();
    let flour = supply(&home, "Mehl", "kg", 0.2, 1.0);
    supply(&home, "Salz", "", 3.0, 1.0);
    let nothing_left = supply(&home, "Zucker", "kg", 0.0, 2.0);
    assert_eq!(add_low(&home, &home.shopping), 2);
    let mehl = home.entry(&home.shopping, "Mehl");
    assert_eq!((mehl.quantity, mehl.unit.as_str()), (Some(0.8), "kg"));
    assert_eq!(mehl.item.as_deref(), Some(flour.as_str()));
    assert_eq!(home.entry(&home.shopping, "Zucker").quantity, Some(2.0));
    assert_eq!(
        home.entry(&home.shopping, "Zucker").item,
        Some(nothing_left)
    );
    // Again: they are on the list already.
    assert_eq!(add_low(&home, &home.shopping), 0);
    assert_eq!(home.names(&home.shopping).len(), 2);
}

#[test]
fn a_supply_that_was_typed_in_by_hand_is_not_added_a_second_time() {
    let home = Home::new();
    supply(&home, "Mehl", "kg", 0.0, 1.0);
    home.quick("mehl");
    assert_eq!(add_low(&home, &home.shopping), 0);
}

#[test]
fn what_was_bought_for_a_supply_is_booked_into_the_inventory() {
    let home = Home::new();
    let flour = supply(&home, "Mehl", "kg", 0.2, 1.0);
    let sugar = supply(&home, "Zucker", "kg", 1.0, 2.0);
    let eggs = supply(&home, "Eier", "", 2.0, 6.0);
    let tins = supply(&home, "Dosen", "kg", 1.0, 3.0);
    add_low(&home, &home.shopping);
    for name in ["Mehl", "Zucker", "Eier", "Dosen"] {
        let id = home.entry(&home.shopping, name).id;
        home.tick(&id, true);
    }
    // Zucker was bought as 250 g, which the supply counts as 0.25 kg; the
    // tins in "Dosen", which cannot be told in kilograms, are not booked.
    let mut changed = draft(&home.shopping, "Zucker");
    changed.id = home.entry_id_of_ticked("Zucker");
    changed.quantity = Some(250.0);
    changed.unit = "g".to_owned();
    changed.item = Some(sugar.clone());
    home.save(changed).unwrap();
    let mut tin = draft(&home.shopping, "Dosen");
    tin.id = home.entry_id_of_ticked("Dosen");
    tin.quantity = Some(2.0);
    tin.unit = "Packungen".to_owned();
    tin.item = Some(tins.clone());
    home.save(tin).unwrap();

    let stocked = home
        .core
        .finish_shopping(SPACE.to_owned(), home.shopping.clone(), ROSA.to_owned())
        .unwrap();
    assert_eq!(stocked, 3);
    assert_eq!(stock_of(&home, &flour), 1.0);
    assert_eq!(stock_of(&home, &sugar), 1.25);
    assert_eq!(stock_of(&home, &eggs), 6.0);
    assert_eq!(stock_of(&home, &tins), 1.0);
    assert!(home.names(&home.shopping).is_empty());
}

#[test]
fn an_entry_of_no_quantity_from_a_supply_counts_as_one() {
    let home = Home::new();
    let jam = supply(&home, "Marmelade", "", 0.0, 1.0);
    let mut entry = draft(&home.shopping, "Marmelade");
    entry.item = Some(jam.clone());
    let id = home.save(entry).unwrap();
    home.tick(&id, true);
    let stocked = home
        .core
        .finish_shopping(SPACE.to_owned(), home.shopping.clone(), ROSA.to_owned())
        .unwrap();
    assert_eq!((stocked, stock_of(&home, &jam)), (1, 1.0));
}

#[test]
fn a_packing_list_is_copied_with_everything_open_again() {
    let home = Home::new();
    let list = home.make_list("Zelten", ListKind::Custom, None);
    let mut zelt = draft(&list, "Zelt");
    zelt.note = "das große".to_owned();
    let tent = home.save(zelt).unwrap();
    home.save(draft(&list, "Schlafsack")).unwrap();
    home.tick(&tent, true);
    let copy = home
        .core
        .copy_list(SPACE.to_owned(), list.clone(), "Zelten im Mai".to_owned())
        .unwrap();
    let view = home.core.list(SPACE.to_owned(), copy.clone()).unwrap();
    assert_eq!(view.info.name, "Zelten im Mai");
    assert_eq!(view.info.kind, ListKind::Custom);
    assert_eq!((view.info.open, view.info.done), (2, 0));
    assert_eq!(home.names(&copy), ["Zelt", "Schlafsack"]);
    assert_eq!(home.entry(&copy, "Zelt").note, "das große");
    // The original is as it was.
    assert_eq!(home.core.list(SPACE.to_owned(), list).unwrap().info.done, 1);
    let wishes = home.make_list("Wünsche", ListKind::Wishes, Some(ROSA));
    assert!(
        home.core
            .copy_list(SPACE.to_owned(), wishes, "Kopie".to_owned())
            .is_err()
    );
}

#[test]
fn a_wishlist_is_neither_filled_with_supplies_nor_shopped_for() {
    let home = Home::new();
    let wishes = home.make_list("Wünsche", ListKind::Wishes, Some(ROSA));
    supply(&home, "Mehl", "kg", 0.0, 1.0);
    assert!(
        home.core
            .add_low_stock(
                SPACE.to_owned(),
                wishes.clone(),
                ROSA.to_owned(),
                TODAY.to_owned()
            )
            .is_err()
    );
    assert!(
        home.core
            .finish_shopping(SPACE.to_owned(), wishes, ROSA.to_owned())
            .is_err()
    );
}

#[test]
fn the_same_wish_typed_twice_stays_two_wishes() {
    let home = Home::new();
    let wishes = home.make_list("Wünsche", ListKind::Wishes, Some(ROSA));
    for _ in 0..2 {
        home.core
            .add_quick(
                SPACE.to_owned(),
                wishes.clone(),
                "Buch".to_owned(),
                ROSA.to_owned(),
            )
            .unwrap();
    }
    assert_eq!(home.names(&wishes), ["Buch", "Buch"]);
}

#[test]
fn what_a_recipe_lacks_joins_what_is_on_the_list_already() {
    let home = Home::new();
    let flour = home
        .core
        .save_item(
            SPACE.to_owned(),
            ItemDraft {
                photo: String::new(),
                id: String::new(),
                name: "Mehl".to_owned(),
                unit: "g".to_owned(),
                quantity: 100.0,
                minimum: 0.0,
                best_before: None,
                barcode: String::new(),
                note: String::new(),
                place: None,
            },
            TODAY.to_owned(),
        )
        .unwrap();
    let recipe = home
        .core
        .save_recipe(
            SPACE.to_owned(),
            RecipeDraft {
                photo: String::new(),
                id: String::new(),
                title: "Pfannkuchen".to_owned(),
                note: String::new(),
                servings: 2.0,
                servings_unit: String::new(),
                prep_minutes: 5,
                cook_minutes: 15,
                tags: Vec::new(),
                source: String::new(),
                ingredients: ["200 g Mehl", "300 ml Milch", "1 Prise Salz"]
                    .map(|line| IngredientDraft {
                        id: String::new(),
                        line: line.to_owned(),
                    })
                    .to_vec(),
                steps: vec!["Rühren und backen.".to_owned()],
            },
            ROSA.to_owned(),
        )
        .unwrap();
    home.quick("1 l Milch");
    let needs = vec![Need {
        recipe,
        servings: 4.0,
    }];
    let count = home
        .core
        .add_missing(
            SPACE.to_owned(),
            home.shopping.clone(),
            needs,
            ROSA.to_owned(),
            TODAY.to_owned(),
        )
        .unwrap();
    // Salt is always there; milk adds up with what was written before.
    assert_eq!(count, 2);
    let open = home.open(&home.shopping);
    assert_eq!(open.len(), 2);
    let entry = |name: &str| open.iter().find(|entry| entry.name == name).unwrap();
    assert_eq!(entry("Mehl").quantity, Some(300.0));
    assert_eq!(entry("Mehl").item.as_deref(), Some(flour.as_str()));
    assert_eq!(
        (entry("Milch").quantity, entry("Milch").unit.as_str()),
        (Some(1.6), "l")
    );
}
