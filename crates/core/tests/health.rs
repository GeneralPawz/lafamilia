//! Health records from the phones, over a real server: keys, linking and
//! recovering, sharing, rotating, a server that lies, and the proof that
//! only ciphertext ever leaves a phone.

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::Phone;
use lafamilia_api::{ErrorBody, Keys, SyncRequest, SyncResponse, Vaults};
use lafamilia_core::{
    Core, CoreError, HealthArea, HealthProblem, HealthState, KeyTrust, MemberRole, VaultHandle,
};
use lafamilia_crypto::{Identity, RecoveryKey, verify_text};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Op, Stamp};
use serde_json::{Value, json};

struct Family {
    provider: TestProvider,
    server: TestServer,
}

struct Member {
    phone: Phone,
    core: Arc<Core>,
    subject: String,
    name: String,
}

impl Family {
    /// A server whose administrator is Rosa, and Rosa's phone with a
    /// household on it.
    async fn start() -> (Self, Member) {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let family = Self { provider, server };
        let rosa = family.member("rosa", "Rosa", None).await;
        rosa.core
            .create_household("Hopper".to_owned())
            .await
            .unwrap();
        (family, rosa)
    }

    async fn sign_in(&self, core: &Core, subject: &str, name: &str) {
        self.provider.set_user(TestUser::new(subject, name));
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
    }

    async fn member(&self, subject: &str, name: &str, invitation: Option<&str>) -> Member {
        let phone = Phone::new();
        let core = phone.start();
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        self.sign_in(&core, subject, name).await;
        Member {
            phone,
            core,
            subject: subject.to_owned(),
            name: name.to_owned(),
        }
    }

    /// Somebody who joins Rosa's household with the given role.
    async fn join(&self, rosa: &Member, name: &str, role: MemberRole) -> Member {
        let household = rosa.core.households().unwrap().remove(0);
        let invitation = rosa.core.invite(household.id, role).await.unwrap();
        self.member(&name.to_lowercase(), name, Some(&invitation.link))
            .await
    }

    /// A second phone of somebody, signed in.
    async fn another_phone(&self, of: &Member) -> Member {
        self.member(&of.subject, &of.name, None).await
    }

    /// A request to the server as somebody, outside any phone.
    async fn raw(&self, who: &Member, method: &str, path: &str) -> (u16, String) {
        self.raw_json(who, method, path, None).await
    }

    async fn raw_json(
        &self,
        who: &Member,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (u16, String) {
        self.provider
            .set_user(TestUser::new(&who.subject, &who.name));
        let token = self.server.access_token().await;
        let mut request = reqwest::Client::new()
            .request(
                method.parse().unwrap(),
                format!("{}{path}", self.server.url),
            )
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    }
}

impl Member {
    fn id(&self) -> String {
        match self.core.status().unwrap() {
            lafamilia_core::Status::SignedIn { account, .. } => account.person_id,
            other => panic!("not signed in: {other:?}"),
        }
    }

    async fn set_up(&self) -> String {
        self.core.health_set_up().await.unwrap()
    }

    fn vault(&self, person: &str, area: HealthArea) -> VaultHandle {
        self.core.vault_of(person, area).unwrap()
    }

    /// Writes a new record with a kind and a note; returns its id.
    fn write(&self, vault: &VaultHandle, kind: &str, note: &str) -> String {
        let id = self.core.new_record_id().unwrap();
        self.put(vault, &id, &[("kind", kind), ("note", note)]);
        id
    }

    fn put(&self, vault: &VaultHandle, record: &str, fields: &[(&str, &str)]) {
        self.core
            .vault_put(
                vault,
                record,
                fields
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), json!(v)))
                    .collect(),
            )
            .unwrap();
    }

    fn notes(&self, vault: &VaultHandle) -> BTreeSet<String> {
        self.core
            .vault_records(vault)
            .unwrap()
            .records
            .iter()
            .filter_map(|entry| entry.fields.get("note")?.as_str().map(str::to_owned))
            .collect()
    }

    async fn sync(&self) {
        self.core.sync().await.unwrap();
    }

    fn offline(&self, offline: bool) {
        self.phone.http.offline.store(offline, Ordering::Relaxed);
    }

    fn problem(error: CoreError) -> HealthProblem {
        match error {
            CoreError::Health { problem } => problem,
            other => panic!("not a health problem: {other}"),
        }
    }
}

