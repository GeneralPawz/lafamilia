//! Contacts, documents and the activity feed on one phone.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{
    ActivityInfo, ActivityKind, AgendaKind, ContactDraft, ContactInfo, Core, CoreError,
    DocumentDraft, DocumentInfo, DocumentState, EntryDraft, IngredientDraft, ListDraft, ListKind,
    PhoneNumber, RecipeDraft, RepeatRule, TaskDraft, contact_groups, document_types,
};

const SPACE: &str = "home";
const TODAY: &str = "2026-12-21";
const BERLIN: &str = "Europe/Berlin";
const ADA: &str = "person-ada";
const BEN: &str = "person-ben";

struct Home {
    _phone: Phone,
    core: Arc<Core>,
}

impl Home {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        Self {
            _phone: phone,
            core,
        }
    }

    fn contacts(&self, query: &str) -> Vec<ContactInfo> {
        self.core
            .contacts(SPACE.to_owned(), query.to_owned())
            .unwrap()
    }

    fn contact(&self, draft: ContactDraft) -> String {
        self.core.save_contact(SPACE.to_owned(), draft).unwrap()
    }

    fn documents(&self) -> Vec<DocumentInfo> {
        self.core
            .documents(SPACE.to_owned(), TODAY.to_owned())
            .unwrap()
    }

    fn document(&self, draft: DocumentDraft) -> String {
        self.core.save_document(SPACE.to_owned(), draft).unwrap()
    }

    fn activity(&self) -> Vec<ActivityInfo> {
        self.core.activity(SPACE.to_owned(), 0, 100).unwrap()
    }
}

fn invalid<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
    match result {
        Err(CoreError::Invalid { reason }) => reason,
        other => panic!("expected an invalid request, got {other:?}"),
    }
}

fn phone(label: &str, number: &str) -> PhoneNumber {
    PhoneNumber {
        label: label.to_owned(),
        number: number.to_owned(),
    }
}

fn contact(name: &str, group: &str, phones: Vec<PhoneNumber>) -> ContactDraft {
    ContactDraft {
        id: String::new(),
        name: name.to_owned(),
        group: group.to_owned(),
        phones,
        email: String::new(),
        address: String::new(),
        note: String::new(),
        about: Vec::new(),
    }
}

