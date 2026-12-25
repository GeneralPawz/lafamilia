//! Emergency cards: what somebody who helps has to know at once.
//!
//! The one thing about health that is not sealed (docs/adr/0012). A card is
//! an ordinary record of the household, so that it opens for everybody in the
//! family without a key. It exists only once its person, or a grown-up for a
//! child, has made it, and nothing is ever taken over from the health vaults.

use lafamilia_api::emergency_card_id;
use serde_json::{Value, json};

use crate::folks::{PhoneInfo, PhoneNumber, phone_of, phones, short};
use crate::home::text;
use crate::{Core, CoreError, MemberInfo, MemberRole, Status};

const EMERGENCY: &str = "emergency";
const MAX_CONTACTS: usize = 4;

/// The blood groups; the names are the texts `emergency_blood_<id>`.
const BLOOD: &[&str] = &[
    "o_neg", "o_pos", "a_neg", "a_pos", "b_neg", "b_pos", "ab_neg", "ab_pos",
];

/// What a card says. Every text may be empty, not all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EmergencyCard {
    /// One of [`blood_groups`]; empty: not known.
    pub blood: String,
    pub allergies: String,
    pub conditions: String,
    pub medication: String,
    /// Whom to call; the label is their name.
    pub contacts: Vec<PhoneInfo>,
    pub doctor: String,
    pub note: String,
}

/// A card as somebody entered it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EmergencyDraft {
    pub person: String,
    pub blood: String,
    pub allergies: String,
    pub conditions: String,
    pub medication: String,
    pub contacts: Vec<PhoneNumber>,
    pub doctor: String,
    pub note: String,
}

/// Somebody of the household, with their card if there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EmergencyPerson {
    pub person: String,
    pub name: String,
    /// `None`: the card is not switched on.
    pub card: Option<EmergencyCard>,
    /// Whether the caller may make, change and delete it.
    pub can_edit: bool,
}

/// The blood groups to choose from, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn blood_groups() -> Vec<String> {
    BLOOD.iter().map(|group| (*group).to_owned()).collect()
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn card_of(record: &lafamilia_sync::Record) -> EmergencyCard {
    let get = |field: &str| text(record, field).unwrap_or_default();
    EmergencyCard {
        blood: Some(get("blood"))
            .filter(|group| BLOOD.contains(&group.as_str()))
            .unwrap_or_default(),
        allergies: get("allergies"),
        conditions: get("conditions"),
        medication: get("medication"),
        contacts: phones(record),
        doctor: get("doctor"),
        note: get("note"),
    }
}

/// A card is its person's own. For a child, and for somebody without a phone,
/// the household's grown-ups keep it. A guest changes nothing.
fn may_edit(me: &MemberInfo, whose: &MemberInfo) -> bool {
    let grown_up = matches!(me.role, MemberRole::Admin | MemberRole::Adult);
    if me.person_id == whose.person_id {
        me.role != MemberRole::Guest
    } else {
        grown_up && (whose.role == MemberRole::Child || whose.managed)
    }
}

impl Core {
    /// The members of the household that shares this space, and which of them
    /// the caller is.
    fn emergency_members(&self, space: &str) -> Result<(MemberInfo, Vec<MemberInfo>), CoreError> {
        let Status::SignedIn { account, .. } = self.status()? else {
            return Err(CoreError::SignInRequired);
        };
        let members = self
            .households()?
            .into_iter()
            .find(|household| household.shared_space == space)
            .ok_or_else(|| invalid("a card belongs to a household"))?
            .members;
        let me = members
            .iter()
            .find(|member| member.person_id == account.person_id)
            .cloned()
            .ok_or_else(|| invalid("the person is not in this household"))?;
        Ok((me, members))
    }