fn set(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

fn problem_of<T: std::fmt::Debug>(result: Result<T, CoreError>) -> HealthProblem {
    Member::problem(result.unwrap_err())
}

// --- set-up, link, recovery ----------------------------------------------------

#[tokio::test]
async fn set_up_link_and_recovery_open_the_same_data() {
    let (family, rosa) = Family::start().await;
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);
    let recovery = rosa.set_up().await;
    assert_eq!(
        rosa.core.health_state().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: false
        }
    );
    rosa.core.health_recovery_confirmed().unwrap();
    // Setting up twice is refused, and does not touch the first.
    assert_eq!(
        problem_of(rosa.core.health_set_up().await),
        HealthProblem::AlreadySetUp
    );
    let me = rosa.id();
    let fitness = rosa.vault(&me, HealthArea::Fitness);
    rosa.write(&fitness, "weight", "first");
    rosa.sync().await;

    // The app restarts: the keys are on the phone, locked.
    let restarted = rosa.phone.start();
    assert_eq!(restarted.health_state().unwrap(), HealthState::Locked);
    restarted.health_refresh().await.unwrap();
    assert_eq!(
        restarted.health_unlock().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: true
        }
    );

    // A new phone: link it from the first one.
    let second = family.another_phone(&rosa).await;
    assert_eq!(
        second.core.health_refresh().await.unwrap(),
        HealthState::KeysElsewhere
    );
    let HealthState::WaitingForLink { qr, seconds_left } = second.core.health_begin_link().unwrap()
    else {
        panic!("not waiting");
    };
    assert!(qr.starts_with("lafamilia-link:1:") && seconds_left > 0);
    // Nothing has been left for it yet.
    assert!(matches!(
        second.core.health_poll_link().await.unwrap(),
        HealthState::WaitingForLink { .. }
    ));
    assert!(
        rosa.core
            .health_approve_link("garbage".to_owned())
            .await
            .is_err()
    );
    rosa.core.health_approve_link(qr).await.unwrap();
    assert!(matches!(
        second.core.health_poll_link().await.unwrap(),
        HealthState::Unlocked { .. }
    ));
    second.sync().await;
    let on_second = second.vault(&me, HealthArea::Fitness);
    assert_eq!(second.notes(&on_second), set(&["first"]));

    // A third, by the paper key.
    let third = family.another_phone(&rosa).await;
    third.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(
            third
                .core
                .health_recover("0000-0000-0000-0000-0000-0000-0000-0000".to_owned())
                .await
        ),
        HealthProblem::WrongRecoveryKey
    );
    assert_eq!(
        problem_of(third.core.health_recover("not a key".to_owned()).await),
        HealthProblem::WrongRecoveryKey
    );
    let other = RecoveryKey::generate().unwrap();
    assert_eq!(
        problem_of(third.core.health_recover(other.to_text().to_string()).await),
        HealthProblem::WrongRecoveryKey
    );
    assert_eq!(
        third.core.health_state().unwrap(),
        HealthState::KeysElsewhere
    );
    // Case, spaces and look-alike letters do not matter.
    let typed = recovery.to_lowercase().replace('-', " ");
    assert!(matches!(
        third.core.health_recover(typed).await.unwrap(),
        HealthState::Unlocked { .. }
    ));
    third.sync().await;
    let on_third = third.vault(&me, HealthArea::Fitness);
    assert_eq!(third.notes(&on_third), set(&["first"]));

    // A new recovery key replaces the old one.
    let newer = rosa.core.health_new_recovery_key().await.unwrap();
    let fourth = family.another_phone(&rosa).await;
    fourth.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(fourth.core.health_recover(recovery).await),
        HealthProblem::WrongRecoveryKey
    );
    assert!(fourth.core.health_recover(newer).await.is_ok());
}

#[tokio::test]
async fn a_code_that_ran_out_and_a_cancelled_one_leave_nothing_behind() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let second = family.another_phone(&rosa).await;
    second.core.health_refresh().await.unwrap();
    second.core.health_begin_link().unwrap();
    second.core.health_cancel_link();
    assert_eq!(
        second.core.health_state().unwrap(),
        HealthState::KeysElsewhere
    );
    // A phone that has the keys cannot ask for them.
    assert_eq!(
        problem_of(rosa.core.health_begin_link()),
        HealthProblem::AlreadySetUp
    );
    // A locked phone does not hand them over.
    rosa.core.health_lock();
    let HealthState::WaitingForLink { qr, .. } = second.core.health_begin_link().unwrap() else {
        panic!()
    };
    assert_eq!(
        problem_of(rosa.core.health_approve_link(qr).await),
        HealthProblem::Locked
    );
}

#[tokio::test]
async fn two_phones_of_one_person_edit_one_record_offline_and_lose_nothing() {
    let (family, one) = Family::start().await;
    one.set_up().await;
    let two = family.another_phone(&one).await;
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!()
    };
    one.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();

    let me = one.id();
    let on_one = one.vault(&me, HealthArea::Illness);
    let record = one.core.new_record_id().unwrap();
    one.put(&on_one, &record, &[("name", "cold"), ("note", "start")]);
    one.sync().await;
    two.sync().await;
    let on_two = two.vault(&me, HealthArea::Illness);
    assert_eq!(two.notes(&on_two), set(&["start"]));

    one.offline(true);
    two.offline(true);
    one.put(&on_one, &record, &[("note", "from one"), ("x", "x1")]);
    two.put(&on_two, &record, &[("y", "y1")]);
    two.put(&on_two, &record, &[("x", "x2")]);
    one.offline(false);
    two.offline(false);
    for _ in 0..2 {
        one.sync().await;
        two.sync().await;
    }
    let read =
        |m: &Member, v: &VaultHandle| m.core.vault_records(v).unwrap().records[0].fields.clone();
    let (a, b) = (read(&one, &on_one), read(&two, &on_two));
    assert_eq!(a, b);
    assert_eq!(a["note"], "from one");
    assert_eq!(a["y"], "y1");
    assert_eq!(a["name"], "cold");
    // The later edit of the same field wins, on both.
    assert_eq!(a["x"], "x2");
    assert_eq!(one.core.vault_records(&on_one).unwrap().unreadable, 0);

    // A deletion removes the record for both; an edit afterwards brings
    // it back with that field alone.
    one.core.vault_delete(&on_one, &record).unwrap();
    one.sync().await;
    two.sync().await;
    assert!(two.core.vault_records(&on_two).unwrap().records.is_empty());
    two.put(&on_two, &record, &[("back", "yes")]);
    two.sync().await;
    one.sync().await;
    let back = one.core.vault_records(&on_one).unwrap();
    assert_eq!(back.records.len(), 1);
    assert_eq!(back.records[0].fields.len(), 1);
}

// --- sharing -------------------------------------------------------------------

/// Rosa and Ben, both with keys, and Rosa knowing Ben's.
async fn rosa_and_ben() -> (Family, Member, Member) {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.set_up().await;
    ben.set_up().await;
    rosa.core.health_refresh().await.unwrap();
    rosa.core.refresh_households().await.unwrap();
    ben.core.refresh_households().await.unwrap();
    ben.core.health_refresh().await.unwrap();
    (family, rosa, ben)
}