fn paper(name: &str, kind: &str, valid_until: &str) -> DocumentDraft {
    DocumentDraft {
        photo: String::new(),
        id: String::new(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        who: Vec::new(),
        number: String::new(),
        valid_until: valid_until.to_owned(),
        remind_days: 60,
        place: String::new(),
        note: String::new(),
    }
}

fn names(contacts: &[ContactInfo]) -> Vec<&str> {
    contacts.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn contacts_and_documents_come_with_their_groups_and_types() {
    assert_eq!(contact_groups()[0], "emergency");
    assert!(contact_groups().contains(&"neighbour".to_owned()));
    assert_eq!(contact_groups().len(), 7);
    assert!(document_types().contains(&"id_card".to_owned()));
    assert_eq!(document_types().len(), 8);
}

#[test]
fn emergency_contacts_come_first_then_the_groups_by_name() {
    let home = Home::new();
    home.contact(contact("Zeller", "doctor", vec![]));
    home.contact(contact("Adler", "doctor", vec![]));
    home.contact(contact("Nachbar Bode", "neighbour", vec![]));
    home.contact(contact("Notruf", "emergency", vec![phone("", "112")]));
    assert_eq!(
        names(&home.contacts("")),
        ["Notruf", "Adler", "Zeller", "Nachbar Bode"]
    );
}

#[test]
fn a_search_finds_words_in_all_texts_and_numbers_by_their_digits() {
    let home = Home::new();
    let mut vet = contact(
        "Dr. Hahn",
        "doctor",
        vec![phone("Praxis", "+49 (3643) 12-34 56")],
    );
    vet.email = "praxis@hahn.example".to_owned();
    vet.address = "Marktstraße 4, Weimar".to_owned();
    vet.note = "Dienstag geschlossen".to_owned();
    home.contact(vet);
    home.contact(contact(
        "Bode",
        "neighbour",
        vec![phone("", "0170 5551234")],
    ));

    assert_eq!(names(&home.contacts("weimar")), ["Dr. Hahn"]);
    assert_eq!(names(&home.contacts("PRAXIS geschlossen")), ["Dr. Hahn"]);
    assert_eq!(names(&home.contacts("hahn.example")), ["Dr. Hahn"]);
    assert_eq!(names(&home.contacts("3643/1234")), ["Dr. Hahn"]);
    assert_eq!(names(&home.contacts("01705551")), ["Bode"]);
    assert_eq!(names(&home.contacts("(0170) 555-12")), ["Bode"]);
    assert!(home.contacts("0171").is_empty());
    assert!(home.contacts("weimar bode").is_empty());
}

#[test]
fn a_number_is_offered_as_written_and_as_dialled() {
    let home = Home::new();
    home.contact(contact(
        "Oma",
        "family",
        vec![phone("Festnetz", "+49 (0)3643 / 12-34")],
    ));
    let oma = &home.contacts("")[0];
    assert_eq!(oma.phones[0].number, "+49 (0)3643 / 12-34");
    assert_eq!(oma.phones[0].dial, "+4903643 1234".replace(' ', ""));
    assert_eq!(oma.phones[0].label, "Festnetz");
}

#[test]
fn a_contact_is_changed_and_deleted() {
    let home = Home::new();
    let mut draft = contact("Kita", "school", vec![phone("", "0364 1")]);
    draft.about = vec![BEN.to_owned(), BEN.to_owned()];
    let id = home.contact(draft);
    assert_eq!(home.contacts("")[0].about, [BEN]);

    let mut again = contact("Kita Sonne", "school", vec![phone("", "0364 1")]);
    again.id = id.clone();
    assert_eq!(home.contact(again), id);
    let found = home.contacts("");
    assert_eq!((found.len(), found[0].name.as_str()), (1, "Kita Sonne"));
    assert!(found[0].about.is_empty());

    let mut ghost = contact("Geist", "other", vec![]);
    ghost.id = "nobody".to_owned();
    invalid(home.core.save_contact(SPACE.to_owned(), ghost));

    home.core
        .delete_contact(SPACE.to_owned(), id.clone())
        .unwrap();
    assert!(home.contacts("").is_empty());
    invalid(home.core.delete_contact(SPACE.to_owned(), id));
}

#[test]
fn a_contact_that_is_not_valid_is_refused_and_nothing_is_written() {
    let home = Home::new();
    let save = |draft| home.core.save_contact(SPACE.to_owned(), draft);
    invalid(save(contact("  ", "doctor", vec![])));
    invalid(save(contact("A", "wizard", vec![])));
    invalid(save(contact("A", "doctor", vec![phone("", "0170 abc")])));
    invalid(save(contact("A", "doctor", vec![phone("", "()-")])));
    invalid(save(contact("A", "doctor", vec![phone("", "12+34")])));
    invalid(save(contact("A", "doctor", vec![phone("", "1"); 7])));
    assert!(save(contact("A", "doctor", vec![phone("", "1"); 6])).is_ok());
    for email in ["nobody", "a@b", "@x.de", "a b@c.de"] {
        let mut draft = contact("B", "doctor", vec![]);
        draft.email = email.to_owned();
        invalid(save(draft));
    }
    assert_eq!(home.contacts("").len(), 1);
}

#[test]
fn documents_are_expired_soon_or_valid_with_the_days_left() {
    let home = Home::new();
    home.document(paper("Reisepass Ada", "passport", "2026-12-01"));
    home.document(paper("Haftpflicht", "insurance", "2027-02-10"));
    home.document(paper("Mietvertrag", "contract", ""));
    home.document(paper("Waschmaschine", "warranty", "2028-01-01"));
    let mut late = paper("Kfz-Schein", "vehicle", "2026-12-21");
    late.remind_days = 0;
    home.document(late);
    let mut later = paper("Zeugnis", "certificate", "2026-12-22");
    later.remind_days = 0;
    home.document(later);

    let state: Vec<_> = home
        .documents()
        .into_iter()
        .map(|d| (d.name, d.state, d.days_left))
        .collect();
    assert_eq!(
        state,
        [
            (
                "Reisepass Ada".to_owned(),
                DocumentState::Expired,
                Some(-20)
            ),
            ("Haftpflicht".to_owned(), DocumentState::Soon, Some(51)),
            ("Kfz-Schein".to_owned(), DocumentState::Soon, Some(0)),
            ("Mietvertrag".to_owned(), DocumentState::Endless, None),
            ("Waschmaschine".to_owned(), DocumentState::Valid, Some(376)),
            ("Zeugnis".to_owned(), DocumentState::Valid, Some(1)),
        ]
    );
}

#[test]
fn a_document_says_where_it_lies() {
    let home = Home::new();
    let room = home
        .core
        .add_room(SPACE.to_owned(), "Büro".to_owned(), 0, "medium".to_owned())
        .unwrap();
    let cupboard = home
        .core
        .add_furniture(SPACE.to_owned(), room.clone(), "cupboard".to_owned())
        .unwrap();
    let folder = home
        .core
        .save_box(SPACE.to_owned(), None, "Ordner".to_owned(), Some(cupboard))
        .unwrap();
    let mut draft = paper("Impfpass", "other", "");
    draft.place = folder.clone();
    draft.who = vec![BEN.to_owned()];
    draft.number = "X-1".to_owned();
    let id = home.document(draft);

    let found = &home.documents()[0];
    assert_eq!(found.place, folder);
    let path: Vec<_> = found.place_path.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(path, ["Büro", "", "Ordner"]);
    assert_eq!(
        (found.who.as_slice(), found.number.as_str()),
        (&[BEN.to_owned()][..], "X-1")
    );

    // The box is deleted: the paper keeps its note of the place, but there
    // is no path to show.
    home.core.delete_box(SPACE.to_owned(), folder).unwrap();
    assert!(home.documents()[0].place_path.is_empty());

    let mut moved = paper("Impfpass", "other", "");
    moved.id = id;
    moved.place = "nowhere".to_owned();
    invalid(home.core.save_document(SPACE.to_owned(), moved));
}

#[test]
fn a_document_that_is_not_valid_is_refused() {
    let home = Home::new();
    let save = |draft| home.core.save_document(SPACE.to_owned(), draft);
    invalid(save(paper("", "passport", "")));
    invalid(save(paper("A", "map", "")));
    invalid(save(paper("A", "passport", "2026-02-30")));
    invalid(save(paper("A", "passport", "morgen")));
    let mut far = paper("A", "passport", "");
    far.remind_days = 366;
    invalid(save(far));
    let mut shy = paper("A", "passport", "");
    shy.who = vec![String::new()];
    invalid(save(shy));
    invalid(
        home.core
            .documents(SPACE.to_owned(), "21.12.2026".to_owned()),
    );
    assert!(home.documents().is_empty());
    invalid(
        home.core
            .delete_document(SPACE.to_owned(), "nobody".to_owned()),
    );
}

#[test]
fn a_document_is_on_the_agenda_on_the_day_it_runs_out() {
    let home = Home::new();
    let mut pass = paper("Reisepass", "passport", "2027-01-10");
    pass.who = vec![BEN.to_owned()];
    let id = home.document(pass);
    home.document(paper("Endlos", "other", ""));

    let agenda = home
        .core
        .agenda(
            SPACE.to_owned(),
            "2026-12-21".to_owned(),
            "2027-01-31".to_owned(),
            TODAY.to_owned(),
            BERLIN.to_owned(),
        )
        .unwrap();
    assert_eq!(agenda.len(), 1);
    assert_eq!(agenda[0].day, "2027-01-10");
    let entry = &agenda[0].entries[0];
    assert_eq!(
        (entry.kind, entry.id.as_str(), entry.title.as_str()),
        (AgendaKind::Document, id.as_str(), "Reisepass")
    );
    assert_eq!(entry.who, [BEN]);
}

#[test]
fn a_document_reminds_at_nine_before_and_on_the_day_it_runs_out() {
    let home = Home::new();
    let mut pass = paper("Reisepass", "passport", "2027-01-10");
    pass.who = vec![BEN.to_owned()];
    pass.remind_days = 30;
    let id = home.document(pass);
    let mut card = paper("Ausweis", "id_card", "2026-12-24");
    card.remind_days = 0;
    let card_id = home.document(card);

    // 2026-12-01 is day 20788 since 1970; Berlin is an hour ahead of UTC.
    let day = |n: i64| (20_788 + n) * 86_400_000;
    let nine = |n: i64| day(n) + 8 * 3_600_000;
    let ask = |person: &str| -> Vec<(String, i64)> {
        home.core
            .reminders(
                SPACE.to_owned(),
                person.to_owned(),
                day(0),
                day(60),
                BERLIN.to_owned(),
            )
            .unwrap()
            .into_iter()
            .map(|r| (r.key, r.at_ms))
            .collect()
    };
    // 2027-01-10 is day 40 of the range, the 11th of December day 10.
    assert_eq!(
        ask(BEN),
        [
            (format!("document:{id}:2027-01-10:30"), nine(10)),
            (format!("document:{card_id}:2026-12-24:0"), nine(23)),
            (format!("document:{id}:2027-01-10:0"), nine(40)),
        ]
    );
    // The passport is Ben's; the identity card is everybody's.
    assert_eq!(
        ask(ADA),
        [(format!("document:{card_id}:2026-12-24:0"), nine(23))]
    );
    // Not before the range, not after it.
    let none = home
        .core
        .reminders(
            SPACE.to_owned(),
            BEN.to_owned(),
            nine(11),
            nine(23),
            BERLIN.to_owned(),
        )
        .unwrap();
    assert!(none.is_empty());
}

fn task(name: &str) -> TaskDraft {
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
        points: 1,
        check: false,
        steps: Vec::new(),
    }
}

fn entry(list: &str, name: &str) -> EntryDraft {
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
        by: ADA.to_owned(),
    }
}

