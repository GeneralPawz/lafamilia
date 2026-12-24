//! Households, the family's records on this phone, and their exchange with
//! the server.
//!
//! An edit changes the phone's own copy at once and waits in an outbox.
//! [`Core::sync`] sends what waits and takes in what others have done; it
//! may fail or be cut off at any point and is simply run again.

use std::time::{SystemTime, UNIX_EPOCH};

use lafamilia_api::{
    AcceptInvitation, Household, Households, Invitation, NewHousehold, NewInvitation, Role,
    SpaceKind, SyncRequest, SyncResponse, family_paths, tokens,
};
use lafamilia_sync::Change;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Core, CoreError, parse, refusal};

pub(crate) const KEY_HOUSEHOLDS: &str = "households";
pub(crate) const KEY_PENDING_INVITATION: &str = "pending_invitation";

/// As many operations as the server takes in one request.
const BATCH: usize = 500;

/// What a member of a household may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MemberRole {
    Admin,
    Adult,
    Teen,
    Child,
    Guest,
}

impl From<Role> for MemberRole {
    fn from(role: Role) -> Self {
        match role {
            Role::Admin => Self::Admin,
            Role::Adult => Self::Adult,
            Role::Teen => Self::Teen,
            Role::Child => Self::Child,
            Role::Guest => Self::Guest,
        }
    }
}

impl From<MemberRole> for Role {
    fn from(role: MemberRole) -> Self {
        match role {
            MemberRole::Admin => Self::Admin,
            MemberRole::Adult => Self::Adult,
            MemberRole::Teen => Self::Teen,
            MemberRole::Child => Self::Child,
            MemberRole::Guest => Self::Guest,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MemberInfo {
    pub person_id: String,
    pub name: String,
    pub role: MemberRole,
}

/// A household the signed-in person belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HouseholdInfo {
    pub id: String,
    pub name: String,
    /// The person's own role.
    pub role: MemberRole,
    pub members: Vec<MemberInfo>,
    /// The space every member shares.
    pub shared_space: String,
    /// The space that is the person's alone.
    pub personal_space: Option<String>,
}

fn info(household: Household) -> Option<HouseholdInfo> {
    let space = |kind| {
        household
            .spaces
            .iter()
            .find(|space| space.kind == kind)
            .map(|space| space.id.clone())
    };
    Some(HouseholdInfo {
        shared_space: space(SpaceKind::Household)?,
        personal_space: space(SpaceKind::Personal),
        id: household.id,
        name: household.name,
        role: household.role.into(),
        members: household
            .members
            .into_iter()
            .map(|m| MemberInfo {
                person_id: m.person_id,
                name: m.name,
                role: m.role.into(),
            })
            .collect(),
    })
}

/// A way into a household for one person.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct InvitationInfo {
    pub code: String,
    /// The code as a link into the server. As a QR code, the invited
    /// person's app connects, signs in and joins in one go.
    pub link: String,
    pub expires_in_seconds: u64,
}

/// A record with the fields that have a value, as a JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RecordView {
    pub id: String,
    pub fields_json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SyncSummary {
    /// Edits of this phone that the server has taken.
    pub sent: u32,
    /// Records that changed here through what others did.
    pub received: u32,
}

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The invitation in a scanned or typed address, if it carries one.
pub(crate) fn invitation_in(address: &str) -> Option<String> {
    let text = address.trim();
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let url = url::Url::parse(&with_scheme).ok()?;
    let code = url
        .query_pairs()
        .find(|(key, _)| key == "invite")
        .map(|(_, value)| value.into_owned())?;
    code.starts_with(tokens::INVITATION).then_some(code)
}

fn checked_id(text: &str, what: &str) -> Result<(), CoreError> {
    if text.is_empty() || text.len() > 64 || text.chars().any(char::is_control) {
        return Err(CoreError::Invalid {
            reason: format!("a {what} has 1 to 64 characters"),
        });
    }
    Ok(())
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The person's households, as last heard from the server.
    pub fn households(&self) -> Result<Vec<HouseholdInfo>, CoreError> {
        let stored = self
            .local
            .get::<Vec<Household>>(KEY_HOUSEHOLDS)?
            .unwrap_or_default();
        Ok(stored.into_iter().filter_map(info).collect())
    }

    /// Asks the server for the person's households.
    pub async fn refresh_households(&self) -> Result<Vec<HouseholdInfo>, CoreError> {
        let answer: Households = self
            .call("GET", family_paths::HOUSEHOLDS, None::<&()>)
            .await?;
        self.local.set(KEY_HOUSEHOLDS, &answer.households)?;
        self.households()
    }

    /// Founds a household. The server's administrator may.
    pub async fn create_household(&self, name: String) -> Result<HouseholdInfo, CoreError> {
        let created: Household = self
            .call(
                "POST",
                family_paths::HOUSEHOLDS,
                Some(&NewHousehold { name }),
            )
            .await?;
        self.refresh_households().await?;
        info(created).ok_or(CoreError::NotLaFamilia)
    }

    /// Makes an invitation into a household. Its admins may.
    pub async fn invite(
        &self,
        household_id: String,
        role: MemberRole,
    ) -> Result<InvitationInfo, CoreError> {
        checked_id(&household_id, "household id")?;
        let path = format!(
            "{}/{household_id}{}",
            family_paths::HOUSEHOLDS,
            family_paths::INVITATIONS_SUFFIX
        );
        let made: Invitation = self
            .call("POST", &path, Some(&NewInvitation { role: role.into() }))
            .await?;
        Ok(InvitationInfo {
            link: format!("{}/connect?invite={}", self.server()?.url, made.code),
            code: made.code,
            expires_in_seconds: made.expires_in,
        })
    }

    /// Joins the household an invitation is for. Takes the code or the
    /// link that carries it.
    pub async fn accept_invitation(
        &self,
        code_or_link: String,
    ) -> Result<HouseholdInfo, CoreError> {
        let code = invitation_in(&code_or_link).unwrap_or_else(|| code_or_link.trim().to_owned());
        let joined: Household = self
            .call(
                "POST",
                family_paths::ACCEPT_INVITATION,
                Some(&AcceptInvitation { code }),
            )
            .await?;
        self.refresh_households().await?;
        info(joined).ok_or(CoreError::NotLaFamilia)
    }

    /// An id for a new record. Random, so that two phones never pick the
    /// same one while apart.
    pub fn new_record_id(&self) -> Result<String, CoreError> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| CoreError::Storage {
            reason: e.to_string(),
        })?;
        Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// Sets one field of a record to a JSON value; `null` empties it. The
    /// change shows at once and reaches the others with the next sync.
    pub fn set_field(
        &self,
        space: String,
        record: String,
        field: String,
        value_json: String,
    ) -> Result<(), CoreError> {
        checked_id(&record, "record id")?;
        checked_id(&field, "field name")?;
        let value = serde_json::from_str(&value_json).map_err(|_| CoreError::Invalid {
            reason: "the value is not JSON".to_owned(),
        })?;
        self.local
            .edit(&space, &record, Change::Set { field, value }, now_millis())
    }