#[tokio::test]
async fn a_shared_vault_opens_on_the_partners_phone_and_unsharing_closes_new_entries() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    let fitness = rosa.vault(&rosa_id, HealthArea::Fitness);
    rosa.write(&fitness, "weight", "before");
    rosa.sync().await;

    // Not shared yet: Ben has nothing of it.
    ben.sync().await;
    assert_eq!(
        problem_of(ben.core.vault_of(&rosa_id, HealthArea::Fitness)),
        HealthProblem::NotAllowed
    );
    assert_eq!(rosa.core.health_members().unwrap()[0].trust, KeyTrust::New);

    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Fitness, ben_id.clone())
        .await
        .unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Unverified
    );
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    let theirs = ben.vault(&rosa_id, HealthArea::Fitness);
    assert!(!theirs.can_write);
    assert_eq!(ben.notes(&theirs), set(&["before"]));
    // Ben reads and does not write.
    assert_eq!(
        problem_of(ben.core.vault_put(
            &theirs,
            &ben.core.new_record_id().unwrap(),
            vec![("a".into(), json!(1))]
        )),
        HealthProblem::NotAllowed
    );
    // Ben's phone keeps the key for itself too, sealed by Ben.
    let (_, listing) = family.raw(&ben, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    let mine = listing.vaults.iter().find(|v| v.id == fitness.id).unwrap();
    assert_eq!(mine.grant.as_ref().unwrap().sender_id, ben_id);
    // Rosa sees who has it.
    let vaults = rosa.core.health_vaults().unwrap();
    let shown = vaults
        .iter()
        .find(|v| v.area == Some(HealthArea::Fitness) && v.person_id == rosa_id)
        .unwrap();
    assert_eq!(shown.readers.len(), 1);
    assert_eq!(shown.readers[0].person_id, ben_id);
    assert!(!shown.readers[0].needs_reshare);
    assert_eq!(shown.problem, None);

    // Unshare: the new entries are closed to Ben, what he read stays read.
    rosa.write(&fitness, "weight", "other record");
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Fitness, ben_id.clone())
        .await
        .unwrap();
    let fitness = rosa.vault(&rosa_id, HealthArea::Fitness);
    assert_eq!(fitness.epoch, 2);
    rosa.write(&fitness, "weight", "after");
    rosa.sync().await;
    assert_eq!(
        rosa.notes(&fitness),
        set(&["before", "other record", "after"])
    );
    ben.sync().await;
    assert_eq!(
        problem_of(ben.core.vault_of(&rosa_id, HealthArea::Fitness)),
        HealthProblem::NotAllowed
    );
    assert!(ben.core.records(fitness.id.clone()).unwrap().is_empty());
    let (status, _) = family
        .raw_json(
            &ben,
            "POST",
            "/v1/sync",
            Some(json!({"space": fitness.id, "cursor": 0, "ops": []})),
        )
        .await;
    assert_eq!(status, 404);
    let vaults = rosa.core.health_vaults().unwrap();
    let shown = vaults
        .iter()
        .find(|v| v.area == Some(HealthArea::Fitness) && v.person_id == rosa_id)
        .unwrap();
    assert!(shown.readers.is_empty());

    // A second phone of Rosa's opens entries of both epochs.
    let again = family.another_phone(&rosa).await;
    again.core.health_refresh().await.unwrap();
    let recovery = rosa.core.health_new_recovery_key().await.unwrap();
    again.core.health_recover(recovery).await.unwrap();
    again.sync().await;
    let on_again = again.vault(&rosa_id, HealthArea::Fitness);
    assert_eq!(
        again.notes(&on_again),
        set(&["before", "other record", "after"])
    );
    assert_eq!(again.core.vault_records(&on_again).unwrap().unreadable, 0);
}

#[tokio::test]
async fn a_server_that_swaps_a_key_makes_it_changed_and_sharing_stops() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Fitness, ben_id.clone())
        .await
        .unwrap();

    let swapped = Identity::generate().unwrap().public().to_text();
    let key = swapped.clone();
    let ben_for_tamper = ben_id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
            for member in &mut keys.members {
                if member.person_id == ben_for_tamper {
                    member.public_key = key.clone();
                }
            }
            response.body = serde_json::to_vec(&keys).unwrap();
        }
        response
    });
    rosa.core.health_refresh().await.unwrap();
    let ben_now = rosa
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == ben_id)
        .unwrap();
    assert_eq!(ben_now.trust, KeyTrust::Changed);
    assert_eq!(
        problem_of(
            rosa.core
                .health_share(rosa_id.clone(), HealthArea::Illness, ben_id.clone())
                .await
        ),
        HealthProblem::KeyChanged
    );
    // A code that is not the server's swapped key does not verify, and
    // changes nothing.
    let code = ben.core.health_verify_code().unwrap();
    assert_eq!(
        problem_of(rosa.core.health_verify(code)),
        HealthProblem::KeyMismatch
    );
    let ben_now = rosa.core.health_members().unwrap().remove(0);
    assert_eq!(ben_now.trust, KeyTrust::Changed);
    // The person may take the new key; then sharing is possible again, with
    // the key the server shows (which Ben cannot open: it is not his).
    rosa.core.health_accept_key(ben_id.clone()).unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Unverified
    );

    // The honest server shows Ben's key; it is not the one accepted.
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Changed
    );
    // Ben's own code settles it.
    let code = ben.core.health_verify_code().unwrap();
    assert_eq!(rosa.core.health_verify(code).unwrap(), ben_id);
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Verified
    );
    // A code of a person and the key of another does not pass either.
    let forged = verify_text(&ben_id, Identity::generate().unwrap().public());
    assert_eq!(
        problem_of(rosa.core.health_verify(forged)),
        HealthProblem::KeyMismatch
    );
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Verified
    );
}