fn kinds(feed: &[ActivityInfo]) -> Vec<ActivityKind> {
    feed.iter().map(|a| a.kind).collect()
}

#[test]
fn nothing_has_happened_in_an_empty_home() {
    assert!(Home::new().activity().is_empty());
}

#[test]
fn activity_reads_who_did_what_from_the_records() {
    let home = Home::new();
    let core = &home.core;
    let space = || SPACE.to_owned();
    let people = || ADA.to_owned();

    let sweep = core
        .save_task(space(), task("Fegen"), TODAY.to_owned())
        .unwrap();
    core.complete_task(space(), sweep, BEN.to_owned(), TODAY.to_owned())
        .unwrap();
    core.pay_out(space(), BEN.to_owned(), 5, "Taschengeld".to_owned())
        .unwrap();
    let meter = core
        .save_meter(
            space(),
            None,
            "Strom".to_owned(),
            "kWh".to_owned(),
            String::new(),
        )
        .unwrap();
    core.add_reading(space(), meter, 100.0).unwrap();
    let boiler = core
        .save_maintenance(space(), None, "Kessel".to_owned(), String::new(), None, 365)
        .unwrap();
    core.maintenance_done(space(), boiler).unwrap();
    let pizza = core
        .save_recipe(
            space(),
            RecipeDraft {
                photo: String::new(),
                id: String::new(),
                title: "Pizza".to_owned(),
                note: String::new(),
                servings: 4.0,
                servings_unit: String::new(),
                prep_minutes: 10,
                cook_minutes: 20,
                tags: Vec::new(),
                source: String::new(),
                ingredients: vec![IngredientDraft {
                    id: String::new(),
                    line: "500 g Mehl".to_owned(),
                }],
                steps: vec!["Backen".to_owned()],
            },
            people(),
        )
        .unwrap();
    core.cook(
        space(),
        pizza,
        4.0,
        BEN.to_owned(),
        TODAY.to_owned(),
        None,
        Vec::new(),
    )
    .unwrap();

    let shopping = core.shopping_list(space(), "Einkauf".to_owned()).unwrap();
    for name in ["Milch", "Eier", "Brot"] {
        let id = core.save_entry(space(), entry(&shopping, name)).unwrap();
        core.tick_entry(space(), id, ADA.to_owned(), true).unwrap();
    }
    core.save_entry(space(), entry(&shopping, "Käse")).unwrap();

    // A wish that was granted stays a surprise.
    let wishes = core
        .save_list(
            space(),
            ListDraft {
                id: String::new(),
                name: "Wünsche".to_owned(),
                kind: ListKind::Wishes,
                owner: Some(BEN.to_owned()),
                icon: String::new(),
            },
        )
        .unwrap();
    let wish = core.save_entry(space(), entry(&wishes, "Fahrrad")).unwrap();
    core.tick_entry(space(), wish, ADA.to_owned(), true)
        .unwrap();

    let feed = home.activity();
    let mut seen: Vec<_> = feed
        .iter()
        .map(|a| {
            (
                format!("{:?}", a.kind),
                a.person.as_str(),
                a.title.as_str(),
                a.count,
            )
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("Bought".to_owned(), ADA, "Brot", 3),
            ("Cooked".to_owned(), BEN, "Pizza", 1),
            ("Maintenance".to_owned(), "", "Kessel", 1),
            ("Payout".to_owned(), BEN, "Taschengeld", 1),
            ("Reading".to_owned(), "", "Strom", 1),
            ("RecipeAdded".to_owned(), ADA, "Pizza", 1),
            ("TaskDone".to_owned(), BEN, "Fegen", 1),
        ]
    );
    assert!(feed.windows(2).all(|w| w[0].at >= w[1].at));
}

