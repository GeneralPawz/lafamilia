//! Emergency cards: who may make them, who reads them, and that they are off
//! until then.

mod common;

use common::family::{Family, Member};
use lafamilia_core::{
    CoreError, EmergencyDraft, EmergencyPerson, MemberRole, PhoneNumber, blood_groups,
};

fn space(member: &Member) -> String {
    member.core.households().unwrap().remove(0).shared_space
}

fn draft(person: &str) -> EmergencyDraft {
    EmergencyDraft {
        person: person.to_owned(),
        blood: "o_neg".to_owned(),
        allergies: " Penicillin ".to_owned(),
        conditions: String::new(),
        medication: "Insulin".to_owned(),
        contacts: vec![PhoneNumber {
            label: "Ben".to_owned(),
            number: "0361 555-01".to_owned(),
        }],
        doctor: String::new(),
        note: String::new(),
    }
}

fn save(member: &Member, draft: EmergencyDraft) -> Result<(), CoreError> {
    let seen = of(member, &draft.person).card;
    member.core.save_emergency_card(space(member), draft, seen)
}

fn cards(member: &Member) -> Vec<EmergencyPerson> {
    member.core.emergency_cards(space(member)).unwrap()
}

fn of(member: &Member, person: &str) -> EmergencyPerson {
    cards(member)
        .into_iter()
        .find(|each| each.person == person)
        .unwrap_or_else(|| EmergencyPerson {
            person: person.to_owned(),
            name: String::new(),
            card: None,
            can_edit: false,
        })
}

#[tokio::test]
async fn a_card_is_off_until_its_person_makes_it_and_then_opens_without_a_key() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.refresh().await;
    assert!(cards(&rosa).iter().all(|each| each.card.is_none()));
    assert_eq!(cards(&ben)[0].person, ben.id(), "oneself first");

    save(&rosa, draft(&rosa.id())).unwrap();
    rosa.sync().await;
    ben.sync().await;
    // Ben never set up health, and has no network now.
    ben.offline(true);
    let seen = of(&ben, &rosa.id());
    assert!(!seen.can_edit);
    let card = seen.card.unwrap();
    assert_eq!(
        (card.blood.as_str(), card.allergies.as_str()),
        ("o_neg", "Penicillin")
    );
    assert_eq!(card.contacts[0].dial, "036155501");
    assert_eq!(card.contacts[0].label, "Ben");
    ben.offline(false);

    // Nobody changes or removes another adult's.
    assert!(save(&ben, draft(&rosa.id())).is_err());
    assert!(
        ben.core
            .delete_emergency_card(space(&ben), rosa.id())
            .is_err()
    );

    rosa.core
        .delete_emergency_card(space(&rosa), rosa.id())
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    assert_eq!(of(&ben, &rosa.id()).card, None);
    // Switched on again it is whole.
    save(&rosa, draft(&rosa.id())).unwrap();
    assert_eq!(of(&rosa, &rosa.id()).card, Some(card));
}

#[tokio::test]
async fn grown_ups_keep_the_cards_of_children_and_guests_change_nothing() {
    let (family, rosa) = Family::start().await;
    let kid = family.join(&rosa, "Kim", MemberRole::Child).await;
    let teen = family.join(&rosa, "Tea", MemberRole::Teen).await;
    let guest = family.join(&rosa, "Gus", MemberRole::Guest).await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    for each in [&rosa, &kid, &teen, &guest] {
        each.refresh().await;
    }
    let may = |member: &Member| -> Vec<String> {
        cards(member)
            .into_iter()
            .filter(|each| each.can_edit)
            .map(|each| each.name)
            .collect()
    };
    assert_eq!(may(&rosa), ["Rosa", "Kim", "Tom"]);
    assert_eq!(may(&kid), ["Kim"]);
    assert_eq!(may(&teen), ["Tea"]);
    assert_eq!(may(&guest), Vec::<String>::new());
    save(&rosa, draft(&kid.id())).unwrap();
    assert!(save(&teen, draft(&kid.id())).is_err());
    assert!(save(&guest, draft(&guest.id())).is_err());
}