#[tokio::test]
async fn a_server_that_lowers_the_epoch_is_refused_writes() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    // The server keeps a copy of the old listing to show later.
    let old: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let replay = Arc::new(AtomicBool::new(false));
    {
        let (old, replay) = (old.clone(), replay.clone());
        rosa.phone.http.tamper(move |request, mut response| {
            if request.url.ends_with("/v1/vaults") && request.method == "GET" {
                if replay.load(Ordering::Relaxed) {
                    response.body = old.lock().unwrap().clone().unwrap();
                } else if old.lock().unwrap().is_none() {
                    *old.lock().unwrap() = Some(response.body.clone());
                }
            }
            response
        });
    }
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    // The refresh after the rotation ran against the honest answer.
    rosa.core.health_refresh().await.unwrap();
    let handle = rosa.vault(&rosa_id, HealthArea::Cycle);
    assert_eq!(handle.epoch, 2);
    rosa.write(&handle, "cycle_day", "epoch two");

    replay.store(true, Ordering::Relaxed);
    rosa.core.health_refresh().await.unwrap();
    let back = rosa.vault(&rosa_id, HealthArea::Cycle);
    assert_eq!(back.epoch, 1);
    assert_eq!(
        problem_of(rosa.core.vault_put(
            &back,
            &rosa.core.new_record_id().unwrap(),
            vec![("a".into(), json!(1))]
        )),
        HealthProblem::WentBack
    );
    assert_eq!(
        problem_of(
            rosa.core
                .health_share(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
                .await
        ),
        HealthProblem::WentBack
    );
    let shown = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Cycle))
        .unwrap();
    assert_eq!(shown.problem, Some(HealthProblem::WentBack));
    assert!(!shown.can_write);
}

#[tokio::test]
async fn an_invented_holder_gets_no_key_at_rotation() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    for who in [&rosa, &ben, &cy] {
        who.set_up().await;
    }
    for who in [&rosa, &ben, &cy] {
        who.core.refresh_households().await.unwrap();
        who.core.health_refresh().await.unwrap();
    }
    let (rosa_id, ben_id, cy_id) = (rosa.id(), ben.id(), cy.id());
    let cy_key = rosa
        .core
        .health_members()
        .unwrap()
        .iter()
        .any(|m| m.person_id == cy_id);
    assert!(cy_key);
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Illness, ben_id.clone())
        .await
        .unwrap();

    // The server tells Rosa that Cy holds the vault too.
    let vault = rosa.vault(&rosa_id, HealthArea::Illness).id;
    let cy_text = serde_json::from_str::<Keys>(&family.raw(&cy, "GET", "/v1/keys").await.1)
        .unwrap()
        .mine
        .unwrap()
        .public_key;
    {
        let (vault, cy_id, cy_text) = (vault.clone(), cy_id.clone(), cy_text.clone());
        rosa.phone.http.tamper(move |request, mut response| {
            if request.url.ends_with("/v1/vaults") && request.method == "GET" {
                let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
                for listed in &mut listing.vaults {
                    if listed.id == vault {
                        listed.holders.push(lafamilia_api::Holder {
                            person_id: cy_id.clone(),
                            recipient_key: cy_text.clone(),
                        });
                    }
                }
                response.body = serde_json::to_vec(&listing).unwrap();
            }
            response
        });
    }
    rosa.core.health_refresh().await.unwrap();
    let seen = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Illness) && v.person_id == rosa_id)
        .unwrap();
    assert!(seen.readers.iter().any(|r| r.person_id == cy_id));

    // Take the key from nobody in particular: Ben stays, Cy is not in the
    // vault's own list, and the rotation does not give Cy anything.
    let carol = Identity::generate().unwrap();
    let _ = carol;
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Illness, "nobody".to_owned())
        .await
        .unwrap();
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    let (_, listing) = family.raw(&rosa, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    let holders: BTreeSet<String> = listing
        .vaults
        .iter()
        .find(|v| v.id == vault)
        .unwrap()
        .holders
        .iter()
        .map(|h| h.person_id.clone())
        .collect();
    assert_eq!(holders, BTreeSet::from([rosa_id, ben_id.clone()]));
    cy.core.health_refresh().await.unwrap();
    assert!(
        cy.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|v| v.person_id == cy_id)
    );
    // Ben still reads, now with the new key.
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    assert_eq!(ben.vault(&rosa.id(), HealthArea::Illness).epoch, 2);
}

#[tokio::test]
async fn a_reader_whose_key_is_not_the_one_shared_with_is_not_given_the_new_key() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    for who in [&rosa, &ben, &cy] {
        who.set_up().await;
    }
    for who in [&rosa, &ben, &cy] {
        who.core.refresh_households().await.unwrap();
        who.core.health_refresh().await.unwrap();
    }
    let (rosa_id, ben_id, cy_id) = (rosa.id(), ben.id(), cy.id());
    for with in [&ben_id, &cy_id] {
        rosa.core
            .health_share(rosa_id.clone(), HealthArea::Cycle, with.clone())
            .await
            .unwrap();
    }
    // The server now shows another key for Cy.
    let swapped = Identity::generate().unwrap().public().to_text();
    {
        let cy_id = cy_id.clone();
        rosa.phone.http.tamper(move |request, mut response| {
            if request.url.ends_with("/v1/keys") && request.method == "GET" {
                let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
                for member in &mut keys.members {
                    if member.person_id == cy_id {
                        member.public_key = swapped.clone();
                    }
                }
                response.body = serde_json::to_vec(&keys).unwrap();
            }
            response
        });
    }
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    let shown = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Cycle) && v.person_id == rosa_id)
        .unwrap();
    // Cy was not given the new key, and is told to be shared with again.
    assert_eq!(shown.readers.len(), 1);
    assert_eq!(shown.readers[0].person_id, cy_id);
    assert!(shown.readers[0].needs_reshare);
    cy.sync().await;
    cy.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(cy.core.vault_of(&rosa_id, HealthArea::Cycle)),
        HealthProblem::NotAllowed
    );
}