#[test]
fn a_confirmed_chore_shows_who_confirmed_it_and_a_refused_one_not_at_all() {
    let home = Home::new();
    let core = &home.core;
    let space = || SPACE.to_owned();
    let mut checked = task("Zimmer");
    checked.check = true;
    let id = core
        .save_task(space(), checked.clone(), TODAY.to_owned())
        .unwrap();
    core.complete_task(space(), id, BEN.to_owned(), TODAY.to_owned())
        .unwrap();
    assert_eq!(kinds(&home.activity()), [ActivityKind::TaskDone]);

    let waiting = core.to_check(space()).unwrap();
    core.check_task(space(), waiting[0].done.clone(), ADA.to_owned(), true)
        .unwrap();
    let feed = home.activity();
    assert_eq!(feed.len(), 2);
    let confirmed = feed
        .iter()
        .find(|a| a.kind == ActivityKind::ChoreConfirmed)
        .unwrap();
    assert_eq!(
        (confirmed.person.as_str(), confirmed.title.as_str()),
        (ADA, "Zimmer")
    );

    let other = core.save_task(space(), checked, TODAY.to_owned()).unwrap();
    core.complete_task(space(), other, BEN.to_owned(), TODAY.to_owned())
        .unwrap();
    let waiting = core.to_check(space()).unwrap();
    core.check_task(space(), waiting[0].done.clone(), ADA.to_owned(), false)
        .unwrap();
    assert_eq!(home.activity().len(), 2);
}