    /// Refuses whoever may not change the card, and names its record.
    fn emergency_record(&self, space: &str, person: &str) -> Result<String, CoreError> {
        let (me, members) = self.emergency_members(space)?;
        let whose = members
            .iter()
            .find(|member| member.person_id == person)
            .ok_or_else(|| invalid("there is no such person in the household"))?;
        if !may_edit(&me, whose) {
            return Err(invalid("a card is made by its person, or for a child"));
        }
        Ok(emergency_card_id(person))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Everybody in the household with their emergency card: oneself first,
    /// then by name. It needs no health key and no network.
    pub fn emergency_cards(&self, space: String) -> Result<Vec<EmergencyPerson>, CoreError> {
        let (me, members) = self.emergency_members(&space)?;
        let records = self.of_kind(&space, EMERGENCY)?;
        let mut people: Vec<EmergencyPerson> = members
            .into_iter()
            .map(|member| {
                let id = emergency_card_id(&member.person_id);
                EmergencyPerson {
                    card: records
                        .iter()
                        .find(|(found, _)| *found == id)
                        .map(|(_, record)| card_of(record)),
                    can_edit: may_edit(&me, &member),
                    person: member.person_id,
                    name: member.name,
                }
            })
            .collect();
        people.sort_by_key(|each| {
            (
                each.person != me.person_id,
                each.name.to_lowercase(),
                each.person.clone(),
            )
        });
        Ok(people)
    }

    /// Makes a card, which switches it on, or changes it. `seen` is the card
    /// the person had before them: only what they changed is written, so that
    /// an allergy somebody else added meanwhile stands.
    pub fn save_emergency_card(
        &self,
        space: String,
        draft: EmergencyDraft,
        seen: Option<EmergencyCard>,
    ) -> Result<(), CoreError> {
        let id = self.emergency_record(&space, &draft.person)?;
        if !draft.blood.is_empty() && !BLOOD.contains(&draft.blood.as_str()) {
            return Err(invalid("there is no such blood group"));
        }
        if draft.contacts.len() > MAX_CONTACTS {
            return Err(invalid(&format!("at most {MAX_CONTACTS} people to call")));
        }
        let contacts = draft
            .contacts
            .iter()
            .map(phone_of)
            .collect::<Result<Vec<_>, _>>()?;
        let texts = [
            ("blood", draft.blood),
            ("allergies", short(&draft.allergies, 500, "a text")?),
            ("conditions", short(&draft.conditions, 500, "a text")?),
            ("medication", short(&draft.medication, 500, "a text")?),
            ("doctor", short(&draft.doctor, 200, "a doctor")?),
            ("note", short(&draft.note, 500, "a note")?),
        ];
        if contacts.is_empty() && texts.iter().all(|(_, text)| text.is_empty()) {
            return Err(invalid("a card says something"));
        }
        let numbers = |list: Vec<(&String, &String)>| -> Value {
            list.into_iter()
                .map(|(label, number)| json!({"label": label, "number": number}))
                .collect()
        };
        let phones = contacts.iter().map(|p| (&p.label, &p.number)).collect();
        let mut fields: Vec<(&str, Value)> = vec![("phones", numbers(phones))];
        fields.extend(texts.into_iter().map(|(field, text)| (field, json!(text))));
        if let Ok(record) = self.one(&space, EMERGENCY, &id) {
            let seen = seen.unwrap_or_else(|| card_of(&record));
            let phones = seen.contacts.iter().map(|p| (&p.label, &p.number));
            let before = [
                ("phones", numbers(phones.collect())),
                ("blood", json!(seen.blood)),
                ("allergies", json!(seen.allergies)),
                ("conditions", json!(seen.conditions)),
                ("medication", json!(seen.medication)),
                ("doctor", json!(seen.doctor)),
                ("note", json!(seen.note)),
            ];
            fields.retain(|field| !before.contains(field));
            if fields.is_empty() {
                return Ok(());
            }
        }
        // Always, also on a change: if somebody switched the card off
        // meanwhile, what is written now must be a card that is seen and can
        // be switched off, not a stray text.
        fields.push(("kind", json!(EMERGENCY)));
        self.put(&space, &id, fields)
    }

    /// Switches a card off: it is deleted, and the server erases what it
    /// said. Backups made before still hold it.
    pub fn delete_emergency_card(&self, space: String, person: String) -> Result<(), CoreError> {
        let id = self.emergency_record(&space, &person)?;
        self.one(&space, EMERGENCY, &id)?;
        self.remove(&space, &id)
    }
}