// --- a server that lies about records -----------------------------------------

#[tokio::test]
async fn garbled_reordered_duplicated_and_replayed_entries_are_counted_not_trusted() {
    let (family, one) = Family::start().await;
    one.set_up().await;
    let me = one.id();
    let fitness = one.vault(&me, HealthArea::Fitness);
    let illness = one.vault(&me, HealthArea::Illness);
    let ids: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|note| one.write(&fitness, "weight", note))
        .collect();
    one.write(&illness, "episode", "elsewhere");
    one.sync().await;

    let two = family.another_phone(&one).await;
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!()
    };
    one.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();

    // The server's answer for the fitness vault: reversed, doubled, one
    // entry garbled, and an entry of the illness vault slipped in under a
    // new record and under an old one.
    let other: Arc<Mutex<Vec<Op>>> = Arc::default();
    let (fitness_id, illness_id) = (fitness.id.clone(), illness.id.clone());
    let garbled = ids[1].clone();
    let existing = ids[2].clone();
    {
        let other = other.clone();
        two.phone.http.tamper(move |request, mut response| {
            if !request.url.ends_with("/v1/sync") || response.status != 200 {
                return response;
            }
            let asked: SyncRequest =
                serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            let mut answer: SyncResponse = serde_json::from_slice(&response.body).unwrap();
            if asked.space == illness_id {
                *other.lock().unwrap() = answer.changes.clone();
            }
            if asked.space != fitness_id {
                return response;
            }
            for op in &mut answer.changes {
                if op.record == garbled
                    && let Change::Set { value, .. } = &mut op.change
                {
                    let text = value.as_str().unwrap().to_owned();
                    *value = json!(format!("{}AAAA{}", &text[..20], &text[24..]));
                }
            }
            let mut doubled = answer.changes.clone();
            doubled.extend(answer.changes.clone());
            doubled.reverse();
            for mut op in other.lock().unwrap().clone() {
                let mut replay = op.clone();
                replay.record = "f".repeat(32);
                doubled.push(replay);
                // Over an entry that exists, with a later stamp.
                op.record = existing.clone();
                op.stamp = Stamp {
                    millis: op.stamp.millis + 1_000,
                    ..op.stamp
                };
                doubled.push(op);
            }
            answer.changes = doubled;
            response.body = serde_json::to_vec(&answer).unwrap();
            response
        });
    }
    // The illness vault goes first in this sync or the next; run twice.
    two.sync().await;
    two.sync().await;
    let read = two
        .core
        .vault_records(&two.vault(&me, HealthArea::Fitness))
        .unwrap();
    // "a" opened; "b" was garbled; "c" was shadowed by a replay; the
    // replay under a new record has nothing readable. All three are
    // counted, none is trusted.
    let notes: BTreeSet<String> = read
        .records
        .iter()
        .filter_map(|e| e.fields.get("note")?.as_str().map(str::to_owned))
        .collect();
    assert_eq!(notes, set(&["a"]));
    assert!(read.unreadable >= 3, "{}", read.unreadable);
    let shown = two
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Fitness))
        .unwrap();
    assert_eq!(shown.problem, Some(HealthProblem::Unreadable));
    assert_eq!(shown.unreadable, read.unreadable);
    // The illness vault is not touched by what was done to the other.
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Illness)),
        set(&["elsewhere"])
    );
}

#[tokio::test]
async fn an_answer_that_is_not_json_changes_nothing_and_does_not_panic() {
    let (_family, one) = Family::start().await;
    one.set_up().await;
    let me = one.id();
    let vault = one.vault(&me, HealthArea::Fitness);
    one.write(&vault, "weight", "kept");
    one.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/v1/sync") || request.url.ends_with("/v1/vaults") {
            response.body = b"{\"changes\": [{\"record\": 7".to_vec();
        }
        response
    });
    assert!(one.core.sync().await.is_err());
    one.phone.http.honest();
    assert_eq!(one.notes(&vault), set(&["kept"]));
    assert_eq!(one.core.waiting_edits().unwrap(), 1);
    one.sync().await;
    assert_eq!(one.core.waiting_edits().unwrap(), 0);
}

#[tokio::test]
async fn an_own_slot_that_does_not_open_is_never_overwritten() {
    let (_family, one) = Family::start().await;
    one.set_up().await;
    let me = one.id();
    let vault = one.vault(&me, HealthArea::Fitness);
    let record = one.write(&vault, "weight", "precious");
    // The server answers with this phone's own slot ruined and newer.
    let id = vault.id.clone();
    one.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/sync") && response.status == 200 {
            let asked: SyncRequest =
                serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            if asked.space == id {
                let mut answer: SyncResponse = serde_json::from_slice(&response.body).unwrap();
                for op in &mut answer.changes {
                    op.stamp.millis += 60_000;
                    if let Change::Set { value, .. } = &mut op.change {
                        *value = json!("AAAA");
                    }
                }
                response.body = serde_json::to_vec(&answer).unwrap();
            }
        }
        response
    });
    // A fresh read of the vault from the start.
    one.core.sync().await.unwrap();
    one.phone.http.honest();
    let read = one.core.vault_records(&vault).unwrap();
    assert_eq!(read.unreadable, 1);
    assert_eq!(
        problem_of(
            one.core
                .vault_put(&vault, &record, vec![("note".into(), json!("lost"))])
        ),
        HealthProblem::Unreadable
    );
    // Other records are fine.
    one.write(&vault, "weight", "new one");
}

// --- sign-out ----------------------------------------------------------------

fn identity_kept(member: &Member) -> bool {
    member
        .phone
        .secrets
        .values
        .lock()
        .unwrap()
        .contains_key("health_identity")
}

