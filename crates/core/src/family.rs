//! Households, the family's records on this phone, and their exchange with
//! the server.
//!
//! An edit changes the phone's own copy at once and waits in an outbox.
//! [`Core::sync`] sends what waits and takes in what others have done; it
//! may fail or be cut off at any point and is simply run again.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use lafamilia_api::{
    AcceptInvitation, ChangeRole, Household, Households, Invitation, NewHousehold, NewInvitation,
    OpenInvitations, RenameHousehold, Role, SpaceKind, SyncRequest, SyncResponse, family_paths,
    tokens,
};
use lafamilia_sync::Change;
use lafamilia_sync::Op;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::platform::{HttpHeader, HttpRequest};
use crate::{Core, CoreError, parse, refusal};

pub(crate) const KEY_HOUSEHOLDS: &str = "households";
pub(crate) const KEY_PENDING_INVITATION: &str = "pending_invitation";

/// How much goes to the server in one request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Batch {
    /// At most this many operations.
    ops: usize,
    /// And, once there is more than one, at most about this many bytes.
    bytes: usize,
    /// A vault's: what the server refuses for good stays in the outbox (the
    /// edits are ciphertext that cannot be made again), and a full vault is
    /// helped by sending its deletions first.
    sealed: bool,
}

/// As many operations as the server takes in one request.
const BATCH: usize = 500;

/// What a space takes. The server answers 413 above 2 MB, and a sealed entry
/// is up to 44 KB: a vault's batches are cut by size too.
const PLAIN: Batch = Batch {
    ops: BATCH,
    bytes: usize::MAX,
    sealed: false,
};
pub(crate) const SEALED: Batch = Batch {
    ops: 40,
    bytes: 1_000_000,
    sealed: true,
};

/// The server's word for a space or vault that cannot take more.
fn is_full(error: &CoreError) -> bool {
    matches!(error, CoreError::Server { status: 507, .. })
}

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
    /// Somebody without a phone of their own, whom the household's
    /// grown-ups manage.
    pub managed: bool,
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
                managed: m.managed,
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
/// An invitation that can still be used. Its code is not part of it: that
/// was shown once, when the invitation was made.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OpenInvitation {
    /// Names the invitation for [`Core::withdraw_invitation`].
    pub id: String,
    /// The role the person who accepts it gets.
    pub role: MemberRole,
    /// Milliseconds since 1970.
    pub created_ms: i64,
    /// Milliseconds since 1970.
    pub expires_ms: i64,
    pub created_by: String,
    pub created_by_name: String,
}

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
    /// Edits of this phone that the server refused for good (a guest's, or
    /// ones it cannot take); they are gone, and the records show what the
    /// server has.
    pub rejected: u32,
}

/// Answers that say "not this, and asking again will not change it".
fn refuses_for_good(status: u16, code: &str) -> bool {
    matches!(status, 400 | 403 | 413 | 422) && code != CLOCK_AHEAD
}