#[tokio::test]
async fn the_card_of_somebody_who_leaves_goes_with_them() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.refresh().await;
    save(&ben, draft(&ben.id())).unwrap();
    ben.sync().await;
    rosa.sync().await;
    assert!(of(&rosa, &ben.id()).card.is_some());
    let has_card = |member: &Member| {
        let id = format!("emergency-{}", ben.id());
        let records = member.core.records(space(member)).unwrap();
        records.iter().any(|record| record.id == id)
    };
    assert!(has_card(&rosa));
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .remove_member(household, ben.id(), false)
        .await
        .unwrap();
    rosa.sync().await;
    assert!(!has_card(&rosa), "it is gone from the others' phones");
    // What is written next still arrives everywhere.
    save(&rosa, draft(&rosa.id())).unwrap();
    rosa.sync().await;
    rosa.set_up().await;
    let second = family.another_phone(&rosa).await;
    second.refresh().await;
    second.sync().await;
    assert!(of(&second, &rosa.id()).card.is_some());
    assert!(!has_card(&second));
}

#[tokio::test]
async fn a_card_says_something_and_only_what_fits() {
    let (_family, rosa) = Family::start().await;
    let empty = EmergencyDraft {
        blood: String::new(),
        allergies: "  ".to_owned(),
        medication: String::new(),
        contacts: Vec::new(),
        ..draft(&rosa.id())
    };
    assert!(save(&rosa, empty).is_err());
    let odd = EmergencyDraft {
        blood: "green".to_owned(),
        ..draft(&rosa.id())
    };
    assert!(save(&rosa, odd).is_err());
    assert!(save(&rosa, draft("somebody else")).is_err());
    assert_eq!(cards(&rosa)[0].card, None);
    assert_eq!(blood_groups().len(), 8);
}

#[tokio::test]
async fn two_parents_edit_a_childs_card_apart_and_nothing_is_lost_or_left_unseen() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    let kid = family.join(&rosa, "Kim", MemberRole::Child).await;
    rosa.refresh().await;
    ben.refresh().await;
    save(&rosa, draft(&kid.id())).unwrap();
    rosa.sync().await;
    ben.sync().await;

    // Ben has the sheet open while Rosa's new allergy arrives.
    let seen = of(&ben, &kid.id()).card;
    let more = EmergencyDraft {
        allergies: "Penicillin, nuts".to_owned(),
        ..draft(&kid.id())
    };
    save(&rosa, more).unwrap();
    rosa.sync().await;
    ben.sync().await;
    let noted = EmergencyDraft {
        note: "Inhaler".to_owned(),
        ..draft(&kid.id())
    };
    ben.core
        .save_emergency_card(space(&ben), noted.clone(), seen)
        .unwrap();
    let card = of(&ben, &kid.id()).card.unwrap();
    assert_eq!(
        (card.allergies.as_str(), card.note.as_str()),
        ("Penicillin, nuts", "Inhaler")
    );
    ben.sync().await;
    rosa.sync().await;

    // Rosa switches it off; Ben, who has not heard, changes it later.
    rosa.core
        .delete_emergency_card(space(&rosa), kid.id())
        .unwrap();
    rosa.sync().await;
    let later = EmergencyDraft {
        allergies: "Wasps".to_owned(),
        ..noted
    };
    save(&ben, later).unwrap();
    ben.sync().await;
    rosa.sync().await;
    // What he wrote can be seen, and so be switched off again.
    let left = of(&rosa, &kid.id()).card.unwrap();
    assert_eq!(
        (left.allergies.as_str(), left.blood.as_str()),
        ("Wasps", "")
    );
    rosa.core
        .delete_emergency_card(space(&rosa), kid.id())
        .unwrap();
}