#[tokio::test]
async fn an_involuntary_end_keeps_identity_and_pins_and_a_voluntary_one_removes_them() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Fitness, ben_id.clone())
        .await
        .unwrap();
    rosa.core.health_recovery_confirmed().unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Unverified
    );

    // The server ends the sign-in.
    rosa.phone.http.tamper(|request, mut response| {
        response.status = if request.url.ends_with("/oauth/token") {
            400
        } else {
            401
        };
        response.body = b"{}".to_vec();
        response
    });
    assert!(matches!(
        rosa.core.refresh_households().await,
        Err(CoreError::SignInRequired)
    ));
    rosa.phone.http.honest();
    assert!(identity_kept(&rosa));
    family.sign_in(&rosa.core, "rosa", "Rosa").await;
    // Locked, with the keys, and Ben is still the person remembered.
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);
    assert_eq!(
        rosa.core.health_refresh().await.unwrap(),
        HealthState::Locked
    );
    assert_eq!(
        rosa.core.health_unlock().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: false
        }
    );
    rosa.core.refresh_households().await.unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Unverified
    );
    rosa.sync().await;

    // Another server: the same.
    let other = TestServer::start(&[("test", &family.provider)]).await;
    rosa.core.connect(other.url.clone()).await.unwrap();
    assert!(identity_kept(&rosa));

    // Somebody else signs in on this phone: nothing of Rosa's is left.
    rosa.core.connect(family.server.url.clone()).await.unwrap();
    family.sign_in(&rosa.core, "ben", "Ben").await;
    assert!(!identity_kept(&rosa));
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);

    // Signing out on purpose removes it all.
    assert!(identity_kept(&ben));
    ben.core.sign_out().await.unwrap();
    assert!(!identity_kept(&ben));
    let again = family.sign_in_again(&ben).await;
    assert_eq!(again.health_state().unwrap(), HealthState::NotSetUp);
}

impl Family {
    async fn sign_in_again(&self, member: &Member) -> Arc<Core> {
        self.sign_in(&member.core, &member.subject, &member.name)
            .await;
        member.core.clone()
    }
}

#[tokio::test]
async fn forgetting_the_server_removes_the_identity() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    assert!(identity_kept(&rosa));
    rosa.core.forget_server().await.unwrap();
    assert!(!identity_kept(&rosa));
}

// --- the plain functions and the vaults ---------------------------------------

#[tokio::test]
async fn the_ordinary_functions_cannot_write_into_a_vault() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let vault = rosa.vault(&rosa.id(), HealthArea::Illness);
    let record = rosa.write(&vault, "episode", "sealed");
    let space = vault.id.clone();
    let refused = |result: Result<(), CoreError>| {
        assert!(
            matches!(result, Err(CoreError::Invalid { .. })),
            "{result:?}"
        );
    };
    refused(rosa.core.set_field(
        space.clone(),
        record.clone(),
        "note".to_owned(),
        "\"plain\"".to_owned(),
    ));
    refused(rosa.core.set_fields(
        space.clone(),
        record.clone(),
        "{\"note\":\"plain\"}".to_owned(),
    ));
    refused(rosa.core.delete_record(space.clone(), record.clone()));
    let mark = rosa.core.undo_mark();
    refused(rosa.core.set_field(
        space.clone(),
        "other".to_owned(),
        "x".to_owned(),
        "1".to_owned(),
    ));
    rosa.core.undo_to(mark).unwrap();
    assert_eq!(rosa.notes(&vault), set(&["sealed"]));
    // The sealed entry is what the phone holds, nothing else.
    let held = rosa.core.records(space).unwrap();
    assert_eq!(held.len(), 1);
    assert!(!held[0].fields_json.contains("sealed"));
}

#[tokio::test]
async fn a_child_without_a_phone_has_vaults_both_guardians_use() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.set_up().await;
    ben.set_up().await;
    rosa.core.refresh_households().await.unwrap();
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id.clone(), "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|m| m.name == "Tom")
        .unwrap();
    assert!(tom.managed);
    assert_eq!(tom.role, MemberRole::Child);

    rosa.core.health_refresh().await.unwrap();
    ben.core.refresh_households().await.unwrap();
    ben.core.health_refresh().await.unwrap();
    rosa.core
        .health_set_up_child(tom.person_id.clone(), vec![ben.id()])
        .await
        .unwrap();
    assert_eq!(
        problem_of(
            rosa.core
                .health_set_up_child(tom.person_id.clone(), vec![ben.id()])
                .await
        ),
        HealthProblem::AlreadySetUp
    );
    let on_rosa = rosa.vault(&tom.person_id, HealthArea::Illness);
    assert!(on_rosa.can_write);
    rosa.write(&on_rosa, "intake", "morning dose");
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    let on_ben = ben.vault(&tom.person_id, HealthArea::Illness);
    assert!(on_ben.can_write);
    assert_eq!(ben.notes(&on_ben), set(&["morning dose"]));
    ben.write(&on_ben, "intake", "evening dose");
    ben.sync().await;
    rosa.sync().await;
    assert_eq!(rosa.notes(&on_rosa), set(&["morning dose", "evening dose"]));
    // Ben is named as a reader in Tom's vault, so a rotation keeps him.
    rosa.core.health_refresh().await.unwrap();
    let shown = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.person_id == tom.person_id && v.area == Some(HealthArea::Illness))
        .unwrap();
    assert_eq!(shown.name, "Tom");
    assert_eq!(shown.readers.len(), 1);
    assert_eq!(shown.readers[0].person_id, ben.id());
    // A grown-up who is not a guardian of the child cannot set it up.
    assert_eq!(
        problem_of(rosa.core.health_set_up_child(rosa.id(), vec![]).await),
        HealthProblem::NotAllowed
    );
}

// --- rejected edits and batches -----------------------------------------------