/// The server's word for an edit from the future. The edit is good, its
/// stamp is not.
const CLOCK_AHEAD: &str = "clock_ahead";

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn is_ahead(error: &CoreError) -> bool {
    matches!(error, CoreError::Server { code, .. } if code == CLOCK_AHEAD)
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

/// An id that is one piece of a path.
fn path_part(text: &str, what: &str) -> Result<(), CoreError> {
    checked_id(text, what)?;
    if text.contains(['/', '?', '#', '%']) {
        return Err(CoreError::Invalid {
            reason: format!("a {what} is not a path"),
        });
    }
    Ok(())
}

pub(crate) fn household_path(household: &str) -> Result<String, CoreError> {
    path_part(household, "household id")?;
    Ok(format!("{}/{household}", family_paths::HOUSEHOLDS))
}

fn member_path(household: &str, person: &str) -> Result<String, CoreError> {
    path_part(person, "person id")?;
    Ok(format!(
        "{}{}/{person}",
        household_path(household)?,
        family_paths::MEMBERS_SUFFIX
    ))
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
        // What the person no longer belongs to is not theirs to keep. Only
        // an answer that came decides this: with none, nothing is removed.
        let before = self
            .local
            .get::<Vec<Household>>(KEY_HOUSEHOLDS)?
            .unwrap_or_default();
        let still: std::collections::HashSet<&str> = answer
            .households
            .iter()
            .flat_map(|household| &household.spaces)
            .map(|space| space.id.as_str())
            .collect();
        for space in before.iter().flat_map(|household| &household.spaces) {
            // A vault's space is not a household's, whatever a server says.
            if !still.contains(space.id.as_str()) && !self.local.is_vault(&space.id) {
                self.local.forget_space(&space.id)?;
            }
        }
        self.local.set(KEY_HOUSEHOLDS, &answer.households)?;
        // A space the person is no longer in takes its photos with it.
        let spaces: Vec<String> = answer
            .households
            .iter()
            .flat_map(|household| household.spaces.iter().map(|space| space.id.clone()))
            .collect();
        self.keep_photos_of(&spaces)?;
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

    /// Gives the household another name. An admin may.
    pub async fn rename_household(
        &self,
        household_id: String,
        name: String,
    ) -> Result<Vec<HouseholdInfo>, CoreError> {
        let path = household_path(&household_id)?;
        let _: Household = self
            .call("POST", &path, Some(&RenameHousehold { name }))
            .await?;
        self.refresh_households().await
    }

    /// Gives a member another role. An admin may; the last admin stays one
    /// (`last_admin`, 409).
    pub async fn set_role(
        &self,
        household_id: String,
        person_id: String,
        role: MemberRole,
    ) -> Result<Vec<HouseholdInfo>, CoreError> {
        let path = member_path(&household_id, &person_id)?;
        let _: Household = self
            .call("POST", &path, Some(&ChangeRole { role: role.into() }))
            .await?;
        self.refresh_households().await
    }

    /// Removes a member. An admin may; the last admin cannot be removed
    /// while others are left (`last_admin`, 409). Somebody who alone keeps a
    /// child's health vaults stays (`vaults_left_behind`, 409), unless an
    /// admin says `leave_vaults`: the vaults are then not deleted, and are
    /// reached again if that person comes back.
    pub async fn remove_member(
        &self,
        household_id: String,
        person_id: String,
        leave_vaults: bool,
    ) -> Result<Vec<HouseholdInfo>, CoreError> {
        let mut path = member_path(&household_id, &person_id)?;
        if leave_vaults {
            path.push_str("?leave_vaults=true");
        }
        self.call_empty("DELETE", &path).await?;
        self.refresh_households().await
    }

    /// Leaves a household. This phone forgets its records, including edits
    /// that were not sent yet. The last admin cannot leave while others are
    /// left (`last_admin`, 409); the last member who leaves closes it.
    pub async fn leave_household(
        &self,
        household_id: String,
    ) -> Result<Vec<HouseholdInfo>, CoreError> {
        let Some(account) = self.local.get::<crate::Account>(crate::KEY_ACCOUNT)? else {
            return Err(CoreError::SignInRequired);
        };
        self.remove_member(household_id, account.person_id, false)
            .await
    }

    /// The invitations of a household that can still be used. An admin sees
    /// them.
    pub async fn invitations(
        &self,
        household_id: String,
    ) -> Result<Vec<OpenInvitation>, CoreError> {
        let path = format!(
            "{}{}",
            household_path(&household_id)?,
            family_paths::INVITATIONS_SUFFIX
        );
        let open: OpenInvitations = self.call("GET", &path, None::<&()>).await?;
        Ok(open
            .invitations
            .into_iter()
            .map(|i| OpenInvitation {
                id: i.id,
                role: i.role.into(),
                created_ms: i.created_ms,
                expires_ms: i.expires_ms,
                created_by: i.created_by,
                created_by_name: i.created_by_name,
            })
            .collect())
    }

    /// Takes an invitation back: its code stops working. An admin may.
    pub async fn withdraw_invitation(
        &self,
        household_id: String,
        invitation_id: String,
    ) -> Result<(), CoreError> {
        path_part(&invitation_id, "invitation id")?;
        let path = format!(
            "{}{}/{invitation_id}",
            household_path(&household_id)?,
            family_paths::INVITATIONS_SUFFIX
        );
        self.call_empty("DELETE", &path).await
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

    /// Sets several fields of a record at once; `fields_json` is a JSON
    /// object.
    pub fn set_fields(
        &self,
        space: String,
        record: String,
        fields_json: String,
    ) -> Result<(), CoreError> {
        checked_id(&record, "record id")?;
        let fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&fields_json)
            .map_err(|_| CoreError::Invalid {
                reason: "the fields are not a JSON object".to_owned(),
            })?;
        let mut changes = Vec::with_capacity(fields.len());
        for (field, value) in fields {
            checked_id(&field, "field name")?;
            changes.push(Change::Set { field, value });
        }
        self.local.edit_all(&space, &record, changes, now_millis())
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

    /// The request that opens the server's stream of "something changed"
    /// events (`GET /v1/live`, Server-Sent Events), with an access token
    /// that is good for a while, renewed if need be. The platform only
    /// opens it, keeps it open, reads its events and calls [`Core::sync`]
    /// on each (and after every reconnect, for what was missed meanwhile).
    /// When the stream ends, ask for a new request: the token it carried
    /// has run out by then.
    pub async fn live_request(&self) -> Result<HttpRequest, CoreError> {
        let url = format!("{}{}", self.server()?.url, family_paths::LIVE);
        let token = self.access_token(None).await?;
        let header = |name: &str, value: String| HttpHeader {
            name: name.to_owned(),
            value,
        };
        Ok(HttpRequest {
            method: "GET".to_owned(),
            url,
            headers: vec![
                header("Accept", "text/event-stream".to_owned()),
                header("Cache-Control", "no-store".to_owned()),
                header(
                    "User-Agent",
                    format!("{}/{}", self.config.client_id, self.config.app_version),
                ),
                header("Authorization", format!("Bearer {token}")),
            ],
            body: None,
        })
    }

    /// Sends what waits and takes in what others have done, for every
    /// space the person belongs to.
    pub async fn sync(&self) -> Result<SyncSummary, CoreError> {
        let _one_at_a_time = self.syncing.lock().await;
        self.renamed
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let mut summary = SyncSummary {
            sent: 0,
            received: 0,
            rejected: 0,
        };
        // An error in one space does not keep the others from being tried;
        // the first one is returned at the end. Without a network or a
        // sign-in nothing else would get through, so those stop it.
        let mut first = None;
        let mut stopped = false;
        'households: for household in self.refresh_households().await? {
            for space in std::iter::once(household.shared_space).chain(household.personal_space) {
                // Records of a vault are sealed: only `sync_vaults` takes them.
                if self.local.is_vault(&space) {
                    continue;
                }
                if let Err(error) = self.sync_plain(&space, &mut summary).await {
                    stopped =
                        matches!(error, CoreError::Offline { .. } | CoreError::SignInRequired);
                    first.get_or_insert(error);
                    if stopped {
                        break 'households;
                    }
                }
            }
        }
        if !stopped && let Err(error) = self.sync_vaults(&mut summary).await {
            first.get_or_insert(error);
        }
        first.map_or(Ok(summary), Err)
    }
}

impl Core {
    /// The photos of a space first (nobody may see a record before its
    /// photo), then its records.
    async fn sync_plain(&self, space: &str, summary: &mut SyncSummary) -> Result<(), CoreError> {
        self.upload_photos(space, summary).await?;
        self.sync_space(space, summary, PLAIN).await
    }

    pub(crate) async fn sync_space(
        &self,
        space: &str,
        summary: &mut SyncSummary,
        batch: Batch,
    ) -> Result<(), CoreError> {
        self.local.mend_clock(now_millis())?;
        // Whether the server has been asked for its time already, and
        // whether a full vault has been helped by its deletions.
        let (mut asked, mut freed) = (false, false);
        // Rows up to here are settled: sent, or refused and left waiting.
        let mut after = 0;
        loop {
            let (mut rows, mut last) = self.local.outbox_after(space, after, batch.ops)?;
            // An edit from the future waits, and what was made after it too.
            let latest = self.local.latest_millis(now_millis())?;
            let early = rows.iter().position(|(_, op)| op.stamp.millis > latest);
            // More waits than goes now: cut by count, or by size.
            let mut more_waits = rows.len() >= batch.ops;
            if batch.bytes < usize::MAX {
                let mut size = 0usize;
                let cut = rows.iter().enumerate().position(|(i, (_, op))| {
                    size = size.saturating_add(serde_json::to_vec(op).map_or(0, |b| b.len()));
                    i > 0 && size > batch.bytes
                });
                if let Some(cut) = cut {
                    rows.truncate(cut);
                    last = rows.last().map_or(0, |(n, _)| *n);
                    more_waits = true;
                }
            }
            let early = early.filter(|early| *early <= rows.len());
            if early.is_some() && batch.sealed {
                // A sealed record stamped in the future cannot be mended (the
                // stamp is inside what is sealed): it waits, and so do the
                // other edits of that record. Those of other records go on;
                // where the look at the outbox ends stays as it is.
                let blocked: HashSet<String> = rows
                    .iter()
                    .filter(|(_, op)| op.stamp.millis > latest)
                    .map(|(_, op)| op.record.clone())
                    .collect();
                rows.retain(|(_, op)| !blocked.contains(&op.record));
            } else if let Some(early) = early {
                rows.truncate(early);
                last = rows.last().map_or(0, |(n, _)| *n);
                more_waits = false;
            }
            let sent = rows.len() as u32;
            let request = SyncRequest {
                space: space.to_owned(),
                cursor: self.local.cursor(space)?,
                ops: rows.iter().map(|(_, op)| op.clone()).collect(),
            };
            match self
                .call::<_, SyncResponse>("POST", family_paths::SYNC, Some(&request))
                .await
            {
                Ok(answer) => {
                    // The server was restored: what was sent is queued again
                    // and every space read afresh, so this answer, which
                    // goes by the old cursor, is not taken.
                    if self.learned(&answer)? {
                        continue;
                    }
                    // The answer repeats this phone's own operations; merging
                    // them again changes nothing, so only what others did is
                    // counted.
                    if batch.sealed {
                        // Rows that were refused earlier stay in the outbox:
                        // only what was sent leaves it.
                        let numbers: Vec<i64> = rows.iter().map(|(n, _)| *n).collect();
                        summary.received += self.local.receive_rows(
                            space,
                            &answer.changes,
                            answer.cursor,
                            &numbers,
                            now_millis(),
                        )?;
                    } else {
                        summary.received += self.local.receive(
                            space,
                            &answer.changes,
                            answer.cursor,
                            last,
                            now_millis(),
                        )?;
                    }
                    after = last.max(after);
                    summary.sent += sent;
                    if !answer.more && !more_waits {
                        return Ok(());
                    }
                }
                // The server refuses the whole request when one operation,
                // or the person's role, is not acceptable. Found out which,
                // or the outbox would be stuck behind it for good.
                Err(CoreError::Server { status, code, .. })
                    if refuses_for_good(status, &code) && !rows.is_empty() =>
                {
                    match self.sort_out(space, rows, summary, batch.sealed).await {
                        Err(error) if is_ahead(&error) && !asked => {
                            asked = true;
                            self.ask_time(space).await?;
                        }
                        other => other?,
                    }
                    after = last.max(after);
                }
                // A full space or vault cannot take more, but it can be
                // emptied and it can be read: deletions go first, and what
                // others did is taken in all the same. The edits stay.
                Err(error) if is_full(&error) => {
                    if !freed {
                        freed = true;
                        if self.send_deletions(space, batch, summary).await? {
                            continue;
                        }
                    }
                    self.take_in_only(space, summary).await?;
                    return Err(error);
                }
                Err(error) if is_ahead(&error) && !asked => {
                    asked = true;
                    self.ask_time(space).await?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Asks the server what time it is, by an exchange that sends nothing,
    /// and puts right what this phone has stamped by a wrong clock.
    async fn ask_time(&self, space: &str) -> Result<(), CoreError> {
        let request = SyncRequest {
            space: space.to_owned(),
            cursor: self.local.cursor(space)?,
            ops: Vec::new(),
        };
        let answer: SyncResponse = self
            .call("POST", family_paths::SYNC, Some(&request))
            .await?;
        self.learned(&answer)?;
        self.local.mend_clock(now_millis())
    }

    /// Takes note of what an answer says of the server: its time, and the
    /// name of its data. True: that name is another one than before, and
    /// the cursors and the outbox have been put right (see
    /// [`Local::note_generation`]); the answer itself is for the old state.
    /// A restore happens once: a server that names its data anew again in the
    /// same sync would keep the phone sending the same for ever, so the
    /// second time ends the sync with an error.
    fn learned(&self, answer: &SyncResponse) -> Result<bool, CoreError> {
        self.local.learn_time(answer.now_ms, now_millis())?;
        let renamed = self.local.note_generation(&answer.generation)?;
        if renamed
            && self
                .renamed
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return Err(CoreError::Server {
                status: 502,
                code: "generation".to_owned(),
                reason: "the server names its data anew again and again".to_owned(),
            });
        }
        Ok(renamed)
    }

    /// Sends the deletions that wait in a full space's outbox, and nothing else.
    /// Whether there were any.
    async fn send_deletions(
        &self,
        space: &str,
        batch: Batch,
        summary: &mut SyncSummary,
    ) -> Result<bool, CoreError> {
        let (rows, _) = self.local.outbox(space, usize::MAX >> 1)?;
        let deletions: Vec<(i64, Op)> = rows
            .into_iter()
            .filter(|(_, op)| matches!(op.change, Change::Delete))
            .collect();
        for chunk in deletions.chunks(batch.ops) {
            let request = SyncRequest {
                space: space.to_owned(),
                cursor: self.local.cursor(space)?,
                ops: chunk.iter().map(|(_, op)| op.clone()).collect(),
            };
            let answer: SyncResponse = self
                .call("POST", family_paths::SYNC, Some(&request))
                .await?;
            if self.learned(&answer)? {
                return Ok(false);
            }
            let numbers: Vec<i64> = chunk.iter().map(|(n, _)| *n).collect();
            summary.received += self.local.receive_rows(
                space,
                &answer.changes,
                answer.cursor,
                &numbers,
                now_millis(),
            )?;
            summary.sent += chunk.len() as u32;
        }
        Ok(!deletions.is_empty())
    }

    /// Takes in what others did in a space, without sending anything.
    pub(crate) async fn take_in_only(
        &self,
        space: &str,
        summary: &mut SyncSummary,
    ) -> Result<(), CoreError> {
        loop {
            let request = SyncRequest {
                space: space.to_owned(),
                cursor: self.local.cursor(space)?,
                ops: Vec::new(),
            };
            let answer: SyncResponse = self
                .call("POST", family_paths::SYNC, Some(&request))
                .await?;
            if self.learned(&answer)? {
                continue;
            }
            summary.received += self.local.receive_rows(
                space,
                &answer.changes,
                answer.cursor,
                &[],
                now_millis(),
            )?;
            if !answer.more {
                return Ok(());
            }
        }
    }

    /// Sends a refused batch in halves until each operation is known to be
    /// taken or refused alone. What is refused is dropped from the outbox
    /// and from the records, which are rebuilt from the server's answer and
    /// what still waits.
    async fn sort_out(
        &self,
        space: &str,
        mut rows: Vec<(i64, Op)>,
        summary: &mut SyncSummary,
        sealed: bool,
    ) -> Result<(), CoreError> {
        let mut refused = Vec::new();
        // Chunks still to try, the next one last.
        let mut pending = Vec::new();
        if rows.len() == 1 {
            refused.push(rows[0].0);
        } else {
            let second = rows.split_off(rows.len() / 2);
            pending.push(second);
            pending.push(rows);
        }
        while let Some(chunk) = pending.pop() {
            let request = SyncRequest {
                space: space.to_owned(),
                cursor: self.local.cursor(space)?,
                ops: chunk.iter().map(|(_, op)| op.clone()).collect(),
            };
            match self
                .call::<_, SyncResponse>("POST", family_paths::SYNC, Some(&request))
                .await
            {
                Ok(answer) => {
                    let numbers: Vec<i64> = chunk.iter().map(|(n, _)| *n).collect();
                    summary.received += self.local.receive_rows(
                        space,
                        &answer.changes,
                        answer.cursor,
                        &numbers,
                        now_millis(),
                    )?;
                    summary.sent += chunk.len() as u32;
                }
                Err(CoreError::Server { status, code, .. }) if refuses_for_good(status, &code) => {
                    if let [(n, _)] = chunk.as_slice() {
                        refused.push(*n);
                    } else {
                        let mut first = chunk;
                        let second = first.split_off(first.len() / 2);
                        pending.push(second);
                        pending.push(first);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        if refused.is_empty() {
            return Ok(());
        }
        if sealed {
            // What is sealed cannot be made again from the server's side.
            // The edits wait; the next sync tries them once more.
            summary.rejected += refused.len() as u32;
            return Ok(());
        }
        // Read the space from its start: what the server holds is the truth
        // the refused edits must give way to.
        let mut everything = Vec::new();
        let mut cursor = 0;
        loop {
            let request = SyncRequest {
                space: space.to_owned(),
                cursor,
                ops: Vec::new(),
            };
            let answer: SyncResponse = self
                .call("POST", family_paths::SYNC, Some(&request))
                .await?;
            everything.extend(answer.changes);
            cursor = answer.cursor;
            if !answer.more {
                break;
            }
        }
        self.local
            .restore(space, &refused, &everything, cursor, now_millis())?;
        summary.rejected += refused.len() as u32;
        Ok(())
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

    /// Like [`Core::call`], for an answer that has no body.
    pub(crate) async fn call_empty(&self, method: &str, path: &str) -> Result<(), CoreError> {
        let url = format!("{}{path}", self.server()?.url);
        let response = self.authorized(method, &url, None).await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(refusal(&response))
        }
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