    /// Deletes a record.
    pub fn delete_record(&self, space: String, record: String) -> Result<(), CoreError> {
        checked_id(&record, "record id")?;
        self.local
            .edit(&space, &record, Change::Delete, now_millis())
    }

    /// A moment that [`Core::undo_to`] can go back to. Ask for it before
    /// an action that the person may want to take back.
    pub fn undo_mark(&self) -> u64 {
        self.local.mark()
    }

    /// Takes back every edit made on this phone since `mark`. The others
    /// see it with the next sync. Works while the app runs.
    pub fn undo_to(&self, mark: u64) -> Result<(), CoreError> {
        self.local.undo_to(mark, now_millis())
    }

    /// The records of a space as this phone knows them.
    pub fn records(&self, space: String) -> Result<Vec<RecordView>, CoreError> {
        let records = self.local.records(&space)?;
        Ok(records
            .into_iter()
            .map(|(id, record)| {
                let fields: serde_json::Map<String, serde_json::Value> = record
                    .live()
                    .map(|(name, value)| (name.to_owned(), value.clone()))
                    .collect();
                RecordView {
                    id,
                    fields_json: serde_json::Value::Object(fields).to_string(),
                }
            })
            .collect())
    }

    /// How many edits wait for the server.
    pub fn waiting_edits(&self) -> Result<u32, CoreError> {
        self.local.waiting()
    }

    /// Sends what waits and takes in what others have done, for every
    /// space the person belongs to.
    pub async fn sync(&self) -> Result<SyncSummary, CoreError> {
        let _one_at_a_time = self.syncing.lock().await;
        let mut summary = SyncSummary {
            sent: 0,
            received: 0,
        };
        for household in self.refresh_households().await? {
            for space in std::iter::once(household.shared_space).chain(household.personal_space) {
                self.sync_space(&space, &mut summary).await?;
            }
        }
        Ok(summary)
    }
}

impl Core {
    async fn sync_space(&self, space: &str, summary: &mut SyncSummary) -> Result<(), CoreError> {
        loop {
            let (ops, last) = self.local.outbox(space, BATCH)?;
            let sent = ops.len() as u32;
            let request = SyncRequest {
                space: space.to_owned(),
                cursor: self.local.cursor(space)?,
                ops,
            };
            let answer: SyncResponse = self
                .call("POST", family_paths::SYNC, Some(&request))
                .await?;
            // The answer repeats this phone's own operations; merging them
            // again changes nothing, so only what others did is counted.
            summary.received +=
                self.local
                    .receive(space, &answer.changes, answer.cursor, last, now_millis())?;
            summary.sent += sent;
            if !answer.more && sent < BATCH as u32 {
                return Ok(());
            }
        }
    }

    /// Joins the household of an invitation that came with the server's
    /// address, now that somebody is signed in. The invitation is tried
    /// once: whatever the server says to it, it is not kept.
    pub(crate) async fn use_pending_invitation(&self) {
        let Ok(Some(code)) = self.local.get::<String>(KEY_PENDING_INVITATION) else {
            return;
        };
        match self.accept_invitation(code).await {
            // Without an answer the invitation waits for the next start.
            Err(CoreError::Offline { .. }) => {}
            _ => {
                let _ = self.local.remove(KEY_PENDING_INVITATION);
            }
        }
    }

    pub(crate) async fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, CoreError> {
        let url = format!("{}{path}", self.server()?.url);
        let json = match body {
            Some(body) => Some(serde_json::to_vec(body).map_err(|e| CoreError::Invalid {
                reason: e.to_string(),
            })?),
            None => None,
        };
        let response = self.authorized(method, &url, json.as_deref()).await?;
        if !(200..300).contains(&response.status) {
            return Err(refusal(&response));
        }
        parse(&response).ok_or(CoreError::NotLaFamilia)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitation_is_found_in_a_scanned_link() {
        assert_eq!(
            invitation_in("https://f.example.org/connect?invite=lfi_abc").as_deref(),
            Some("lfi_abc")
        );
        assert_eq!(
            invitation_in("f.example.org/connect?invite=lfi_abc").as_deref(),
            Some("lfi_abc")
        );
        assert_eq!(invitation_in("https://f.example.org/connect"), None);
        assert_eq!(
            invitation_in("https://f.example.org/connect?invite=something-else"),
            None
        );
        assert_eq!(invitation_in("lfi_abc"), None);
    }
}