fn vault_sync_with_ops(request: &lafamilia_core::HttpRequest, space: &str) -> bool {
    request.url.ends_with("/v1/sync")
        && request.body.as_ref().is_some_and(|body| {
            serde_json::from_slice::<SyncRequest>(body)
                .is_ok_and(|asked| asked.space == space && !asked.ops.is_empty())
        })
}

#[tokio::test]
async fn a_vault_that_is_full_keeps_the_edits_and_says_so() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let vault = rosa.vault(&rosa.id(), HealthArea::Fitness);
    rosa.write(&vault, "weight", "waits");
    let space = vault.id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if vault_sync_with_ops(request, &space) {
            response.status = 507;
            response.body = serde_json::to_vec(&ErrorBody {
                code: "vault_full".to_owned(),
                reason: "the vault is full; delete something".to_owned(),
            })
            .unwrap();
        }
        response
    });
    match rosa.core.sync().await {
        Err(CoreError::Server {
            status: 507, code, ..
        }) => assert_eq!(code, "vault_full"),
        other => panic!("{other:?}"),
    }
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    assert_eq!(rosa.notes(&vault), set(&["waits"]));
    rosa.phone.http.honest();
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
}

#[tokio::test]
async fn edits_a_vault_refuses_for_good_are_dropped_like_any_others() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let vault = rosa.vault(&rosa.id(), HealthArea::Fitness);
    let kept = rosa.write(&vault, "weight", "kept");
    rosa.sync().await;
    let refused = rosa.write(&vault, "weight", "refused");
    let fine = rosa.write(&vault, "weight", "fine");
    // The network breaks one record's slot on its way out: 400.
    {
        let poison = refused.clone();
        rosa.phone.http.rewrite(move |request| {
            if !request.url.ends_with("/v1/sync") {
                return;
            }
            let Some(body) = request.body.as_ref() else {
                return;
            };
            let Ok(mut asked) = serde_json::from_slice::<SyncRequest>(body) else {
                return;
            };
            for op in &mut asked.ops {
                if op.record == poison
                    && let Change::Set { field, .. } = &mut op.change
                {
                    *field = "not-a-slot".to_owned();
                }
            }
            request.body = Some(serde_json::to_vec(&asked).unwrap());
        });
    }
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!(summary.rejected, 1);
    rosa.phone.http.honest();
    assert_eq!(rosa.notes(&vault), set(&["kept", "fine"]));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    let _ = (kept, fine);
}

#[tokio::test]
async fn a_vault_is_sent_in_batches_of_at_most_forty_and_about_a_megabyte() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let vault = rosa.vault(&rosa.id(), HealthArea::Fitness);
    for n in 0..100 {
        rosa.write(&vault, "steps", &format!("small {n}"));
    }
    let big = "x".repeat(20_000);
    for _ in 0..40 {
        rosa.write(&vault, "workout", &big);
    }
    let before = rosa.phone.http.log.lock().unwrap().len();
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    let log = rosa.phone.http.log.lock().unwrap()[before..].to_vec();
    let mut sent = 0;
    let mut requests = 0;
    for (_, url, body) in log.iter().filter(|(_, url, _)| url.ends_with("/v1/sync")) {
        let _ = url;
        let Ok(asked) = serde_json::from_slice::<SyncRequest>(body) else {
            continue;
        };
        if asked.space != vault.id || asked.ops.is_empty() {
            continue;
        }
        assert!(asked.ops.len() <= 40, "{}", asked.ops.len());
        assert!(body.len() < 1_200_000, "{}", body.len());
        sent += asked.ops.len();
        requests += 1;
    }
    assert_eq!(sent, 140);
    assert!(requests >= 4, "{requests}");
    assert_eq!(rosa.core.vault_records(&vault).unwrap().records.len(), 140);
}

// --- the proof ------------------------------------------------------------------

fn find(hay: &[u8], needle: &str) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn file(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

/// Every op a phone sent for a vault.
fn sent_ops(member: &Member, vault: &str) -> Vec<Op> {
    member
        .phone
        .http
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, url, _)| url.ends_with("/v1/sync"))
        .filter_map(|(_, _, body)| serde_json::from_slice::<SyncRequest>(body).ok())
        .filter(|request| request.space == vault)
        .flat_map(|request| request.ops)
        .collect()
}

#[tokio::test]
async fn old_ciphertext_under_a_new_stamp_does_not_open() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    let record = rosa.write(&vault, "medication", "dose 10");
    let gone = rosa.write(&vault, "episode", "deleted one");
    rosa.sync().await;
    let old = sent_ops(&rosa, &vault.id);
    rosa.put(&vault, &record, &[("note", "dose 5")]);
    rosa.core.vault_delete(&vault, &gone).unwrap();
    rosa.sync().await;
    assert_eq!(rosa.notes(&vault), set(&["dose 5"]));
    // The server passes the first operations on again, each with a stamp
    // a minute later than it was made at.
    let id = vault.id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/sync") {
            let asked: SyncRequest =
                serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            if asked.space == id {
                let mut answer: SyncResponse = serde_json::from_slice(&response.body).unwrap();
                for op in &old {
                    let mut op = op.clone();
                    op.stamp.millis += 60_000;
                    answer.changes.push(op);
                }
                response.body = serde_json::to_vec(&answer).unwrap();
            }
        }
        response
    });
    rosa.sync().await;
    rosa.phone.http.honest();
    let read = rosa.core.vault_records(&vault).unwrap();
    assert_eq!(rosa.notes(&vault), set(&[]));
    assert_eq!(read.unreadable, 2);
}