#[test]
fn the_feed_is_cut_at_since_and_limit() {
    let home = Home::new();
    let core = &home.core;
    core.pay_out(SPACE.to_owned(), ADA.to_owned(), 1, "Eins".to_owned())
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    core.pay_out(SPACE.to_owned(), ADA.to_owned(), 2, "Zwei".to_owned())
        .unwrap();
    let both = home.activity();
    assert_eq!(both[0].title, "Zwei");
    assert_eq!(both[1].title, "Eins");

    let one = core.activity(SPACE.to_owned(), 0, 1).unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].title, "Zwei");

    let since = core.activity(SPACE.to_owned(), both[0].at, 10).unwrap();
    assert_eq!(since.len(), 1);
    assert!(
        core.activity(SPACE.to_owned(), both[0].at + 1, 10)
            .unwrap()
            .is_empty()
    );

    invalid(core.activity(SPACE.to_owned(), 0, 0));
    invalid(core.activity(SPACE.to_owned(), 0, 501));
}

#[test]
fn a_document_carries_a_photo_of_the_paper() {
    let home = Home::new();
    let photo = "b".repeat(64);
    let id = home.document(DocumentDraft {
        photo: photo.clone(),
        ..paper("Reisepass", "passport", "2030-05-01")
    });
    assert_eq!(home.documents()[0].photo, photo);

    // An edit that still carries the name keeps it; an empty one removes it.
    home.document(DocumentDraft {
        id: id.clone(),
        photo: photo.clone(),
        ..paper("Reisepass Ada", "passport", "2030-05-01")
    });
    assert_eq!(home.documents()[0].photo, photo);
    home.document(DocumentDraft {
        id,
        ..paper("Reisepass Ada", "passport", "2030-05-01")
    });
    assert_eq!(home.documents()[0].photo, "");

    invalid(home.core.save_document(
        SPACE.to_owned(),
        DocumentDraft {
            photo: "x".to_owned(),
            ..paper("Pass", "passport", "2030-05-01")
        },
    ));
}