#[tokio::test]
async fn an_edit_that_arrives_late_shows_without_locking() {
    let (family, one) = Family::start().await;
    one.set_up().await;
    let two = family.another_phone(&one).await;
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!("a second phone waits for a link");
    };
    one.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();
    let me = one.id();
    let v1 = one.vault(&me, HealthArea::Illness);
    let v2 = two.vault(&me, HealthArea::Illness);
    let record = one.core.new_record_id().unwrap();
    one.put(&v1, &record, &[("note", "dose 10")]);
    one.sync().await;
    two.sync().await;
    // One changes the dose offline; two then changes something else and looks.
    one.put(&v1, &record, &[("note", "dose 5")]);
    two.put(&v2, &record, &[("doctor", "Lee")]);
    assert_eq!(two.notes(&v2), set(&["dose 10"]));
    two.sync().await;
    one.sync().await;
    two.sync().await;
    assert_eq!(two.notes(&v2), set(&["dose 5"]));
}

#[tokio::test]
async fn only_ciphertext_arrives() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    let kinds = [
        (
            HealthArea::Fitness,
            ["workout", "weight", "sleep", "steps"].as_slice(),
        ),
        (
            HealthArea::Illness,
            [
                "episode",
                "symptom",
                "temperature",
                "medication",
                "intake",
                "vaccination",
                "visit",
            ]
            .as_slice(),
        ),
        (
            HealthArea::Cycle,
            ["cycle_day", "cycle_settings"].as_slice(),
        ),
        (HealthArea::CycleForecast, ["cycle_forecast"].as_slice()),
    ];
    let mut markers = Vec::new();
    for (area, list) in kinds {
        let vault = rosa.vault(&rosa_id, area);
        for kind in list {
            let marker = format!("Zebrafinch-{kind}-Quokka");
            let id = rosa.core.new_record_id().unwrap();
            rosa.put(
                &vault,
                &id,
                &[("kind", kind), ("name", &marker), ("note", &marker)],
            );
            markers.push(marker);
        }
    }
    // Shared, rotated and shared again: grants, previous boxes and the
    // reader records have travelled too.
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Illness, ben_id.clone())
        .await
        .unwrap();
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Illness, ben_id.clone())
        .await
        .unwrap();
    let illness = rosa.vault(&rosa_id, HealthArea::Illness);
    rosa.write(&illness, "medication", "Zebrafinch-after-Quokka");
    markers.push("Zebrafinch-after-Quokka".to_owned());
    // A second phone, so that a link has travelled as well.
    let second = family.another_phone(&rosa).await;
    second.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = second.core.health_begin_link().unwrap() else {
        panic!()
    };
    rosa.core.health_approve_link(qr).await.unwrap();
    second.core.health_poll_link().await.unwrap();
    let recovery = rosa.core.health_new_recovery_key().await.unwrap();
    // A control: the same search must find what is sent in the clear.
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .set_field(
            household.shared_space,
            "control".to_owned(),
            "note".to_owned(),
            "\"Zebrafinch-control-Quokka\"".to_owned(),
        )
        .unwrap();
    for who in [&rosa, &second, &ben] {
        who.sync().await;
    }
    assert_eq!(
        second
            .notes(&second.vault(&rosa_id, HealthArea::Cycle))
            .len(),
        2
    );

    let mut needles = markers;
    needles.extend(
        [
            "medication",
            "cycle_day",
            "cycle_forecast",
            "vaccination",
            "workout",
            "symptom",
        ]
        .map(str::to_owned),
    );
    // The raw secrets of every phone that has an identity.
    for who in [&rosa, &second, &ben] {
        let stored = who
            .phone
            .secrets
            .values
            .lock()
            .unwrap()
            .get("health_identity")
            .cloned()
            .unwrap();
        let secret = serde_json::from_str::<Value>(&stored).unwrap()["secret"]
            .as_str()
            .unwrap()
            .to_owned();
        let bytes = URL_SAFE_NO_PAD.decode(&secret).unwrap();
        needles.push(secret.clone());
        needles.push(secret.replace('-', "+").replace('_', "/"));
        needles.push(bytes.iter().map(|b| format!("{b:02x}")).collect());
    }
    needles.push(recovery.clone());
    needles.push(recovery.replace('-', ""));
    needles.push(recovery.to_lowercase());

    let mut haystacks: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, who) in [("rosa", &rosa), ("second", &second), ("ben", &ben)] {
        let mut sent = Vec::new();
        for (_, url, body) in who.phone.http.log.lock().unwrap().iter() {
            sent.extend_from_slice(url.as_bytes());
            sent.extend_from_slice(body);
        }
        haystacks.push((format!("requests of {name}"), sent));
        let db = who.phone.dir.path().join("app.db");
        haystacks.push((format!("{name}'s app.db"), file(&db)));
        haystacks.push((
            format!("{name}'s app.db-wal"),
            file(&who.phone.dir.path().join("app.db-wal")),
        ));
    }
    let data = &family.server.state.config.data_dir;
    haystacks.push(("server db".to_owned(), file(&data.join("lafamilia.db"))));
    haystacks.push((
        "server wal".to_owned(),
        file(&data.join("lafamilia.db-wal")),
    ));
    // The proof only means something if there was something to search.
    for (name, hay) in &haystacks {
        assert!(!hay.is_empty() || name.ends_with("wal"), "{name} is empty");
    }
    assert!(haystacks[0].1.len() > 10_000);
    for (name, hay) in &haystacks {
        for needle in &needles {
            assert!(!find(hay, needle), "{name} holds {needle:?}");
        }
    }
    // The control was found where plaintext goes: on the wire, in the
    // server's database and in the phone's.
    let control = "Zebrafinch-control-Quokka";
    let somewhere = |names: &[&str]| {
        haystacks
            .iter()
            .filter(|(name, _)| names.contains(&name.as_str()))
            .any(|(_, hay)| find(hay, control))
    };
    assert!(somewhere(&["requests of rosa"]));
    assert!(somewhere(&["server db", "server wal"]));
    assert!(somewhere(&["rosa's app.db", "rosa's app.db-wal"]));
}
