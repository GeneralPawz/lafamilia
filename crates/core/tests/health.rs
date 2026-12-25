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
use lafamilia_api::{
    ErrorBody, Households, Keys, SyncRequest, SyncResponse, Vault, VaultEpoch, Vaults,
};
use lafamilia_core::{
    Core, CoreError, HealthArea, HealthProblem, HealthState, HttpRequest, HttpResponse, KeyTrust,
    MemberRole, Transport, TransportError, VaultHandle,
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
        self.try_sign_in(core, subject, name).await.unwrap();
    }

    async fn try_sign_in(
        &self,
        core: &Core,
        subject: &str,
        name: &str,
    ) -> Result<lafamilia_core::Account, CoreError> {
        self.provider.set_user(TestUser::new(subject, name));
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await
    }

    /// Signs in as somebody else on a phone that holds health records of
    /// another person: refused, nothing changed, until the person agrees.
    async fn sign_in_over(&self, core: &Core, subject: &str, name: &str, whose: &str) {
        let error = self.try_sign_in(core, subject, name).await.unwrap_err();
        assert_eq!(
            error,
            CoreError::HealthOfOther {
                name: whose.to_owned()
            }
        );
        core.allow_health_wipe();
        self.sign_in(core, subject, name).await;
    }

    async fn member(&self, subject: &str, name: &str, invitation: Option<&str>) -> Member {
        self.member_through(subject, name, invitation, |http| http)
            .await
    }

    /// A member whose phone sends through `wrap` of the plain transport.
    async fn member_through(
        &self,
        subject: &str,
        name: &str,
        invitation: Option<&str>,
        wrap: impl FnOnce(Arc<common::Http>) -> Arc<dyn Transport>,
    ) -> Member {
        let phone = Phone::new();
        let core = phone.start_with(wrap(phone.http.clone()));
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

    /// Like `start`, with Rosa's phone sending through `wrap`.
    async fn start_through(
        wrap: impl FnOnce(Arc<common::Http>) -> Arc<dyn Transport>,
    ) -> (Self, Member) {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let family = Self { provider, server };
        let rosa = family.member_through("rosa", "Rosa", None, wrap).await;
        rosa.core
            .create_household("Hopper".to_owned())
            .await
            .unwrap();
        (family, rosa)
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
            recovery_confirmed: false,
            readers_checked: true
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
            recovery_confirmed: true,
            readers_checked: true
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
    // The server lists the vault to Ben with two signed rosters, Rosa's
    // first and the one that gave Ben the key, and Ben's own grant.
    let (_, listing) = family.raw(&ben, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    let mine = listing.vaults.iter().find(|v| v.id == fitness.id).unwrap();
    assert!(mine.grant.is_some());
    assert_eq!(mine.epochs.len(), 2);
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
    assert_eq!(fitness.epoch, 3);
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
    // Only the key that was shown: not another that the server shows by then.
    assert_eq!(
        problem_of(rosa.core.health_accept_key(
            ben_id.clone(),
            Identity::generate().unwrap().public().to_text()
        )),
        HealthProblem::KeyChanged
    );
    assert_eq!(ben_now.key.as_deref(), Some(swapped.as_str()));
    rosa.core
        .health_accept_key(ben_id.clone(), swapped.clone())
        .unwrap();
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
async fn a_server_that_lowers_the_epoch_is_noted_and_writing_goes_on_under_the_newest_key() {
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
    // The refresh after the change ran against the honest answer.
    rosa.core.health_refresh().await.unwrap();
    let handle = rosa.vault(&rosa_id, HealthArea::Cycle);
    assert_eq!(handle.epoch, 3);
    rosa.write(&handle, "cycle_day", "epoch three");
    rosa.sync().await;

    // The server shows the vault as it was, one change back.
    replay.store(true, Ordering::Relaxed);
    rosa.core.health_refresh().await.unwrap();
    let kept = rosa.vault(&rosa_id, HealthArea::Cycle);
    assert_eq!(kept.epoch, 3);
    assert!(kept.can_write);
    let shown = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Cycle))
        .unwrap();
    assert_eq!(shown.problem, Some(HealthProblem::WentBack));
    // Writing goes on, under the newest key, and waits.
    rosa.write(&kept, "cycle_day", "waits");
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    assert_eq!(rosa.notes(&kept), set(&["epoch three", "waits"]));
    // A change is tried against the epoch the server shows, and refused by
    // it: the server is at another epoch than the phone's request builds on.
    assert!(matches!(
        rosa.core
            .health_share(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
            .await,
        Err(CoreError::Server { status: 409, .. })
    ));

    // Honest again: the problem is gone and what waited is sent.
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    let shown = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.area == Some(HealthArea::Cycle))
        .unwrap();
    assert_eq!(shown.problem, None);
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
}

#[tokio::test]
async fn a_vault_nobody_named_gets_no_key_at_an_unshare_and_the_others_keep_theirs() {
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
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Illness, ben_id.clone())
        .await
        .unwrap();

    // Taking the key from somebody the vault does not list still makes a
    // new key: Ben keeps his, Cy gets none.
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Illness, "nobody".to_owned())
        .await
        .unwrap();
    cy.core.health_refresh().await.unwrap();
    assert!(
        cy.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|v| v.person_id == cy.id())
    );
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    assert_eq!(ben.vault(&rosa_id, HealthArea::Illness).epoch, 3);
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
    // An entry that was not sent yet.
    let fitness = rosa.vault(&rosa_id, HealthArea::Fitness);
    rosa.write(&fitness, "weight", "unsent");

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
    // Locked at once, with the keys and what was confirmed, and Ben is still
    // the person remembered.
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::Locked);
    assert_eq!(
        rosa.core.health_refresh().await.unwrap(),
        HealthState::Locked
    );
    assert_eq!(
        rosa.core.health_unlock().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: true,
            readers_checked: true
        }
    );
    // What was not sent is still there, and goes out now.
    let fitness = rosa.vault(&rosa_id, HealthArea::Fitness);
    assert!(rosa.notes(&fitness).contains("unsent"));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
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
    family.sign_in_over(&rosa.core, "ben", "Ben", "Rosa").await;
    assert!(!identity_kept(&rosa));
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);

    // Signing out on purpose removes it all.
    assert!(identity_kept(&ben));
    assert!(matches!(
        ben.core.sign_out().await,
        Err(CoreError::HealthOfOther { .. })
    ));
    assert!(identity_kept(&ben), "not unasked: it may be the only key");
    ben.core.allow_health_wipe();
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
    // Not unasked: it may be the only key there is.
    assert!(matches!(
        rosa.core.forget_server().await,
        Err(CoreError::HealthOfOther { name }) if name == "Rosa"
    ));
    assert!(identity_kept(&rosa));
    rosa.core.allow_health_wipe();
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
async fn edits_a_vault_refuses_stay_and_the_ones_after_them_are_sent() {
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
    // What a vault refuses stays: it is ciphertext that cannot be made
    // again, and it is still readable. Only that edit waits.
    assert_eq!(rosa.notes(&vault), set(&["kept", "refused", "fine"]));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    // The next sync tries it again, and the edits after it were sent.
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!(summary.rejected, 0);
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
        (
            HealthArea::Migraine,
            [
                "migraine_settings",
                "migraine_attack",
                "migraine_medicine",
                "migraine_dose",
            ]
            .as_slice(),
        ),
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

// --- a server that invents who may open a vault -----------------------------------

use lafamilia_crypto::{
    EntryPlace, GrantPlace, PublicKey, Roster, RosterMember, VaultKey, entry_epoch, key_check,
    open_entry, open_grant, roster_digest, seal_grant, seal_previous,
};

/// The identity a phone keeps in its secure store.
fn identity_of(member: &Member) -> Identity {
    let text = member.phone.secrets.values.lock().unwrap()["health_identity"].clone();
    let stored: Value = serde_json::from_str(&text).unwrap();
    let secret = URL_SAFE_NO_PAD
        .decode(stored["secret"].as_str().unwrap())
        .unwrap();
    Identity::from_secret(secret.try_into().unwrap()).unwrap()
}

const FORGED: &str = "abababababababababababababababab";

/// A vault of `subject` that `signer` made up: its first roster names the
/// signer as keeper and `to` as the one given `key`, and the grant is real.
fn forged_vault(
    id: &str,
    subject: &str,
    signer: (&str, &Identity),
    to: (&str, &PublicKey),
    key: &VaultKey,
) -> lafamilia_api::Vault {
    forged_vault_of(id, subject, signer, to, key, 3)
}

/// Like [`forged_vault`], for the area with this code (1 fitness … 5 migraine).
fn forged_vault_of(
    id: &str,
    subject: &str,
    (signer_id, signer): (&str, &Identity),
    (to_id, to): (&str, &PublicKey),
    key: &VaultKey,
    code: u8,
) -> lafamilia_api::Vault {
    let member = |person: &str, key: &PublicKey, manages| RosterMember {
        person: person.to_owned(),
        key: key.to_text(),
        manages,
        given: true,
    };
    let roster = Roster {
        v: 1,
        vault: id.to_owned(),
        subject: subject.to_owned(),
        epoch: 1,
        previous: String::new(),
        key_check: key_check(key, code, id, 1).unwrap(),
        signer: signer_id.to_owned(),
        members: vec![
            member(signer_id, signer.public(), true),
            member(to_id, to, false),
        ],
    };
    let (text, signature) = roster.sign(signer).unwrap();
    let place = GrantPlace {
        vault: id,
        epoch: 1,
        recipient: to_id,
    };
    let grant = seal_grant(key, code, &place, to).unwrap();
    lafamilia_api::Vault {
        id: id.to_owned(),
        person_id: subject.to_owned(),
        epochs: vec![lafamilia_api::VaultEpoch {
            roster: text,
            signature,
            previous: None,
        }],
        grant: Some(URL_SAFE_NO_PAD.encode(grant)),
    }
}

/// The server shows `extra` among the vaults, in place of one of the same id.
fn show_also(member: &Member, extra: lafamilia_api::Vault) {
    member.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.retain(|vault| vault.id != extra.id);
            listing.vaults.push(extra.clone());
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
}

fn shown(member: &Member, area: HealthArea, person: &str) -> lafamilia_core::HealthVault {
    member
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|vault| vault.area == Some(area) && vault.person_id == person)
        .unwrap()
}

/// What the server holds is a key it chose: nothing may be sealed under it,
/// and nothing may go to the vault it made up.
async fn a_listing_with_a_vault_of_the_servers_making(rosa: &Member, signer: (&str, &Identity)) {
    let me = rosa.id();
    let key = VaultKey::from_bytes([0x99; 32]);
    let mine = *identity_of(rosa).public();
    show_also(rosa, forged_vault(FORGED, &me, signer, (&me, &mine), &key));
    rosa.core.sync().await.unwrap();
    // The vault is in the list, and not believed.
    let forged = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|vault| vault.problem == Some(HealthProblem::Untrusted))
        .count();
    assert_eq!(forged, 1);
    let handle = rosa.vault(&me, HealthArea::Cycle);
    assert_ne!(handle.id, FORGED);
    let record = rosa.write(&handle, "cycle_day", "TOP SECRET");
    rosa.core.sync().await.unwrap();
    assert!(sent_ops(rosa, FORGED).is_empty());
    let op = sent_ops(rosa, &handle.id)
        .into_iter()
        .find(|op| op.record == record)
        .unwrap();
    let Change::Set { field, value } = &op.change else {
        panic!("not a slot")
    };
    let bytes = URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap();
    let place = EntryPlace {
        vault: &handle.id,
        record: &record,
        slot: field,
        epoch: entry_epoch(&bytes).unwrap(),
    };
    assert!(open_entry(&key, &place, &bytes).is_err());
    // The honest server shows nothing of it any more.
    rosa.phone.http.honest();
    rosa.core.sync().await.unwrap();
    assert!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|vault| vault.problem.is_none())
    );
    assert_eq!(rosa.notes(&handle), set(&["TOP SECRET"]));
}

#[tokio::test]
async fn an_invented_person_cannot_hand_a_phone_a_key_of_the_servers_choosing() {
    let (_family, rosa, _ben) = rosa_and_ben().await;
    let nobody = Identity::generate().unwrap();
    a_listing_with_a_vault_of_the_servers_making(&rosa, ("nobody-ever-heard-of", &nobody)).await;
}

#[tokio::test]
async fn a_removed_reader_with_the_server_cannot_hand_a_phone_a_key_either() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    rosa.core
        .health_unshare(me, HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let ben_id = ben.id();
    a_listing_with_a_vault_of_the_servers_making(&rosa, (&ben_id, &identity_of(&ben))).await;
}

#[tokio::test]
async fn the_same_trick_right_after_set_up_fails_too() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let nobody = Identity::generate().unwrap();
    a_listing_with_a_vault_of_the_servers_making(&rosa, ("nobody-ever-heard-of", &nobody)).await;
}

#[tokio::test]
async fn a_chain_the_server_makes_up_for_a_vault_the_phone_knows_is_a_step_back() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let handle = rosa.vault(&me, HealthArea::Cycle);
    let nobody = Identity::generate().unwrap();
    let mine = *identity_of(&rosa).public();
    let key = VaultKey::from_bytes([0x99; 32]);
    show_also(
        &rosa,
        forged_vault(&handle.id, &me, ("x", &nobody), (&me, &mine), &key),
    );
    rosa.core.sync().await.unwrap();
    let cycle = shown(&rosa, HealthArea::Cycle, &me);
    assert_eq!(cycle.problem, Some(HealthProblem::WentBack));
    // What the phone had is still what it uses.
    assert_eq!(rosa.vault(&me, HealthArea::Cycle), handle);
}

#[tokio::test]
async fn after_recovery_a_vault_of_mine_that_somebody_else_signed_is_never_writable() {
    let (family, rosa) = Family::start().await;
    let paper = rosa.set_up().await;
    let me = rosa.id();
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    // The server shows this phone, which remembers nothing, one vault of
    // the person's that a stranger signed, and none of the real ones.
    let nobody = Identity::generate().unwrap();
    let mine = *identity_of(&rosa).public();
    let key = VaultKey::from_bytes([0x99; 32]);
    let forged = forged_vault(FORGED, &me, ("x", &nobody), (&me, &mine), &key);
    two.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults = vec![forged.clone()];
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
    two.core.health_recover(paper).await.unwrap();
    // The stranger is nobody the household lists, so even a first contact
    // does not believe the vault: it opens for nobody, and is shown.
    assert_eq!(
        problem_of(two.core.vault_of(&me, HealthArea::Cycle)),
        HealthProblem::NotAllowed
    );
    assert!(
        two.core
            .health_vaults()
            .unwrap()
            .iter()
            .any(|vault| vault.problem == Some(HealthProblem::Untrusted) && !vault.can_write)
    );
}

// --- a server that loses what it had ----------------------------------------------

#[tokio::test]
async fn a_vault_missing_from_one_listing_stays_on_the_phone_and_comes_back_with_the_server() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "sent");
    rosa.sync().await;
    rosa.write(&vault, "episode", "waits");
    let mode = Arc::new(AtomicBool::new(false));
    {
        let mode = mode.clone();
        rosa.phone.http.tamper(move |request, mut response| {
            if request.url.ends_with("/v1/vaults") && request.method == "GET" {
                let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
                if mode.load(Ordering::Relaxed) {
                    // An epoch nobody signed.
                    for vault in &mut listing.vaults {
                        let again = vault.epochs[0].clone();
                        vault.epochs.push(again);
                    }
                } else {
                    listing.vaults.clear();
                }
                response.body = serde_json::to_vec(&listing).unwrap();
            }
            response
        });
    }
    rosa.core.sync().await.unwrap();
    // The copy is kept, readable and writable, and the person is told.
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 2);
    assert_eq!(rosa.notes(&vault), set(&["sent", "waits"]));
    let handle = rosa.vault(&me, HealthArea::Illness);
    assert!(handle.can_write);
    assert_eq!(
        shown(&rosa, HealthArea::Illness, &me).problem,
        Some(HealthProblem::Missing)
    );
    rosa.write(&handle, "episode", "also waits");
    assert_eq!(rosa.core.waiting_edits().unwrap(), 2);

    // An epoch the server makes up changes nothing.
    mode.store(true, Ordering::Relaxed);
    let _ = rosa.core.sync().await;
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 3);
    assert_eq!(rosa.vault(&me, HealthArea::Illness).epoch, 1);
    assert!(rosa.vault(&me, HealthArea::Illness).can_write);
    assert_eq!(rosa.core.waiting_edits().unwrap(), 2);

    // The server has it again: the problem is gone and what waited is sent.
    rosa.phone.http.honest();
    rosa.sync().await;
    assert_eq!(shown(&rosa, HealthArea::Illness, &me).problem, None);
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    assert_eq!(rosa.notes(&vault), set(&["sent", "waits", "also waits"]));
}

#[tokio::test]
async fn a_vault_that_is_only_read_goes_when_the_server_stops_listing_it() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let rosa_id = rosa.id();
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    let fitness = rosa.vault(&rosa_id, HealthArea::Fitness);
    rosa.write(&fitness, "weight", "mine");
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    assert!(!ben.core.records(fitness.id.clone()).unwrap().is_empty());
    ben.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            response.body = serde_json::to_vec(&Vaults { vaults: Vec::new() }).unwrap();
        }
        response
    });
    ben.core.health_refresh().await.unwrap();
    assert!(ben.core.records(fitness.id.clone()).unwrap().is_empty());
    assert_eq!(
        problem_of(ben.core.vault_of(&rosa_id, HealthArea::Fitness)),
        HealthProblem::NotAllowed
    );
    ben.phone.http.honest();
    ben.sync().await;
    assert_eq!(
        ben.notes(&ben.vault(&rosa_id, HealthArea::Fitness)),
        set(&["mine"])
    );
}

#[tokio::test]
async fn another_person_signing_in_finds_no_vault_records_and_no_waiting_edits() {
    let (family, rosa, _ben) = rosa_and_ben().await;
    let vault = rosa.vault(&rosa.id(), HealthArea::Illness);
    rosa.write(&vault, "episode", "sent");
    rosa.sync().await;
    rosa.write(&vault, "episode", "not sent");
    // The sign-in ends by itself: all of it stays.
    rosa.phone.http.tamper(|request, mut response| {
        response.status = if request.url.ends_with("/oauth/token") {
            400
        } else {
            401
        };
        response.body = b"{}".to_vec();
        response
    });
    assert!(rosa.core.sync().await.is_err());
    rosa.phone.http.honest();
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 2);
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    // Somebody else signs in: refused, and all of it stays (N10) ...
    let refused = family.try_sign_in(&rosa.core, "ben", "Ben").await;
    assert_eq!(
        refused.unwrap_err(),
        CoreError::HealthOfOther {
            name: "Rosa".to_owned()
        }
    );
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 2);
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    assert!(identity_kept(&rosa));
    // ... and the refused sign-in left nobody signed in and no token behind.
    assert!(matches!(
        rosa.core.status().unwrap(),
        lafamilia_core::Status::SignedOut { .. }
    ));
    // ... until the person agrees: then nothing of Rosa's is left.
    family.sign_in_over(&rosa.core, "ben", "Ben", "Rosa").await;
    assert!(rosa.core.records(vault.id.clone()).unwrap().is_empty());
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    assert!(!identity_kept(&rosa));
}

// --- changing who may open a vault -------------------------------------------------

/// Everything that is in the server's vault tables now, to be put back
/// later: a server restored from a backup.
async fn back_up(server: &TestServer) {
    server
        .state
        .db
        .call(|conn| {
            conn.execute_batch(
                "DROP TABLE IF EXISTS snap_epochs; DROP TABLE IF EXISTS snap_holders;
                 DROP TABLE IF EXISTS snap_vaults;
                 CREATE TABLE snap_epochs AS SELECT * FROM vault_epochs;
                 CREATE TABLE snap_holders AS SELECT * FROM vault_holders;
                 CREATE TABLE snap_vaults AS SELECT id, epoch FROM vaults;",
            )
        })
        .await
        .unwrap();
}

async fn restore(server: &TestServer) {
    server
        .state
        .db
        .call(|conn| {
            conn.execute_batch(
                "DELETE FROM vault_epochs; INSERT INTO vault_epochs SELECT * FROM snap_epochs;
                 DELETE FROM vault_holders; INSERT INTO vault_holders SELECT * FROM snap_holders;
                 UPDATE vaults SET epoch = (SELECT epoch FROM snap_vaults s WHERE s.id = vaults.id)
                  WHERE id IN (SELECT id FROM snap_vaults);",
            )?;
            // A real restore gives the data another name.
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
}

/// A second phone of `one`, given the keys by a link.
async fn linked(family: &Family, one: &Member) -> Member {
    let two = family.another_phone(one).await;
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!("not waiting")
    };
    one.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();
    two
}

/// Tom, a child without a phone, whom Rosa has set up with Ben.
async fn tom(rosa: &Member, ben: &Member) -> (String, String) {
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
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    ben.core.refresh_households().await.unwrap();
    rosa.core
        .health_set_up_child(tom.clone(), vec![ben.id()])
        .await
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    (household.id, tom)
}

#[tokio::test]
async fn a_server_that_keeps_the_old_listing_after_an_unshare_is_told_to_the_person() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let old: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut old = old.lock().unwrap();
            response.body = old.get_or_insert_with(|| response.body.clone()).clone();
        }
        response
    });
    rosa.core.health_refresh().await.unwrap();
    // The server says yes and goes on showing the old state: the person is
    // told, and does not think Ben is out.
    assert_eq!(
        problem_of(
            rosa.core
                .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
                .await
        ),
        HealthProblem::WentBack
    );
    // The next entry is sealed under the new key, and waits.
    let handle = rosa.vault(&me, HealthArea::Cycle);
    assert_eq!(handle.epoch, 3);
    let record = rosa.write(&handle, "cycle_day", "after");
    rosa.core.sync().await.unwrap();
    assert!(
        sent_ops(&rosa, &handle.id)
            .iter()
            .all(|op| op.record != record)
    );
    rosa.phone.http.honest();
    rosa.sync().await;
    let op = sent_ops(&rosa, &handle.id)
        .into_iter()
        .find(|op| op.record == record)
        .unwrap();
    let Change::Set { value, .. } = op.change else {
        panic!("not a slot")
    };
    let bytes = URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap();
    assert_eq!(entry_epoch(&bytes).unwrap(), 3);
}

#[tokio::test]
async fn the_guardian_who_set_up_a_childs_vaults_is_not_locked_out_by_the_others_change() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    ben.core
        .health_unshare(tom.clone(), HealthArea::Illness, "nobody".to_owned())
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    let vault = rosa.vault(&tom, HealthArea::Illness);
    assert!(vault.can_write);
    assert_eq!(vault.epoch, 2);
    rosa.write(&vault, "intake", "still mine to write");
    rosa.sync().await;
}

#[tokio::test]
async fn a_managed_child_cannot_be_removed_while_their_vaults_exist() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (house, tom) = tom(&rosa, &ben).await;
    let vault = rosa.vault(&tom, HealthArea::Illness);
    rosa.write(&vault, "intake", "x");
    rosa.sync().await;
    assert!(matches!(
        rosa.core.remove_member(house.clone(), tom.clone(), false).await,
        Err(CoreError::Server { status: 409, code, .. }) if code == "vaults_left_behind"
    ));
    rosa.sync().await;
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 1);
    assert!(rosa.vault(&tom, HealthArea::Illness).can_write);
    // Erased, they can go.
    for area in [
        HealthArea::Fitness,
        HealthArea::Illness,
        HealthArea::Cycle,
        HealthArea::CycleForecast,
        HealthArea::Migraine,
    ] {
        rosa.core
            .health_delete_vault(tom.clone(), area)
            .await
            .unwrap();
    }
    rosa.core.remove_member(house, tom, false).await.unwrap();
}

#[tokio::test]
async fn a_removed_reader_forging_a_record_gets_nothing_and_a_current_reader_cannot_sign() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.set_up().await;
    rosa.core.refresh_households().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    let (me, ben_id, cy_id) = (rosa.id(), ben.id(), cy.id());
    for with in [&ben_id, &cy_id] {
        rosa.core
            .health_share(me.clone(), HealthArea::Cycle, with.clone())
            .await
            .unwrap();
    }
    rosa.sync().await;
    // Ben holds the key of the epoch he was last given.
    let vault = rosa.vault(&me, HealthArea::Cycle);
    let (_, listing) = family.raw(&ben, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    let ours = listing.vaults.iter().find(|v| v.id == vault.id).unwrap();
    let held = URL_SAFE_NO_PAD
        .decode(ours.grant.as_ref().unwrap())
        .unwrap();
    let place = GrantPlace {
        vault: &vault.id,
        epoch: 3,
        recipient: &ben_id,
    };
    let (_, key) = lafamilia_crypto::open_grant(&held, &place, &identity_of(&ben)).unwrap();
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    rosa.sync().await;

    // The server hands Rosa a reader record that Ben sealed under his old key.
    let record = "e".repeat(32);
    let stamp = Stamp {
        millis: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
        counter: 0,
        device: 7,
    };
    let slot = format!("{:016x}", 7);
    let mut inner = lafamilia_sync::Record::default();
    for (field, value) in [("kind", "reader"), ("person", ben_id.as_str())] {
        inner.apply(
            stamp,
            &Change::Set {
                field: field.into(),
                value: json!(value),
            },
        );
    }
    let at = EntryPlace {
        vault: &vault.id,
        record: &record,
        slot: &slot,
        epoch: 3,
    };
    let sealed =
        lafamilia_crypto::seal_entry(&key, &at, &serde_json::to_vec(&inner).unwrap()).unwrap();
    let forged = Op {
        record,
        stamp,
        change: Change::Set {
            field: slot,
            value: json!(URL_SAFE_NO_PAD.encode(sealed)),
        },
    };
    let id = vault.id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/sync") && response.status == 200 {
            let asked: SyncRequest =
                serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            if asked.space == id {
                let mut answer: SyncResponse = serde_json::from_slice(&response.body).unwrap();
                answer.changes.push(forged.clone());
                response.body = serde_json::to_vec(&answer).unwrap();
            }
        }
        response
    });
    rosa.sync().await;
    rosa.phone.http.honest();
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, cy_id.clone())
        .await
        .unwrap();
    let (_, listing) = family.raw(&ben, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    assert!(
        listing.vaults.iter().all(|v| v.id != vault.id),
        "Ben is back"
    );

    // Cy reads the vault no more, but suppose the server hands Rosa a roster
    // that Cy signed to name Cy: Cy never kept it.
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, cy_id.clone())
        .await
        .unwrap();
    let (_, listing) = family.raw(&rosa, "GET", "/v1/vaults").await;
    let mut real: Vaults = serde_json::from_str(&listing).unwrap();
    let mut listed = real
        .vaults
        .remove(real.vaults.iter().position(|v| v.id == vault.id).unwrap());
    let last = Roster::parse(&listed.epochs.last().unwrap().roster).unwrap();
    let cy_identity = identity_of(&cy);
    let forged = Roster {
        epoch: last.epoch + 1,
        previous: lafamilia_crypto::roster_digest(&listed.epochs.last().unwrap().roster).unwrap(),
        signer: cy_id.clone(),
        members: vec![RosterMember {
            person: cy_id.clone(),
            key: cy_identity.public().to_text(),
            manages: true,
            given: true,
        }],
        ..last
    };
    let (text, signature) = forged.sign(&cy_identity).unwrap();
    listed.epochs.push(lafamilia_api::VaultEpoch {
        roster: text,
        signature,
        previous: listed.epochs.last().unwrap().previous.clone(),
    });
    show_also(&rosa, listed);
    rosa.core.health_refresh().await.unwrap();
    let cycle = shown(&rosa, HealthArea::Cycle, &me);
    assert_eq!(cycle.problem, Some(HealthProblem::Untrusted));
    assert!(cycle.can_write);
    assert_eq!(cycle.readers.len(), 1);
}

#[tokio::test]
async fn an_admin_who_makes_an_adult_a_child_does_not_get_their_vault() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let ben_id = ben.id();
    ben.core
        .health_share(ben_id.clone(), HealthArea::Cycle, rosa.id())
        .await
        .unwrap();
    ben.sync().await;
    let house = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .set_role(house, ben_id.clone(), MemberRole::Child)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    let theirs = rosa.vault(&ben_id, HealthArea::Cycle);
    assert!(!theirs.can_write);
    assert_eq!(
        problem_of(rosa.core.vault_put(
            &theirs,
            &rosa.core.new_record_id().unwrap(),
            vec![("a".into(), json!(1))]
        )),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        problem_of(
            rosa.core
                .health_unshare(ben_id.clone(), HealthArea::Cycle, ben_id.clone())
                .await
        ),
        HealthProblem::NotAllowed
    );
    let (status, _) = family
        .raw(&rosa, "DELETE", &format!("/v1/vaults/{}", theirs.id))
        .await;
    assert_eq!(status, 404);
    // Ben still opens and writes.
    ben.core.health_refresh().await.unwrap();
    let mine = ben.vault(&ben_id, HealthArea::Cycle);
    assert!(mine.can_write);
    ben.write(&mine, "cycle_day", "mine");
    ben.sync().await;
}

#[tokio::test]
async fn a_server_set_back_to_an_older_epoch_is_repaired_by_the_keepers_phone() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    back_up(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, HealthArea::Cycle);
    rosa.write(&vault, "cycle_day", "after the change");
    rosa.sync().await;
    // The server is restored from before the change. The entries stay.
    restore(&family.server).await;
    rosa.sync().await;
    assert_eq!(
        shown(&rosa, HealthArea::Cycle, &me).problem,
        Some(HealthProblem::WentBack)
    );
    rosa.write(&vault, "cycle_day", "meanwhile");
    rosa.core.health_refresh().await.unwrap();
    // The phone sent the epoch the server lost, and a new one.
    assert_eq!(shown(&rosa, HealthArea::Cycle, &me).problem, None);
    let (_, listing) = family.raw(&rosa, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    let listed = listing.vaults.iter().find(|v| v.id == vault.id).unwrap();
    assert_eq!(listed.epochs.len(), 4);
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Cycle)),
        set(&["after the change", "meanwhile"])
    );
    // Ben, removed before, is not back.
    let (_, listing) = family.raw(&ben, "GET", "/v1/vaults").await;
    let listing: Vaults = serde_json::from_str(&listing).unwrap();
    assert!(listing.vaults.iter().all(|v| v.id != vault.id));
}

#[tokio::test]
async fn a_change_whose_answer_was_lost_ends_well() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/epochs") {
            response.status = 502;
            response.body = b"{}".to_vec();
        }
        response
    });
    rosa.core
        .health_share(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    rosa.phone.http.honest();
    assert_eq!(rosa.vault(&me, HealthArea::Fitness).epoch, 2);
    ben.core.health_refresh().await.unwrap();
    assert!(ben.vault(&me, HealthArea::Fitness).epoch == 2);
    // A change the server refused is not taken for one it made.
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/epochs") {
            response.status = 500;
            response.body = b"{}".to_vec();
        }
        response
    });
    rosa.phone.http.rewrite(|request| {
        if request.url.ends_with("/epochs") {
            request.body = Some(b"{}".to_vec());
        }
    });
    assert!(
        rosa.core
            .health_unshare(me.clone(), HealthArea::Fitness, ben.id())
            .await
            .is_err()
    );
    rosa.phone.http.honest();
    assert_eq!(rosa.vault(&me, HealthArea::Fitness).epoch, 2);
}

#[tokio::test]
async fn a_server_that_swaps_a_box_or_a_roster_costs_nothing_the_phone_already_opened() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "epoch one");
    rosa.core
        .health_share(me.clone(), HealthArea::Illness, ben.id())
        .await
        .unwrap();
    rosa.core
        .health_unshare(me.clone(), HealthArea::Illness, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "epoch three");
    rosa.sync().await;

    // The box that leads from epoch 2 to 1 is garbled.
    let id = vault.id.clone();
    let garble = Arc::new(AtomicBool::new(true));
    {
        let garble = garble.clone();
        rosa.phone.http.tamper(move |request, mut response| {
            if request.url.ends_with("/v1/vaults") && request.method == "GET" {
                let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
                for listed in listing.vaults.iter_mut().filter(|v| v.id == id) {
                    if garble.load(Ordering::Relaxed) {
                        let boxed = listed.epochs[1].previous.as_mut().unwrap();
                        *boxed = boxed.chars().rev().collect();
                    } else {
                        // A roster of another vault in its place.
                        listed.epochs[1].roster = listed.epochs[2].roster.clone();
                    }
                }
                response.body = serde_json::to_vec(&listing).unwrap();
            }
            response
        });
    }
    rosa.core.health_refresh().await.unwrap();
    // A box that does not open is not taken over the one that did (N8): the
    // phone loses nothing.
    assert_eq!(rosa.notes(&vault), set(&["epoch one", "epoch three"]));
    assert_eq!(rosa.core.vault_records(&vault).unwrap().unreadable, 0);
    // A swapped roster is not believed at all: the phone keeps what it had.
    garble.store(false, Ordering::Relaxed);
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        shown(&rosa, HealthArea::Illness, &me).problem,
        Some(HealthProblem::Untrusted)
    );
    // The honest server mends both.
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.notes(&vault), set(&["epoch one", "epoch three"]));
    assert_eq!(rosa.core.vault_records(&vault).unwrap().unreadable, 0);
}

#[tokio::test]
async fn a_guardian_added_later_can_give_and_take_keys() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.set_up().await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    for who in [&rosa, &ben, &cy] {
        who.core.refresh_households().await.unwrap();
        who.core.health_refresh().await.unwrap();
    }
    rosa.core
        .health_set_up_child(tom.clone(), vec![])
        .await
        .unwrap();
    // Ben is not a guardian of Tom's yet, and cannot be made one by Cy.
    assert_eq!(
        problem_of(cy.core.health_add_guardian(tom.clone(), ben.id()).await),
        HealthProblem::NotAllowed
    );
    rosa.core
        .health_add_guardian(tom.clone(), ben.id())
        .await
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    let theirs = ben.vault(&tom, HealthArea::Illness);
    assert!(theirs.can_write);
    ben.core
        .health_share(tom.clone(), HealthArea::Illness, cy.id())
        .await
        .unwrap();
    ben.core
        .health_unshare(tom.clone(), HealthArea::Illness, cy.id())
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    let kept = shown(&rosa, HealthArea::Illness, &tom);
    assert!(kept.can_write);
    assert!(
        kept.readers
            .iter()
            .any(|r| r.person_id == ben.id() && r.manages)
    );
}

// --- recovery, a new phone, starting over ------------------------------------------

#[tokio::test]
async fn a_recovered_phone_pins_the_shared_unverified_asks_for_a_look_and_shows_an_old_state() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let paper = rosa.core.health_new_recovery_key().await.unwrap();
    rosa.core.health_recovery_confirmed().unwrap();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    rosa.core
        .health_share(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    // The server will be put back to this state, with Ben a reader of both.
    back_up(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    // Verified on the first phone: the second does not know.
    let code = ben.core.health_verify_code().unwrap();
    rosa.core.health_verify(code).unwrap();

    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    two.core.refresh_households().await.unwrap();
    assert!(matches!(
        two.core.health_recover(paper.clone()).await.unwrap(),
        HealthState::Unlocked {
            readers_checked: false,
            ..
        }
    ));
    // The people the person shared with are remembered again, unchecked.
    let ben_there = two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == ben.id())
        .unwrap();
    assert_eq!(ben_there.trust, KeyTrust::Unverified);
    assert!(
        shown(&two, HealthArea::Cycle, &me)
            .readers
            .iter()
            .any(|r| r.person_id == ben.id())
    );
    assert!(shown(&two, HealthArea::Fitness, &me).readers.is_empty());
    two.core.health_readers_checked().unwrap();
    assert!(matches!(
        two.core.health_state().unwrap(),
        HealthState::Unlocked {
            readers_checked: true,
            ..
        }
    ));

    // A server put back to the older state shows the reader who was removed:
    // the person can see it, and take him out.
    restore(&family.server).await;
    let three = family.another_phone(&rosa).await;
    three.core.health_refresh().await.unwrap();
    three.core.refresh_households().await.unwrap();
    three.core.health_recover(paper).await.unwrap();
    assert!(
        shown(&three, HealthArea::Fitness, &me)
            .readers
            .iter()
            .any(|r| r.person_id == ben.id())
    );
    three
        .core
        .health_unshare(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    assert!(shown(&three, HealthArea::Fitness, &me).readers.is_empty());
}

#[tokio::test]
async fn a_new_phone_gets_what_the_old_one_remembers_and_notices_a_server_put_back() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let code = ben.core.health_verify_code().unwrap();
    rosa.core.health_verify(code).unwrap();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    back_up(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();

    let two = family.another_phone(&rosa).await;
    two.core.refresh_households().await.unwrap();
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!("not waiting")
    };
    rosa.core.health_approve_link(qr).await.unwrap();
    // The server is put back before the new phone has seen anything.
    restore(&family.server).await;
    two.core.health_poll_link().await.unwrap();
    assert_eq!(shown_any(&two, &me).problem, Some(HealthProblem::WentBack));
    assert_eq!(
        two.core
            .health_members()
            .unwrap()
            .into_iter()
            .find(|m| m.person_id == ben.id())
            .unwrap()
            .trust,
        KeyTrust::Verified
    );
}

/// The first vault of a person, whatever it is.
fn shown_any(member: &Member, person: &str) -> lafamilia_core::HealthVault {
    member
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .find(|vault| vault.person_id == person && vault.problem.is_some())
        .unwrap()
}

#[tokio::test]
async fn somebody_who_starts_over_is_a_changed_key_until_accepted_and_then_their_new_vaults_open() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let ben_id = ben.id();
    ben.core
        .health_share(ben_id.clone(), HealthArea::Fitness, rosa.id())
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert!(rosa.vault(&ben_id, HealthArea::Fitness).id.len() == 32);

    ben.core.health_start_over().await.unwrap();
    ben.core.health_refresh().await.unwrap();
    ben.core
        .health_share(ben_id.clone(), HealthArea::Fitness, rosa.id())
        .await
        .unwrap();
    let fitness = ben.vault(&ben_id, HealthArea::Fitness);
    ben.write(&fitness, "weight", "new start");
    ben.sync().await;

    // Rosa sees a person with another key, and vaults of his that the key
    // she remembers did not sign.
    rosa.core.health_refresh().await.unwrap();
    let member = rosa
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == ben_id)
        .unwrap();
    assert_eq!(member.trust, KeyTrust::Changed);
    assert_eq!(
        problem_of(rosa.core.vault_of(&ben_id, HealthArea::Fitness)),
        HealthProblem::NotAllowed
    );
    assert_eq!(
        shown_any(&rosa, &ben_id).problem,
        Some(HealthProblem::KeyChanged)
    );
    rosa.core
        .health_accept_key(ben_id.clone(), member.key.unwrap())
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    assert_eq!(
        rosa.notes(&rosa.vault(&ben_id, HealthArea::Fitness)),
        set(&["new start"])
    );
}

#[tokio::test]
async fn forgetting_the_vaults_of_a_person_after_a_loss_lets_new_ones_be_made() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let old = rosa.vault(&me, HealthArea::Fitness);
    rosa.write(&old, "weight", "lost with the server");
    rosa.sync().await;
    // The server loses the vaults.
    family
        .server
        .state
        .db
        .call(|conn| conn.execute("DELETE FROM vaults", []))
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        shown(&rosa, HealthArea::Fitness, &me).problem,
        Some(HealthProblem::Missing)
    );
    // Nothing is made over a copy that is still held.
    assert_eq!(rosa.vault(&me, HealthArea::Fitness), old);
    rosa.core.health_forget_vaults(me.clone()).await.unwrap();
    assert!(rosa.core.records(old.id.clone()).unwrap().is_empty());
    assert!(rosa.core.health_vaults().unwrap().is_empty());
    rosa.core.health_refresh().await.unwrap();
    let new = rosa.vault(&me, HealthArea::Fitness);
    assert_ne!(new.id, old.id);
    assert!(new.can_write);
    rosa.write(&new, "weight", "after");
    rosa.sync().await;
}

// --- what the person is told, and when -----------------------------------------------

#[tokio::test]
async fn a_lost_answer_to_a_new_recovery_key_still_shows_it_and_the_flag_is_taken_back_first() {
    let (family, rosa) = Family::start().await;
    let paper = rosa.set_up().await;
    rosa.core.health_recovery_confirmed().unwrap();
    // The server takes the box and the answer is lost.
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/v1/keys") && request.method == "POST" {
            response.status = 502;
            response.body = b"{}".to_vec();
        }
        response
    });
    let newer = rosa.core.health_new_recovery_key().await.unwrap();
    rosa.phone.http.honest();
    assert!(matches!(
        rosa.core.health_state().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: false,
            ..
        }
    ));
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(two.core.health_recover(paper).await),
        HealthProblem::WrongRecoveryKey
    );
    assert!(two.core.health_recover(newer).await.is_ok());
}

#[tokio::test]
async fn a_new_recovery_key_the_server_refused_leaves_the_old_one_confirmed() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    rosa.core.health_recovery_confirmed().unwrap();
    rosa.phone.http.rewrite(|request| {
        if request.url.ends_with("/v1/keys") && request.method == "POST" {
            request.body = Some(b"{}".to_vec());
        }
    });
    assert!(rosa.core.health_new_recovery_key().await.is_err());
    rosa.phone.http.honest();
    assert!(matches!(
        rosa.core.health_state().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: true,
            ..
        }
    ));
}

#[tokio::test]
async fn a_new_recovery_key_that_may_have_been_taken_is_not_called_confirmed() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    rosa.core.health_recovery_confirmed().unwrap();
    // Nothing is known: the request and the question both fail.
    rosa.offline(true);
    assert!(matches!(
        rosa.core.health_new_recovery_key().await,
        Err(CoreError::Offline { .. })
    ));
    rosa.offline(false);
    assert!(matches!(
        rosa.core.health_state().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: false,
            ..
        }
    ));
}

#[tokio::test]
async fn set_up_that_is_cut_off_after_the_keys_still_returns_the_recovery_key() {
    let (family, rosa) = Family::start().await;
    // The vaults are made, and the answer is lost.
    rosa.phone.http.tamper(|request, mut response| {
        if request.method == "POST" && request.url.ends_with("/v1/vaults") {
            response.status = 500;
        }
        response
    });
    let paper = rosa.core.health_set_up().await.unwrap();
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    assert!(two.core.health_recover(paper).await.is_ok());
    assert!(two.vault(&rosa.id(), HealthArea::Fitness).can_write);
}

#[tokio::test]
async fn a_set_up_whose_keys_the_server_never_got_fails_before_anything_is_made() {
    let (_family, rosa) = Family::start().await;
    rosa.phone.http.rewrite(|request| {
        if request.url.ends_with("/v1/keys") && request.method == "POST" {
            request.body = Some(b"{}".to_vec());
        }
    });
    assert!(rosa.core.health_set_up().await.is_err());
    rosa.phone.http.honest();
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);
    // And can be done again.
    rosa.set_up().await;
}

// --- a full vault, a clock that was ahead --------------------------------------------

#[tokio::test]
async fn a_full_vault_is_emptied_first_and_still_read() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let two = linked(&family, &rosa).await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    let big = rosa.write(&vault, "visit", "big");
    rosa.sync().await;
    for n in 0..40 {
        rosa.write(&vault, "intake", &format!("{n}"));
    }
    rosa.core.vault_delete(&vault, &big).unwrap();
    // The other phone writes meanwhile.
    let theirs = two.vault(&me, HealthArea::Illness);
    two.write(&theirs, "intake", "from the other phone");
    two.sync().await;
    // As the server answers while an answer would grow a full vault.
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/v1/sync") {
            let asked: SyncRequest =
                serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            let sets = asked
                .ops
                .iter()
                .any(|op| matches!(op.change, Change::Set { .. }));
            let deletes = asked
                .ops
                .iter()
                .any(|op| matches!(op.change, Change::Delete));
            if sets && !deletes {
                response.status = 507;
                response.body = br#"{"code":"vault_full","reason":"x"}"#.to_vec();
            }
        }
        response
    });
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Server { status: 507, .. })
    ));
    // The deletion went, and what the other phone did was taken in.
    let deletions = sent_ops(&rosa, &vault.id)
        .iter()
        .filter(|op| matches!(op.change, Change::Delete))
        .count();
    assert_eq!(deletions, 1);
    assert_eq!(rosa.core.waiting_edits().unwrap(), 40);
    assert!(rosa.notes(&vault).contains("from the other phone"));
    // Not again.
    assert!(rosa.core.sync().await.is_err());
    assert_eq!(
        sent_ops(&rosa, &vault.id)
            .iter()
            .filter(|op| matches!(op.change, Change::Delete))
            .count(),
        1
    );
    rosa.phone.http.honest();
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
}

#[tokio::test]
async fn edits_made_while_the_clock_ran_ahead_wait_locked_and_go_out_with_a_present_stamp() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let two = linked(&family, &rosa).await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    let first = rosa.write(&vault, "episode", "before");
    rosa.sync().await;
    // The wall clock was a day ahead for these edits, and is right again.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let ahead = Stamp {
        millis: now + 86_400_000,
        counter: 0,
        device: 1,
    };
    let db = rusqlite::Connection::open(rosa.phone.dir.path().join("app.db")).unwrap();
    db.execute(
        "INSERT INTO kv (key, value) VALUES ('clock', ?1)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [ahead.to_string()],
    )
    .unwrap();
    drop(db);
    rosa.put(&vault, &first, &[("note", "changed")]);
    let second = rosa.write(&vault, "episode", "new");
    rosa.put(&vault, &second, &[("note", "new, changed")]);
    // Locked, nothing can be done to them: they wait, and are not refused.
    rosa.core.health_lock();
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (0, 0));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 3);
    // Unlocked, they get the stamp of now and are sent.
    rosa.core.health_unlock().unwrap();
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (3, 0));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    two.sync().await;
    let read = two
        .core
        .vault_records(&two.vault(&me, HealthArea::Illness))
        .unwrap();
    assert_eq!(read.unreadable, 0);
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Illness)),
        set(&["changed", "new, changed"])
    );
    // And what is written after them comes after them.
    rosa.put(&vault, &second, &[("note", "latest")]);
    rosa.sync().await;
    two.sync().await;
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Illness)),
        set(&["changed", "latest"])
    );
}

// --- steps that run at the same time -------------------------------------------------

/// The phone's transport with small random pauses before and after each
/// request, as a slow network gives; and, once asked, one late answer to
/// the vault listing.
struct Slow {
    inner: Arc<common::Http>,
    seed: std::sync::atomic::AtomicU64,
    late_listing: AtomicBool,
}

impl Slow {
    fn new(inner: Arc<common::Http>, seed: u64) -> Arc<Self> {
        Arc::new(Self {
            inner,
            seed: seed.max(1).into(),
            late_listing: AtomicBool::new(false),
        })
    }

    async fn pause(&self) {
        let mut x = self.seed.load(Ordering::Relaxed);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed.store(x, Ordering::Relaxed);
        tokio::time::sleep(std::time::Duration::from_micros(x % 6000)).await;
    }
}

#[async_trait::async_trait]
impl Transport for Slow {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.pause().await;
        let late = request.method == "GET"
            && request.url.ends_with("/v1/vaults")
            && self.late_listing.swap(false, Ordering::Relaxed);
        let answer = self.inner.send(request).await;
        if late {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        } else {
            self.pause().await;
        }
        answer
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn set_up_with_the_screen_and_the_background_sync_asking_all_the_while_returns_the_key() {
    for round in 0..12u64 {
        let slow = Arc::new(Mutex::new(None));
        let kept = slow.clone();
        let (family, rosa) = Family::start_through(move |http| {
            let transport = Slow::new(http, 0x9E37_79B9 + round * 7919);
            *kept.lock().unwrap() = Some(transport.clone());
            transport
        })
        .await;
        let core = rosa.core.clone();
        let asking = tokio::spawn(async move {
            for _ in 0..8 {
                core.health_state().unwrap();
                let _ = core.health_unlock();
                let _ = core.health_refresh().await;
                let _ = core.sync().await;
            }
        });
        let paper = rosa
            .core
            .health_set_up()
            .await
            .expect("set-up gives the recovery key");
        asking.await.unwrap();
        // The keys exist, the phone is unlocked or locks and opens again, and
        // the key that was shown is the one on the server.
        assert!(matches!(
            rosa.core.health_unlock().unwrap(),
            HealthState::Unlocked { .. }
        ));
        rosa.core.health_refresh().await.unwrap();
        assert!(rosa.vault(&rosa.id(), HealthArea::Fitness).can_write);
        let two = family.another_phone(&rosa).await;
        two.core.health_refresh().await.unwrap();
        assert!(
            two.core.health_recover(paper).await.is_ok(),
            "round {round}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_listing_that_arrives_after_a_newer_one_does_not_cause_a_step_back() {
    let slow = Arc::new(Mutex::new(None));
    let kept = slow.clone();
    let (family, rosa) = Family::start_through(move |http| {
        let transport = Slow::new(http, 12345);
        *kept.lock().unwrap() = Some(transport.clone());
        transport
    })
    .await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.set_up().await;
    ben.set_up().await;
    for who in [&rosa, &ben] {
        who.core.refresh_households().await.unwrap();
        who.core.health_refresh().await.unwrap();
    }
    let me = rosa.id();
    // One listing is asked for now and answered late: by then the person
    // has given Ben a key, and a vault is at another epoch.
    let late: Arc<Slow> = slow.lock().unwrap().clone().unwrap();
    late.late_listing.store(true, Ordering::Relaxed);
    let (core, other) = (rosa.core.clone(), rosa.core.clone());
    let refreshing = tokio::spawn(async move { core.health_refresh().await });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (person, ben_id) = (me.clone(), ben.id());
    let sharing = tokio::spawn(async move {
        other
            .health_share(person, HealthArea::Fitness, ben_id)
            .await
    });
    refreshing.await.unwrap().unwrap();
    sharing.await.unwrap().unwrap();
    assert_eq!(shown(&rosa, HealthArea::Fitness, &me).problem, None);
    assert_eq!(rosa.vault(&me, HealthArea::Fitness).epoch, 2);
}

// --- the second review (issue #29) ---------------------------------------------------
//
// Each test is the proof of a finding turned round: what the review showed
// to happen must not happen now.

type Seat<'a> = (&'a str, &'a PublicKey, bool);

/// One more epoch on `vault`, signed by `signer`, for `area`; the grant is
/// the one of `to`. `old` is the key of the epoch before.
fn extend(
    vault: &mut Vault,
    area: u8,
    (signer_id, signer): (&str, &Identity),
    seats: &[Seat],
    key: &VaultKey,
    old: Option<&VaultKey>,
    to: &str,
) {
    let epoch = vault.epochs.len() as u32 + 1;
    let previous = vault
        .epochs
        .last()
        .map_or(String::new(), |e| roster_digest(&e.roster).unwrap());
    let roster = Roster {
        v: 1,
        vault: vault.id.clone(),
        subject: vault.person_id.clone(),
        epoch,
        previous,
        key_check: key_check(key, area, &vault.id, epoch).unwrap(),
        signer: signer_id.to_owned(),
        members: seats
            .iter()
            .map(|(person, key, manages)| RosterMember {
                person: (*person).to_owned(),
                key: key.to_text(),
                manages: *manages,
                given: true,
            })
            .collect(),
    };
    let (text, signature) = roster.sign(signer).unwrap();
    let boxed = (epoch > 1).then(|| {
        let nothing = VaultKey::from_bytes([1; 32]);
        URL_SAFE_NO_PAD
            .encode(seal_previous(key, old.unwrap_or(&nothing), &vault.id, epoch).unwrap())
    });
    let place = GrantPlace {
        vault: &vault.id,
        epoch,
        recipient: to,
    };
    let seat = seats.iter().find(|(person, _, _)| *person == to).unwrap();
    vault.grant = Some(URL_SAFE_NO_PAD.encode(seal_grant(key, area, &place, seat.1).unwrap()));
    vault.epochs.push(VaultEpoch {
        roster: text,
        signature,
        previous: boxed,
    });
}

fn empty(id: &str, subject: &str) -> Vault {
    Vault {
        id: id.to_owned(),
        person_id: subject.to_owned(),
        epochs: Vec::new(),
        grant: None,
    }
}

/// The server's listing of vaults passes through `change`.
fn listing(member: &Member, change: impl Fn(&mut Vec<Vault>) + Send + Sync + 'static) {
    member.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            change(&mut listing.vaults);
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
}

/// What the server lists for somebody, now.
async fn listed(family: &Family, who: &Member) -> Vec<Vault> {
    family
        .provider
        .set_user(TestUser::new(&who.subject, &who.name));
    let token = family.server.access_token().await;
    let body = reqwest::Client::new()
        .get(format!("{}/v1/vaults", family.server.url))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    serde_json::from_str::<Vaults>(&body).unwrap().vaults
}

/// Whether an entry this phone sent opens with a key that somebody else holds.
fn opened_with(key: &VaultKey, vault: &str, op: &Op) -> bool {
    let Change::Set { field, value } = &op.change else {
        return false;
    };
    let bytes = URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap();
    let place = EntryPlace {
        vault,
        record: &op.record,
        slot: field,
        epoch: entry_epoch(&bytes).unwrap(),
    };
    open_entry(key, &place, &bytes).is_ok()
}

fn op_of(member: &Member, vault: &str, record: &str) -> Op {
    sent_ops(member, vault)
        .into_iter()
        .find(|op| op.record == record)
        .expect("the entry was sent")
}

fn text<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

/// The server leaves somebody out of the household and the keys.
fn without(member: &Member, person: String) {
    member.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/households") && request.method == "GET" {
            let mut all: Households = serde_json::from_slice(&response.body).unwrap();
            for household in &mut all.households {
                household.members.retain(|m| m.person_id != person);
            }
            response.body = text(&all);
        } else if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
            keys.members.retain(|m| m.person_id != person);
            response.body = text(&keys);
        }
        response
    });
}

/// A vault of `subject` made up by `x`, listing `me` as keeper and giving
/// the key `key`.
fn made_up_for(subject: &str, me: &Member, key: &VaultKey) -> Vault {
    let nobody = Identity::generate().unwrap();
    let mine = identity_of(me);
    let mut made_up = empty(FORGED, subject);
    extend(
        &mut made_up,
        2,
        ("x", &nobody),
        &[
            ("x", nobody.public(), true),
            (&me.id(), mine.public(), true),
        ],
        key,
        None,
        &me.id(),
    );
    made_up
}

/// N1: the server swaps the person instead of the key: "Ben", checked, is
/// now another id of the same name with a key of the server's. That is a
/// changed key, and nothing is shared with it.
#[tokio::test]
async fn another_id_under_a_checked_name_is_a_changed_key_and_gets_nothing() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (me, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    let evil = Identity::generate().unwrap();
    let evil_key = evil.public().to_text();
    let (real, key) = (ben_id.clone(), evil_key.clone());
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/households") && request.method == "GET" {
            let mut all: Households = serde_json::from_slice(&response.body).unwrap();
            for member in all.households.iter_mut().flat_map(|h| &mut h.members) {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                }
            }
            response.body = text(&all);
        } else if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
            for member in &mut keys.members {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                    member.public_key = key.clone();
                }
            }
            response.body = text(&keys);
        }
        response
    });
    rosa.core.refresh_households().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    let members = rosa.core.health_members().unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "Ben");
    assert_ne!(members[0].person_id, ben_id);
    assert_eq!(members[0].trust, KeyTrust::Changed);
    assert_eq!(
        problem_of(
            rosa.core
                .health_share(me.clone(), HealthArea::Cycle, members[0].person_id.clone())
                .await
        ),
        HealthProblem::KeyChanged
    );
    assert_eq!(rosa.vault(&me, HealthArea::Cycle).epoch, 1);
    // The person may still confirm it, which stores the new person's name.
    rosa.core
        .health_accept_key(members[0].person_id.clone(), evil_key)
        .unwrap();
    assert_eq!(
        rosa.core.health_members().unwrap()[0].trust,
        KeyTrust::Unverified
    );
}

/// N1: a pinned person is shown under the pinned name, and a rename by the
/// server is a changed key until the person confirms it; a checked key stays
/// checked.
#[tokio::test]
async fn a_rename_by_the_server_is_a_changed_key_until_confirmed() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (me, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    let real = ben_id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/households") && request.method == "GET" {
            let mut all: Households = serde_json::from_slice(&response.body).unwrap();
            for member in all.households.iter_mut().flat_map(|h| &mut h.members) {
                if member.person_id == real {
                    member.name = "Benjamin".to_owned();
                }
            }
            response.body = text(&all);
        }
        response
    });
    rosa.core.refresh_households().await.unwrap();
    let members = rosa.core.health_members().unwrap();
    assert_eq!(
        (members[0].name.as_str(), members[0].trust),
        ("Ben", KeyTrust::Changed)
    );
    assert_eq!(
        problem_of(
            rosa.core
                .health_share(me.clone(), HealthArea::Cycle, ben_id.clone())
                .await
        ),
        HealthProblem::KeyChanged
    );
    let key = members[0].key.clone().unwrap();
    rosa.core.health_accept_key(ben_id.clone(), key).unwrap();
    let members = rosa.core.health_members().unwrap();
    assert_eq!(
        (members[0].name.as_str(), members[0].trust),
        ("Benjamin", KeyTrust::Verified)
    );
    rosa.core
        .health_share(me, HealthArea::Cycle, ben_id)
        .await
        .unwrap();
}

/// N2: somebody the server leaves out of the household is still a reader of
/// the vault, is listed as one that is not known, and can be taken out.
#[tokio::test]
async fn a_reader_the_server_leaves_out_of_the_household_is_listed_and_can_be_taken_out() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let paper = rosa.core.health_new_recovery_key().await.unwrap();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    back_up(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    // The server goes back to before that, and leaves Ben out of the
    // household on Rosa's new phone.
    restore(&family.server).await;
    let two = family.another_phone(&rosa).await;
    without(&two, ben.id());
    two.core.health_refresh().await.unwrap();
    two.core.refresh_households().await.unwrap();
    assert!(matches!(
        two.core.health_recover(paper).await.unwrap(),
        HealthState::Unlocked {
            readers_checked: false,
            ..
        }
    ));
    let vault = shown(&two, HealthArea::Cycle, &me);
    assert_eq!(vault.readers.len(), 1);
    assert_eq!(vault.readers[0].person_id, ben.id());
    assert!(!vault.readers[0].known);
    assert_eq!(vault.readers[0].name, ben.id()[..8]);
    // He can be taken out all the same, and reads nothing written after.
    two.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let handle = two.vault(&me, HealthArea::Cycle);
    two.write(&handle, "cycle_day", "only me");
    two.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    assert!(ben.core.vault_of(&me, HealthArea::Cycle).is_err());
    assert!(shown(&two, HealthArea::Cycle, &me).readers.is_empty());
}

/// N2: somebody who was removed from the household loses the key at the next
/// refresh of a keeper's phone, once.
#[tokio::test]
async fn a_reader_removed_from_the_household_gets_no_key_of_the_next_epoch() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    ben.core.health_refresh().await.unwrap();
    let before = rosa.vault(&me, HealthArea::Cycle).epoch;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .remove_member(household.id, ben.id(), false)
        .await
        .unwrap();
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.vault(&me, HealthArea::Cycle).epoch, before + 1);
    let readers = shown(&rosa, HealthArea::Cycle, &me).readers;
    assert_eq!(readers.len(), 1);
    assert!(!readers[0].known && readers[0].needs_reshare);
    // Once for each roster: the next refresh makes no other.
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.vault(&me, HealthArea::Cycle).epoch, before + 1);
    // And he can be taken out of the roster.
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    assert!(shown(&rosa, HealthArea::Cycle, &me).readers.is_empty());
}

/// N6: a keeper of another area cannot put a second vault of an area he was
/// removed from beside the true one: the first one accepted is the vault.
#[tokio::test]
async fn a_second_vault_of_the_same_area_is_not_trusted_and_the_first_stays_the_vault() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    rosa.core
        .health_unshare(tom.clone(), HealthArea::Illness, ben.id())
        .await
        .unwrap();
    let true_one = rosa.vault(&tom, HealthArea::Illness);
    let key = VaultKey::from_bytes([0x99; 32]);
    let (ben_identity, rosa_identity) = (identity_of(&ben), identity_of(&rosa));
    let (ben_id, me) = (ben.id(), rosa.id());
    let mut second = empty(FORGED, &tom);
    extend(
        &mut second,
        2,
        (&ben_id, &ben_identity),
        &[
            (&ben_id, ben_identity.public(), true),
            (&me, rosa_identity.public(), true),
        ],
        &key,
        None,
        &me,
    );
    listing(&rosa, move |vaults| vaults.push(second.clone()));
    rosa.core.sync().await.unwrap_err(); // the honest server knows no such vault
    let now = rosa.vault(&tom, HealthArea::Illness);
    assert_eq!(now.id, true_one.id);
    assert!(now.can_write);
    rosa.write(&now, "symptom", "fever");
    let _ = rosa.core.sync().await;
    // Nothing of the child goes out under the made-up key, and the made-up
    // vault is shown as one that is not believed.
    assert!(
        !sent_ops(&rosa, &now.id)
            .iter()
            .any(|op| opened_with(&key, &now.id, op))
    );
    let others: Vec<_> = rosa
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == tom && v.area.is_none())
        .collect();
    assert_eq!(others.len(), 1);
    assert_eq!(others[0].problem, Some(HealthProblem::Untrusted));
}

/// N7: after recovery a made-up vault of a child, listed before the one the
/// person signed, is not the one that counts, now or when the order changes.
#[tokio::test]
async fn after_recovery_ones_own_signature_beats_the_order_of_the_listing() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let paper = rosa.core.health_new_recovery_key().await.unwrap();
    let true_one = rosa.vault(&tom, HealthArea::Illness).id;
    let key = VaultKey::from_bytes([0x99; 32]);
    let made_up = made_up_for(&tom, &rosa, &key);
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    two.core.refresh_households().await.unwrap();
    let first = made_up.clone();
    listing(&two, move |vaults| vaults.insert(0, first.clone()));
    two.core.health_recover(paper).await.unwrap();
    assert_eq!(two.vault(&tom, HealthArea::Illness).id, true_one);
    listing(&two, move |vaults| vaults.push(made_up.clone()));
    two.core.health_refresh().await.unwrap();
    let now = two.vault(&tom, HealthArea::Illness);
    assert_eq!(now.id, true_one);
    assert!(now.can_write);
}

/// N3: letting go of a vault that went back to a fork does not let the
/// removed guardian in again.
#[tokio::test]
async fn forgetting_a_forked_vault_does_not_let_the_removed_guardian_back_in() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let me = rosa.id();
    let ben_id = ben.id();
    let vault = rosa.vault(&tom, HealthArea::Illness).id;
    let mut fork = listed(&family, &ben)
        .await
        .into_iter()
        .find(|v| v.id == vault)
        .unwrap();
    let ben_identity = identity_of(&ben);
    let old = open_grant(
        &URL_SAFE_NO_PAD
            .decode(fork.grant.as_ref().unwrap())
            .unwrap(),
        &GrantPlace {
            vault: &vault,
            epoch: 1,
            recipient: &ben_id,
        },
        &ben_identity,
    )
    .unwrap()
    .1;
    for area in [
        HealthArea::Illness,
        HealthArea::Fitness,
        HealthArea::Cycle,
        HealthArea::CycleForecast,
    ] {
        rosa.core
            .health_unshare(tom.clone(), area, ben_id.clone())
            .await
            .unwrap();
    }
    let key = VaultKey::from_bytes([0x99; 32]);
    let mine = identity_of(&rosa);
    extend(
        &mut fork,
        2,
        (&ben_id, &ben_identity),
        &[
            (&ben_id, ben_identity.public(), true),
            (&me, mine.public(), true),
        ],
        &key,
        Some(&old),
        &me,
    );
    let id = vault.clone();
    listing(&rosa, move |vaults| {
        for held in vaults.iter_mut().filter(|v| v.id == id) {
            *held = fork.clone();
        }
    });
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        shown(&rosa, HealthArea::Illness, &tom).problem,
        Some(HealthProblem::WentBack)
    );
    // His version is never taken, whatever the person taps: not by deleting,
    // and not after the memory of who kept the child's vaults is let go of.
    // Hers stays, what she writes waits in it, and nothing goes out under a
    // key he holds. The way on is to erase the area for everybody.
    let hers = rosa.vault(&tom, HealthArea::Illness);
    for forget_person in [false, true] {
        if forget_person {
            rosa.core.health_forget_person(tom.clone()).await.unwrap();
        }
        rosa.core.health_forget_vaults(tom.clone()).await.unwrap();
        rosa.core.health_refresh().await.unwrap();
        let now = rosa.vault(&tom, HealthArea::Illness);
        assert_eq!((now.id.as_str(), now.epoch), (hers.id.as_str(), hers.epoch));
        let row = shown(&rosa, HealthArea::Illness, &tom);
        assert_eq!(row.problem, Some(HealthProblem::WentBack));
        assert!(row.erasable && row.readers.iter().all(|r| r.person_id != ben_id));
        rosa.write(&now, "symptom", "not for him");
        let _ = rosa.core.sync().await;
        assert!(
            sent_ops(&rosa, &vault)
                .iter()
                .all(|op| !opened_with(&key, &vault, op) && !opened_with(&old, &vault, op))
        );
    }
}

/// N3: every vault of a child hidden by the server and forgotten does not
/// make the next listing a first contact: a stranger's vault is not
/// believed, until the person lets go of the memory on purpose.
#[tokio::test]
async fn forgetting_missing_vaults_does_not_make_a_new_first_contact() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let child = tom.clone();
    listing(&rosa, move |vaults| vaults.retain(|v| v.person_id != child));
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        shown(&rosa, HealthArea::Illness, &tom).problem,
        Some(HealthProblem::Missing)
    );
    let key = VaultKey::from_bytes([0x99; 32]);
    let made_up = made_up_for(&tom, &rosa, &key);
    rosa.core.health_forget_vaults(tom.clone()).await.unwrap();
    let (child, other) = (tom.clone(), made_up.clone());
    listing(&rosa, move |vaults| {
        vaults.retain(|v| v.person_id != child);
        vaults.push(other.clone());
    });
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(rosa.core.vault_of(&tom, HealthArea::Illness)),
        HealthProblem::NotAllowed
    );
    // The person lets go of the memory: it is a first contact again, but
    // nobody the household does not list is believed even then.
    rosa.core.health_forget_person(tom.clone()).await.unwrap();
    assert_eq!(
        problem_of(rosa.core.vault_of(&tom, HealthArea::Illness)),
        HealthProblem::NotAllowed
    );
}

/// N8: a listing that lost the grant does not take the key from the phone,
/// not even one that starts afresh and has no server to ask.
#[tokio::test]
async fn a_listing_without_the_grant_does_not_take_the_key_from_the_phone() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    listing(&rosa, |vaults| {
        for vault in vaults {
            vault.grant = None;
        }
    });
    let _ = rosa.core.sync().await;
    rosa.phone.http.honest();
    rosa.offline(true);
    assert_eq!(rosa.vault(&me, HealthArea::Illness).id, vault.id);
    let again = rosa.phone.start();
    again.health_unlock().unwrap();
    assert_eq!(
        again.vault_of(&me, HealthArea::Illness).unwrap().id,
        vault.id
    );
    assert_eq!(again.records(vault.id).unwrap().len(), 1);
}

/// N4: Ben starts over, and his old key still signs nothing: the roster
/// that follows Rosa's lists him without the right to keep, and a chain the
/// old key signs is not believed.
#[tokio::test]
async fn the_old_key_of_a_guardian_who_started_over_signs_nothing() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let (me, ben_id) = (rosa.id(), ben.id());
    let stolen = identity_of(&ben);
    ben.core.health_start_over().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    // Rosa even takes somebody out, which makes a new roster and key.
    rosa.core
        .health_unshare(tom.clone(), HealthArea::Illness, "nobody".to_owned())
        .await
        .unwrap();
    let handle = rosa.vault(&tom, HealthArea::Illness);
    assert_eq!(handle.epoch, 2);
    let readers = shown(&rosa, HealthArea::Illness, &tom).readers;
    let old = readers.iter().find(|r| r.person_id == ben_id).unwrap();
    assert!(!old.manages && old.needs_reshare);
    let mut chain = listed(&family, &rosa)
        .await
        .into_iter()
        .find(|v| v.id == handle.id)
        .unwrap();
    let key = VaultKey::from_bytes([0x99; 32]);
    let mine = identity_of(&rosa);
    extend(
        &mut chain,
        2,
        (&ben_id, &stolen),
        &[(&ben_id, stolen.public(), true), (&me, mine.public(), true)],
        &key,
        None,
        &me,
    );
    let id = handle.id.clone();
    listing(&rosa, move |vaults| {
        for held in vaults.iter_mut().filter(|v| v.id == id) {
            *held = chain.clone();
        }
    });
    rosa.core.sync().await.unwrap();
    assert!(shown(&rosa, HealthArea::Illness, &tom).problem.is_some());
    let now = rosa.vault(&tom, HealthArea::Illness);
    assert_eq!(now.epoch, 2);
    rosa.write(&now, "symptom", "fever");
    let _ = rosa.core.sync().await;
    assert!(
        !sent_ops(&rosa, &now.id)
            .iter()
            .any(|op| opened_with(&key, &now.id, op))
    );
}

/// N12 and N11 first: see below. N9: a vault the server lost (a backup from
/// before set-up) is not made a second time; the person's command makes it
/// again with the old entries.
#[tokio::test]
async fn setting_up_again_after_a_restore_leads_to_the_old_vaults_and_restoring_them_brings_the_entries_back()
 {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults; DELETE FROM identity_keys;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    assert_eq!(
        rosa.core.health_refresh().await.unwrap(),
        HealthState::NotSetUp
    );
    rosa.core.health_set_up().await.unwrap();
    // No second set of vaults: the old ones are there, missing on the server.
    let now = rosa.vault(&me, HealthArea::Illness);
    assert_eq!(now.id, vault.id);
    assert_eq!(
        shown(&rosa, HealthArea::Illness, &me).problem,
        Some(HealthProblem::Missing)
    );
    assert!(listed(&family, &rosa).await.is_empty());
    assert_eq!(rosa.notes(&vault), set(&["years of notes"]));
    // On the person's command they are made again, with the same ids.
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(
        listed(&family, &rosa).await.len(),
        5,
        "all five are there again"
    );
    assert_eq!(shown(&rosa, HealthArea::Illness, &me).problem, None);
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    // Another phone gets the entries from the server.
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Illness)),
        set(&["years of notes"])
    );
    // A vault that was let go of is not made again.
    assert!(rosa.core.health_restore_vaults(me).await.is_ok());
}

/// N9: a vault with several epochs, made again, keeps the older entries
/// readable, and a vault the person erased is not made again.
#[tokio::test]
async fn a_restored_vault_keeps_its_chain_and_an_erased_one_is_not_made_again() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "epoch one");
    rosa.core
        .health_share(me.clone(), HealthArea::Illness, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "epoch two");
    rosa.sync().await;
    let erased = rosa.vault(&me, HealthArea::Fitness).id;
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    let back = listed(&family, &rosa).await;
    // The erased vault itself is not made again; its area gets a new one.
    assert!(back.iter().all(|v| v.id != erased));
    assert!(back.iter().any(|v| v.id == vault.id && v.epochs.len() == 2));
    rosa.sync().await;
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert_eq!(
        two.notes(&two.vault(&me, HealthArea::Illness)),
        set(&["epoch one", "epoch two"])
    );
    // Ben reads the newest epoch with the grant made for him again.
    ben.core.health_refresh().await.unwrap();
    ben.sync().await;
    assert_eq!(
        ben.notes(&ben.vault(&me, HealthArea::Illness)),
        set(&["epoch one", "epoch two"])
    );
}

/// N10: a server built anew gives the same person another id; signing in
/// does not delete the last copy unasked.
#[tokio::test]
async fn signing_in_to_a_server_built_anew_does_not_delete_the_last_copy_unasked() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    rosa.write(&vault, "episode", "years of notes");
    let new = TestServer::start(&[("test", &family.provider)]).await;
    family.provider.set_user(TestUser::new("rosa", "Rosa"));
    new.claim().await;
    rosa.core.connect(new.url.clone()).await.unwrap();
    let error = family
        .try_sign_in(&rosa.core, "rosa", "Rosa")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        CoreError::HealthOfOther {
            name: "Rosa".to_owned()
        }
    );
    assert!(identity_kept(&rosa));
    assert_eq!(rosa.core.records(vault.id.clone()).unwrap().len(), 1);
    assert!(matches!(
        rosa.core.status().unwrap(),
        lafamilia_core::Status::SignedOut { .. }
    ));
    // The agreement is for one sign-in: it is used up, and so a second
    // person signing in is asked again.
    rosa.core.allow_health_wipe();
    family.sign_in(&rosa.core, "rosa", "Rosa").await;
    assert!(!identity_kept(&rosa));
    assert!(rosa.core.records(vault.id).unwrap().is_empty());
}

/// N15: recovering a new identity on a phone that remembers the vaults of
/// the old one asks who reads: it knows nothing of the new vaults.
#[tokio::test]
async fn recovering_a_new_identity_asks_who_reads() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    let paper = rosa.core.health_start_over().await.unwrap();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    back_up(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    restore(&family.server).await;
    let state = two.core.health_recover(paper).await.unwrap();
    assert!(matches!(
        state,
        HealthState::Unlocked {
            readers_checked: false,
            ..
        }
    ));
    let cycle = shown(&two, HealthArea::Cycle, &me);
    assert!(cycle.readers.iter().any(|r| r.person_id == ben.id()));
}

/// The held entry is judged against what a link brought: an old listing for
/// a vault the phone already knows to be newer is a step back.
#[tokio::test]
async fn what_the_old_phone_remembers_is_applied_to_an_entry_already_held() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let two = linked(&family, &rosa).await;
    two.sync().await;
    two.phone
        .secrets
        .values
        .lock()
        .unwrap()
        .remove("health_identity");
    two.core.health_lock();
    let old = listed(&family, &rosa).await;
    listing(&two, move |vaults| *vaults = old.clone());
    rosa.core
        .health_unshare(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!("not waiting")
    };
    rosa.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();
    assert_eq!(
        shown(&two, HealthArea::Cycle, &me).problem,
        Some(HealthProblem::WentBack)
    );
}

/// The server's clock was an hour ahead once: one record stamped then waits,
/// the others go on.
#[tokio::test]
async fn a_record_stamped_by_a_server_clock_that_was_ahead_waits_and_the_others_go_on() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, HealthArea::Illness);
    family.server.state.clock.advance(3600);
    rosa.sync().await;
    let first = rosa.write(&vault, "episode", "flu");
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    family.server.state.clock.advance(-3600);
    rosa.sync().await;
    rosa.put(&vault, &first, &[("note", "flu, over")]);
    let other = rosa.write(&vault, "episode", "another");
    rosa.write(&vault, "episode", "and another");
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (2, 0));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    assert_eq!(op_of(&rosa, &vault.id, &other).record, other);
    // It waits, also locked and unlocked again, and the next sync is calm.
    rosa.core.health_lock();
    rosa.core.health_unlock().unwrap();
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (0, 0));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
}

/// N11: a restore that no epoch shows: the phones send again what the
/// restored server lacks, and read it from the start.
#[tokio::test]
async fn after_a_restore_without_a_new_epoch_entries_of_others_are_read_and_own_ones_sent_again() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let vault = rosa.vault(&tom, HealthArea::Illness);
    let his = ben.vault(&tom, HealthArea::Illness);
    let id = vault.id.clone();
    for n in 0..3 {
        rosa.write(&vault, "intake", &format!("dose {n}"));
    }
    rosa.sync().await;
    // Back to the backup of last night, before those three.
    family
        .server
        .state
        .db
        .call(move |conn| {
            conn.execute("DELETE FROM vault_ops WHERE vault_id = ?1", [&id])?;
            conn.execute(
                "UPDATE vaults SET next_seq = 1, bytes = 0 WHERE id = ?1",
                [&id],
            )?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    ben.write(&his, "intake", "given by Ben");
    ben.sync().await;
    rosa.sync().await;
    rosa.sync().await;
    assert!(rosa.notes(&vault).contains("given by Ben"));
    assert_eq!(shown(&rosa, HealthArea::Illness, &tom).problem, None);
    // And the three that Rosa had are on the server again.
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    ben.sync().await;
    assert_eq!(
        ben.notes(&his),
        set(&["dose 0", "dose 1", "dose 2", "given by Ben"])
    );
}

/// N11 for the household's spaces too.
#[tokio::test]
async fn after_a_restore_the_household_spaces_get_what_they_lost_too() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.core.refresh_households().await.unwrap();
    ben.core.refresh_households().await.unwrap();
    let space = rosa.core.households().unwrap().remove(0).shared_space;
    let record = rosa.core.new_record_id().unwrap();
    rosa.core
        .set_field(
            space.clone(),
            record.clone(),
            "name".to_owned(),
            "\"milk\"".to_owned(),
        )
        .unwrap();
    rosa.sync().await;
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM changes;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.sync().await;
    assert_eq!(ben.core.records(space).unwrap().len(), 1);
}

/// N13 (core): an adult whom an admin made a child for a moment can have
/// their own vaults.
#[tokio::test]
async fn an_adult_who_was_made_a_child_for_a_moment_can_have_vaults_of_their_own() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.set_up().await;
    rosa.core.refresh_households().await.unwrap();
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .set_role(household.clone(), ben.id(), MemberRole::Child)
        .await
        .unwrap();
    rosa.core
        .health_set_up_child(ben.id(), Vec::new())
        .await
        .unwrap();
    rosa.core
        .set_role(household, ben.id(), MemberRole::Adult)
        .await
        .unwrap();
    ben.core.refresh_households().await.unwrap();
    ben.set_up().await;
    ben.core.health_refresh().await.unwrap();
    let own = ben.vault(&ben.id(), HealthArea::Illness);
    assert!(own.can_write);
    let record = ben.write(&own, "episode", "mine");
    ben.sync().await;
    assert_eq!(ben.notes(&own), set(&["mine"]));
    assert!(!record.is_empty());
}

/// N14 (core): an admin may remove the only keeper of a child's vaults.
#[tokio::test]
async fn an_admin_may_remove_the_only_keeper_of_a_childs_vaults() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.core.refresh_households().await.unwrap();
    ben.core.refresh_households().await.unwrap();
    rosa.set_up().await;
    ben.set_up().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Max")
        .unwrap()
        .person_id;
    ben.core.refresh_households().await.unwrap();
    ben.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    let refused = rosa
        .core
        .remove_member(household.clone(), ben.id(), false)
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        CoreError::Server { status: 409, ref code, .. } if code == "vaults_left_behind"
    ));
    // Ben may not decide that himself.
    assert!(matches!(
        ben.core
            .remove_member(household.clone(), ben.id(), true)
            .await,
        Err(CoreError::Server { status: 403, .. })
    ));
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
}

/// A repair is made at most three times a day for a vault, whatever the
/// server shows.
#[tokio::test]
async fn a_server_cannot_use_up_a_vaults_epochs_by_always_showing_the_same_old_state() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Cycle, ben.id())
        .await
        .unwrap();
    let start = rosa.vault(&me, HealthArea::Cycle).epoch;
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/epochs") {
            response.status = 204;
            response.body = Vec::new();
        } else if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut all: Vaults = serde_json::from_slice(&response.body).unwrap();
            for vault in &mut all.vaults {
                vault.epochs.truncate(1);
            }
            response.body = text(&all);
        }
        response
    });
    for _ in 0..6 {
        rosa.core.health_refresh().await.unwrap();
    }
    assert_eq!(rosa.vault(&me, HealthArea::Cycle).epoch, start + 3);
}

/// The request for a new recovery key that arrives late: the sheet that was
/// written down is not counted as written down any more.
struct Late {
    inner: Arc<common::Http>,
    hold: AtomicBool,
    held: Mutex<Option<HttpRequest>>,
}

#[async_trait::async_trait]
impl Transport for Late {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method == "POST"
            && request.url.ends_with("/v1/keys")
            && self.hold.swap(false, Ordering::Relaxed)
        {
            *self.held.lock().unwrap() = Some(request);
            return Err(TransportError::Failed {
                reason: "timed out".to_owned(),
            });
        }
        self.inner.send(request).await
    }
}

#[tokio::test]
async fn a_new_recovery_box_that_arrives_late_makes_the_old_sheet_unconfirmed() {
    let late: Arc<Mutex<Option<Arc<Late>>>> = Arc::default();
    let keep = late.clone();
    let (family, rosa) = Family::start_through(move |http| {
        let made = Arc::new(Late {
            inner: http,
            hold: AtomicBool::new(false),
            held: Mutex::default(),
        });
        *keep.lock().unwrap() = Some(made.clone());
        made
    })
    .await;
    let late = late.lock().unwrap().clone().unwrap();
    let paper = rosa.set_up().await;
    rosa.core.health_recovery_confirmed().unwrap();
    late.hold.store(true, Ordering::Relaxed);
    rosa.core.health_new_recovery_key().await.unwrap_err();
    let request = late.held.lock().unwrap().take().unwrap();
    assert_eq!(late.inner.send(request).await.unwrap().status, 200);
    rosa.core.health_refresh().await.unwrap();
    assert!(matches!(
        rosa.core.health_state().unwrap(),
        HealthState::Unlocked {
            recovery_confirmed: false,
            ..
        }
    ));
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    assert_eq!(
        problem_of(two.core.health_recover(paper).await),
        HealthProblem::WrongRecoveryKey
    );
}

/// N17: an area that was erased can be made again, without erasing the rest.
#[tokio::test]
async fn an_erased_area_is_made_again() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let old = rosa.vault(&me, HealthArea::Fitness);
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    let new = rosa.vault(&me, HealthArea::Fitness);
    assert_ne!(new.id, old.id);
    assert!(new.can_write);
    // The others were left alone.
    assert_eq!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .filter(|v| v.person_id == me)
            .count(),
        5
    );
}

/// A person set up before the migraine area existed has four vaults: the
/// fifth is made at the next unlocked refresh, and nothing else is touched.
#[tokio::test]
async fn a_person_without_the_migraine_vault_gets_it_at_the_next_refresh() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let fitness = rosa.vault(&me, HealthArea::Fitness);
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    assert_eq!(listed(&family, &rosa).await.len(), 4);
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    assert!(rosa.vault(&me, HealthArea::Migraine).can_write);
    assert_eq!(listed(&family, &rosa).await.len(), 5);
    assert_eq!(rosa.vault(&me, HealthArea::Fitness).id, fitness.id);
}

/// Two phones that refresh at once make one vault, not two.
#[tokio::test]
async fn two_phones_refreshing_at_once_make_one_migraine_vault() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    two.sync().await;
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Migraine)
        .await
        .unwrap();
    let (a, b) = tokio::join!(rosa.core.health_refresh(), two.core.health_refresh());
    a.unwrap();
    b.unwrap();
    rosa.sync().await;
    two.sync().await;
    rosa.core.health_refresh().await.unwrap();
    two.core.health_refresh().await.unwrap();
    assert_eq!(listed(&family, &rosa).await.len(), 5);
    assert_eq!(
        rosa.vault(&me, HealthArea::Migraine).id,
        two.vault(&me, HealthArea::Migraine).id
    );
}

/// Sharing the cycle diary does not open the migraine diary, nor the other
/// way round: each area has its own vault and its own readers.
#[tokio::test]
async fn sharing_cycle_does_not_open_migraine_and_the_other_way_round() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (rosa_id, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    ben.sync().await;
    assert!(ben.core.vault_of(&rosa_id, HealthArea::Cycle).is_ok());
    assert_eq!(
        problem_of(ben.core.vault_of(&rosa_id, HealthArea::Migraine)),
        HealthProblem::NotAllowed
    );
    rosa.core
        .health_unshare(rosa_id.clone(), HealthArea::Cycle, ben_id.clone())
        .await
        .unwrap();
    rosa.core
        .health_share(rosa_id.clone(), HealthArea::Migraine, ben_id.clone())
        .await
        .unwrap();
    ben.sync().await;
    assert!(ben.core.vault_of(&rosa_id, HealthArea::Migraine).is_ok());
    assert_eq!(
        problem_of(ben.core.vault_of(&rosa_id, HealthArea::Cycle)),
        HealthProblem::NotAllowed
    );
}

/// Deleted imported entries stay deleted, and a higher count of a day
/// updates the one record.
#[tokio::test]
async fn nothing_is_made_twice_of_what_a_health_service_delivers() {
    use lafamilia_core::{ImportedData, ImportedEntry};
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let weight = |source: &str| ImportedEntry {
        source: source.to_owned(),
        data: ImportedData::Weight {
            at: 1_700_000_000_000,
            grams: 70_000,
        },
    };
    let steps = |count: u32| ImportedEntry {
        source: "steps-2026-12-24".to_owned(),
        data: ImportedData::Steps {
            day: "2026-12-24".to_owned(),
            count,
        },
    };
    assert_eq!(
        rosa.core
            .fitness_import(me.clone(), vec![weight("w1"), steps(100)])
            .unwrap(),
        2
    );
    for count in [300, 900] {
        rosa.core
            .fitness_import(me.clone(), vec![steps(count)])
            .unwrap();
    }
    let records = |kind: &str| {
        let vault = rosa.vault(&me, HealthArea::Fitness);
        rosa.core
            .vault_records(&vault)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.fields.get("kind").and_then(Value::as_str) == Some(kind))
            .collect::<Vec<_>>()
    };
    assert_eq!(records("steps").len(), 1);
    assert_eq!(records("steps")[0].fields["count"], json!(900));
    // The person deletes the weight; the next import does not bring it back.
    let id = records("weight")[0].id.clone();
    rosa.core.delete_weight(me.clone(), id).unwrap();
    assert!(records("weight").is_empty());
    assert_eq!(
        rosa.core
            .fitness_import(me.clone(), vec![weight("w1")])
            .unwrap(),
        0
    );
    assert!(records("weight").is_empty());
    // Another source is another entry.
    assert_eq!(rosa.core.fitness_import(me, vec![weight("w2")]).unwrap(), 1);
}

// --- the third review -------------------------------------------------------

const ILL: HealthArea = HealthArea::Illness;

fn grant_key(vault: &Vault, who: &str, id: &Identity) -> VaultKey {
    lafamilia_crypto::open_grant(
        &URL_SAFE_NO_PAD
            .decode(vault.grant.as_ref().unwrap())
            .unwrap(),
        &GrantPlace {
            vault: &vault.id,
            epoch: vault.epochs.len() as u32,
            recipient: who,
        },
        id,
    )
    .unwrap()
    .1
}

/// Whether anything of the vault is shown to the person, and with what.
fn problems_of(member: &Member, person: &str) -> Vec<(Option<HealthArea>, Option<HealthProblem>)> {
    member
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|vault| vault.person_id == person)
        .map(|vault| (vault.area, vault.problem))
        .collect()
}

/// A guardian who left the household keeps nothing in the roster the repair
/// makes, so that neither he nor the server can sign the next one.
#[tokio::test]
async fn a_guardian_who_left_the_household_cannot_sign_the_next_roster() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (household, tom) = tom(&rosa, &ben).await;
    let (me, ben_id) = (rosa.id(), ben.id());
    let ben_identity = identity_of(&ben);
    rosa.core
        .remove_member(household, ben_id.clone(), false)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    let handle = rosa.vault(&tom, ILL);
    assert_eq!(handle.epoch, 2, "the repair made a key without Ben");
    let reader = shown(&rosa, ILL, &tom)
        .readers
        .into_iter()
        .find(|reader| reader.person_id == ben_id)
        .unwrap();
    assert!(!reader.manages, "Ben keeps nothing any more");
    let mut chain = listed(&family, &rosa)
        .await
        .into_iter()
        .find(|vault| vault.id == handle.id)
        .unwrap();
    let key = VaultKey::from_bytes([0x99; 32]);
    let mine = identity_of(&rosa);
    extend(
        &mut chain,
        2,
        (&ben_id, &ben_identity),
        &[
            (&ben_id, ben_identity.public(), true),
            (&me, mine.public(), true),
        ],
        &key,
        None,
        &me,
    );
    let id = handle.id.clone();
    listing(&rosa, move |vaults| {
        for held in vaults.iter_mut().filter(|vault| vault.id == id) {
            *held = chain.clone();
        }
    });
    rosa.core.health_refresh().await.unwrap();
    let now = rosa.vault(&tom, ILL);
    assert_eq!(now.epoch, 2, "a roster Ben signed is not taken");
    assert_eq!(
        shown(&rosa, ILL, &tom).problem,
        Some(HealthProblem::Untrusted)
    );
    rosa.write(&now, "symptom", "after Ben was removed");
    let _ = rosa.core.sync().await;
    assert!(
        sent_ops(&rosa, &now.id)
            .iter()
            .all(|op| !opened_with(&key, &now.id, op)),
        "nothing is sealed under a key that Ben and the server hold"
    );
}

/// A grant that is base64 but does not open, taken while the phone is
/// locked, costs nothing: the key that opened stays, and the problem shows.
#[tokio::test]
async fn a_garbled_grant_taken_while_locked_does_not_cost_the_key() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    rosa.core.health_lock();
    listing(&rosa, |vaults| {
        for vault in vaults {
            vault.grant = Some(URL_SAFE_NO_PAD.encode([1u8; 82]));
        }
    });
    let _ = rosa.core.sync().await;
    rosa.offline(true);
    rosa.core.health_unlock().unwrap();
    let again = rosa.vault(&me, ILL);
    assert!(again.can_write);
    assert_eq!(rosa.notes(&again), set(&["years of notes"]));
    assert_eq!(
        problems_of(&rosa, &me)
            .into_iter()
            .map(|(area, problem)| (area.is_some(), problem))
            .collect::<Vec<_>>(),
        vec![(true, Some(HealthProblem::Unreadable)); 5]
    );
    // The key is on disk, too.
    let restarted = rosa.phone.start();
    restarted.health_unlock().unwrap();
    assert!(restarted.vault_of(&me, ILL).is_ok());
}

/// A listing that opens after the phone was locked replaces the state held.
#[tokio::test]
async fn a_new_epoch_listed_while_locked_is_taken_when_it_opens() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    let two = linked(&_family, &rosa).await;
    two.sync().await;
    two.core.health_lock();
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let _ = two.core.sync().await;
    two.core.health_unlock().unwrap();
    let now = two.vault(&me, ILL);
    assert_eq!(now.epoch, 2, "the grant of the new epoch opened");
    assert_eq!(shown(&two, ILL, &me).problem, None);
    let _ = vault;
}

/// A new epoch whose grant the server withholds from one phone costs that
/// phone nothing it had, also when it is unlocked.
#[tokio::test]
async fn a_new_epoch_without_its_grant_keeps_the_older_keys() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    two.sync().await;
    assert_eq!(two.notes(&vault), set(&["years of notes"]));
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let id = vault.id.clone();
    listing(&two, move |vaults| {
        for held in vaults.iter_mut().filter(|vault| vault.id == id) {
            held.grant = None;
        }
    });
    two.core.health_refresh().await.unwrap();
    let kept = two.core.vault_of(&me, ILL).unwrap();
    assert_eq!(two.notes(&kept), set(&["years of notes"]));
    assert_eq!(
        shown(&two, ILL, &me).problem,
        Some(HealthProblem::NotAllowed)
    );
    let again = two.phone.start();
    two.offline(true);
    again.health_unlock().unwrap();
    assert!(again.vault_of(&me, ILL).is_ok(), "on disk, too");
}

/// A vault that does not open for the moment still counts as the first of
/// its area: a made-up second one does not take its place.
#[tokio::test]
async fn a_vault_that_does_not_open_still_holds_its_area_against_a_second() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    rosa.core
        .health_unshare(tom.clone(), ILL, ben.id())
        .await
        .unwrap();
    let true_one = rosa.vault(&tom, ILL).id;
    let key = VaultKey::from_bytes([0x99; 32]);
    let (bi, ri) = (identity_of(&ben), identity_of(&rosa));
    let (ben_id, me) = (ben.id(), rosa.id());
    let mut second = empty(FORGED, &tom);
    extend(
        &mut second,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true), (&me, ri.public(), true)],
        &key,
        None,
        &me,
    );
    rosa.core.health_lock();
    let t = true_one.clone();
    listing(&rosa, move |vaults| {
        for vault in vaults.iter_mut().filter(|vault| vault.id == t) {
            vault.grant = Some(URL_SAFE_NO_PAD.encode([1u8; 82]));
        }
        vaults.push(second.clone());
    });
    let _ = rosa.core.sync().await;
    rosa.core.health_unlock().unwrap();
    let now = rosa.vault(&tom, ILL);
    assert_eq!((now.id.as_str(), now.can_write), (true_one.as_str(), true));
    rosa.write(&now, "symptom", "fever");
    let _ = rosa.core.sync().await;
    assert!(sent_ops(&rosa, FORGED).is_empty());
}

/// A guardian who started over on a new phone gets the child's vaults back
/// once she is added again, and so does somebody who knows her new key.
#[tokio::test]
async fn a_guardian_who_started_over_on_a_new_phone_gets_the_childs_vaults_back() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let new = family.another_phone(&rosa).await;
    new.core.health_refresh().await.unwrap();
    new.core.refresh_households().await.unwrap();
    new.core.health_start_over().await.unwrap();
    ben.sync().await;
    ben.core
        .health_verify(new.core.health_verify_code().unwrap())
        .unwrap();
    ben.core
        .health_add_guardian(tom.clone(), new.id())
        .await
        .unwrap();
    new.core.health_refresh().await.unwrap();
    new.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    new.core.health_refresh().await.unwrap();
    assert!(new.vault(&tom, ILL).can_write);
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.core.refresh_households().await.unwrap();
    cy.set_up().await;
    cy.core.health_refresh().await.unwrap();
    cy.core
        .health_verify(new.core.health_verify_code().unwrap())
        .unwrap();
    ben.sync().await;
    ben.core
        .health_share(tom.clone(), ILL, cy.id())
        .await
        .unwrap();
    cy.core.health_refresh().await.unwrap();
    assert!(cy.core.vault_of(&tom, ILL).is_ok());
}

/// A child who becomes a teen can use the vaults they make themself, though
/// the parents' ones for the same area are listed too.
#[tokio::test]
async fn a_child_who_becomes_a_teen_can_use_their_own_vaults() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let kid = family.join(&rosa, "Kid", MemberRole::Child).await;
    rosa.core.refresh_households().await.unwrap();
    kid.core.refresh_households().await.unwrap();
    kid.set_up().await;
    let k = kid.id();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_set_up_child(k.clone(), vec![ben.id()])
        .await
        .unwrap();
    rosa.core
        .health_share(k.clone(), ILL, k.clone())
        .await
        .unwrap();
    kid.sync().await;
    kid.core.health_refresh().await.unwrap();
    assert!(!kid.vault(&k, ILL).can_write);
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .set_role(household, k.clone(), MemberRole::Teen)
        .await
        .unwrap();
    kid.sync().await;
    kid.core.health_refresh().await.unwrap();
    assert_eq!(listed(&family, &kid).await.len(), 6);
    assert!(kid.vault(&k, ILL).can_write, "their own diary is the vault");
}

/// After an honest restore the vault gets what every phone of the person
/// wrote, not only what this device did: entries and deletions.
#[tokio::test]
async fn after_a_restore_what_a_replaced_phone_wrote_is_sent_again() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "written on the old phone");
    rosa.sync().await;
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert!(two.notes(&vault).contains("written on the old phone"));
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch(
                "DELETE FROM vault_ops; UPDATE vaults SET next_seq = 1, bytes = 0;",
            )?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    two.write(&vault, "episode", "written on the new phone");
    two.sync().await;
    two.sync().await;
    let three = linked(&family, &two).await;
    three.sync().await;
    assert_eq!(
        three.notes(&vault),
        set(&["written on the old phone", "written on the new phone"])
    );
    // The whole vault lost, and brought back on command.
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    two.core.health_refresh().await.unwrap();
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    two.sync().await;
    two.sync().await;
    let four = linked(&family, &two).await;
    four.sync().await;
    assert!(
        four.notes(&four.vault(&me, ILL))
            .contains("written on the old phone")
    );
}

/// An entry that a replaced phone deleted stays deleted after a restore.
#[tokio::test]
async fn after_a_restore_an_entry_a_replaced_phone_deleted_stays_deleted() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    let two = linked(&family, &rosa).await;
    let record = two.write(&vault, "episode", "deleted later");
    two.sync().await;
    rosa.sync().await;
    rosa.core.vault_delete(&vault, &record).unwrap();
    rosa.sync().await;
    two.sync().await;
    assert!(two.notes(&vault).is_empty());
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch(
                "DELETE FROM vault_ops; UPDATE vaults SET next_seq = 1, bytes = 0;",
            )?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    two.sync().await;
    two.sync().await;
    let three = linked(&family, &two).await;
    three.sync().await;
    assert!(three.notes(&vault).is_empty());
}

/// A server restored at another address is noticed all the same.
#[tokio::test]
async fn a_restore_together_with_a_new_address_is_noticed() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let vault = rosa.vault(&tom, ILL);
    let id = vault.id.clone();
    for n in 0..3 {
        rosa.write(&vault, "intake", &format!("dose {n}"));
    }
    rosa.sync().await;
    family
        .server
        .state
        .db
        .call(move |conn| {
            conn.execute("DELETE FROM vault_ops WHERE vault_id = ?1", [&id])?;
            conn.execute(
                "UPDATE vaults SET next_seq = 1, bytes = 0 WHERE id = ?1",
                [&id],
            )?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    ben.write(&ben.vault(&tom, ILL), "intake", "given by Ben");
    ben.sync().await;
    let other = TestServer::start(&[("test", &family.provider)]).await;
    rosa.core.connect(other.url.clone()).await.unwrap();
    rosa.core.connect(family.server.url.clone()).await.unwrap();
    family.sign_in(&rosa.core, "rosa", "Rosa").await;
    rosa.core.health_unlock().unwrap();
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_unlock().unwrap();
    rosa.sync().await;
    assert!(rosa.notes(&vault).contains("given by Ben"));
    ben.sync().await;
    assert!(ben.notes(&ben.vault(&tom, ILL)).contains("dose 0"));
}

/// A made-up vault shown for the person's child one listing earlier than the
/// one Rosa signed does not become the vault: her own signature wins.
#[tokio::test]
async fn ones_own_signature_beats_a_made_up_vault_shown_one_listing_earlier() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let paper = rosa.core.health_new_recovery_key().await.unwrap();
    let true_one = rosa.vault(&tom, ILL).id;
    let key = VaultKey::from_bytes([0x99; 32]);
    let made_up = made_up_for(&tom, &rosa, &key);
    let two = family.another_phone(&rosa).await;
    two.core.health_refresh().await.unwrap();
    two.core.refresh_households().await.unwrap();
    let (first, child) = (made_up.clone(), tom.clone());
    listing(&two, move |vaults| {
        vaults.retain(|vault| vault.person_id != child);
        vaults.push(first.clone());
    });
    two.core.health_recover(paper).await.unwrap();
    listing(&two, move |vaults| vaults.push(made_up.clone()));
    two.core.health_refresh().await.unwrap();
    let now = two.vault(&tom, ILL);
    assert_eq!(now.id, true_one);
    two.write(&now, "symptom", "fever");
    let _ = two.core.sync().await;
    assert!(sent_ops(&two, FORGED).is_empty());
}

/// The server loses everything it holds of vaults and entries, and names its
/// data anew.
async fn lose_vaults(family: &Family) {
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
}

/// An area erased on one phone, and made anew, does not split the person's
/// phones: the other writes into the new vault at once, and what it wrote
/// into the old one on its way is copied over when it brings it back.
#[tokio::test]
async fn an_area_erased_on_one_phone_does_not_split_the_two_phones() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    two.sync().await;
    let old = two.vault(&me, HealthArea::Fitness);
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    two.write(&old, "workout", "written while the area was erased");
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    let (a, b) = (
        rosa.vault(&me, HealthArea::Fitness),
        two.vault(&me, HealthArea::Fitness),
    );
    assert_eq!(a.id, b.id, "the phones use the vault that is listed");
    assert_ne!(a.id, old.id);
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    assert!(
        two.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|vault| vault.problem.is_none()),
        "the lost one is let go of"
    );
    two.sync().await;
    rosa.sync().await;
    assert!(
        rosa.notes(&rosa.vault(&me, HealthArea::Fitness))
            .contains("written while the area was erased")
    );
    assert_eq!(
        listed(&family, &rosa).await.len(),
        5,
        "nothing was made beside it"
    );
    // Copying again changes nothing.
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    two.sync().await;
    assert_eq!(two.notes(&b).len(), 1);
}

/// Of a child's vaults the first accepted stays, and nothing is made beside a
/// listed one. The listed one is the second of its area, shown as `Untrusted`,
/// and a second vault is never what the lost one is copied into: the phone
/// refuses, keeps what it holds, and the person may let go of it.
#[tokio::test]
async fn a_childs_lost_vault_is_not_copied_into_a_listed_vault_that_is_the_second_of_its_area() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let old = rosa.vault(&tom, ILL);
    rosa.write(&old, "episode", "before the loss");
    rosa.sync().await;
    lose_vaults(&family).await;
    rosa.core.health_refresh().await.unwrap();
    ben.core.health_refresh().await.unwrap();
    ben.core.health_forget_vaults(tom.clone()).await.unwrap();
    ben.core
        .health_set_up_child(tom.clone(), vec![rosa.id()])
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(problems_of(&rosa, &tom).len(), 10, "five lost, five new");
    assert_eq!(
        problem_of(rosa.core.health_restore_vaults(tom.clone()).await),
        HealthProblem::Untrusted
    );
    assert_eq!(problems_of(&rosa, &tom).len(), 10, "nothing was let go of");
    assert_eq!(rosa.vault(&tom, ILL).id, old.id);
    assert_eq!(rosa.notes(&old), set(&["before the loss"]));
    assert_eq!(listed(&family, &ben).await.len(), 5, "nothing was made");
    // Letting go is the way out, and it is the person's.
    rosa.core.health_forget_vaults(tom.clone()).await.unwrap();
    assert_eq!(problems_of(&rosa, &tom).len(), 5);
}

/// A reader who has left the household does not keep the other areas from
/// coming back, and the one he held is made again without a key for him.
#[tokio::test]
async fn bringing_back_goes_on_when_a_reader_has_left_meanwhile() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    lose_vaults(&family).await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .remove_member(household, ben.id(), false)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(listed(&family, &rosa).await.len(), 5);
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    let fitness = shown(&rosa, HealthArea::Fitness, &me);
    let reader = fitness
        .readers
        .iter()
        .find(|reader| reader.person_id == ben.id())
        .unwrap();
    assert!(reader.needs_reshare && !reader.manages);
    assert!(fitness.problem.is_none());
    let three = linked(&family, &rosa).await;
    three.sync().await;
    assert!(three.notes(&vault).contains("years of notes"));
}

/// Un-sharing works on a vault the server lost, for when it is brought back.
#[tokio::test]
async fn a_reader_can_be_taken_out_of_a_vault_the_server_lost() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    rosa.sync().await;
    lose_vaults(&family).await;
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_unshare(me.clone(), HealthArea::Fitness, ben.id())
        .await
        .unwrap();
    assert_eq!(
        shown(&rosa, HealthArea::Fitness, &me).problem,
        Some(HealthProblem::Missing)
    );
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(listed(&family, &ben).await.len(), 0, "Ben holds nothing");
    assert_eq!(listed(&family, &rosa).await.len(), 5);
    assert!(shown(&rosa, HealthArea::Fitness, &me).readers.is_empty());
}

/// Signing out asks first, whatever the state of health is shown as: after a
/// restore from before the set-up it is `NotSetUp`, with the key still here.
#[tokio::test]
async fn signing_out_after_a_restore_from_before_set_up_asks_first() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let vault = rosa.vault(&rosa.id(), ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    family
        .server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults; DELETE FROM identity_keys;")?;
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
    let _ = rosa.core.sync().await;
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.core.health_state().unwrap(), HealthState::NotSetUp);
    assert!(matches!(
        rosa.core.sign_out().await,
        Err(CoreError::HealthOfOther { .. })
    ));
    assert!(identity_kept(&rosa));
    // The consent is for one sign-out.
    rosa.core.allow_health_wipe();
    rosa.core.sign_out().await.unwrap();
    assert!(!identity_kept(&rosa));
}

/// The consent to wipe ends with the sign-in it was given for: the same
/// person signing in after all does not leave it behind for the next one.
#[tokio::test]
async fn the_consent_to_wipe_ends_with_the_sign_in_it_was_given_for() {
    let (family, rosa, _ben) = rosa_and_ben().await;
    family
        .try_sign_in(&rosa.core, "ben", "Ben")
        .await
        .unwrap_err();
    rosa.core.allow_health_wipe();
    family.sign_in(&rosa.core, "rosa", "Rosa").await;
    assert!(identity_kept(&rosa));
    assert!(
        family.try_sign_in(&rosa.core, "ben", "Ben").await.is_err(),
        "asked again"
    );
    assert!(identity_kept(&rosa));
    // And a sign-out does not keep it either.
    rosa.core.allow_health_wipe();
    rosa.core.forget_server().await.unwrap();
    rosa.core.connect(family.server.url.clone()).await.unwrap();
    family.sign_in(&rosa.core, "rosa", "Rosa").await;
    assert!(
        !identity_kept(&rosa),
        "forgetting the server wiped it, on consent"
    );
}

/// A swapped person whose name has a character nobody sees is a changed key.
#[tokio::test]
async fn a_swapped_person_with_an_invisible_character_in_the_name_is_changed() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (me, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    let evil = Identity::generate().unwrap();
    let evil_key = evil.public().to_text();
    let real = ben_id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/households") && request.method == "GET" {
            let mut all: Households = serde_json::from_slice(&response.body).unwrap();
            for member in all.households.iter_mut().flat_map(|h| &mut h.members) {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                    member.name = "Ben\u{200b}".to_owned();
                }
            }
            response.body = text(&all);
        } else if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
            for member in &mut keys.members {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                    member.public_key = evil_key.clone();
                }
            }
            response.body = text(&keys);
        }
        response
    });
    rosa.core.refresh_households().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    let members = rosa.core.health_members().unwrap();
    assert_eq!(members[0].trust, KeyTrust::Changed);
    let error = rosa
        .core
        .health_share(me, HealthArea::Cycle, "someone-else".to_owned())
        .await
        .unwrap_err();
    assert_eq!(
        problem_of::<()>(Err(error)),
        HealthProblem::KeyChanged,
        "the phone seals no key for them"
    );
}

/// A server that names its data anew in every answer ends the sync with an
/// error after the first change, instead of keeping it busy for ever.
#[tokio::test]
async fn a_generation_that_always_changes_ends_the_sync() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "flu");
    rosa.sync().await;
    let n = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let count = n.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/sync") && response.status == 200 {
            let mut answer: SyncResponse = serde_json::from_slice(&response.body).unwrap();
            answer.generation = format!("{}", count.fetch_add(1, Ordering::Relaxed));
            response.body = text(&answer);
        }
        response
    });
    let out = tokio::time::timeout(std::time::Duration::from_secs(5), rosa.core.sync())
        .await
        .expect("the sync ends");
    assert!(matches!(out, Err(CoreError::Server { ref code, .. }) if code == "generation"));
    assert!(n.load(Ordering::Relaxed) < 20);
}

/// An area of a child's that was erased can be made again, and nothing is
/// made beside the vaults that are there.
#[tokio::test]
async fn an_erased_area_of_a_child_is_made_again() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    rosa.core
        .health_delete_vault(tom.clone(), ILL)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert!(rosa.core.vault_of(&tom, ILL).is_err());
    rosa.core
        .health_set_up_child(tom.clone(), vec![ben.id()])
        .await
        .unwrap();
    assert!(rosa.core.vault_of(&tom, ILL).unwrap().can_write);
    assert_eq!(problems_of(&rosa, &tom).len(), 5);
    assert_eq!(
        problem_of(
            rosa.core
                .health_set_up_child(tom.clone(), vec![ben.id()])
                .await
        ),
        HealthProblem::AlreadySetUp
    );
}

/// A vault that another keeper erased is not put back by the one who still
/// holds it: the server remembers, and the phone says so, but it keeps its
/// copy, which may be the last one. Letting go is the person's own step.
#[tokio::test]
async fn a_vault_another_keeper_erased_stays_on_the_phone_when_it_is_brought_back() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let old = rosa.vault(&tom, ILL);
    rosa.write(&old, "episode", "the last copy");
    ben.core
        .health_delete_vault(tom.clone(), ILL)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert!(problems_of(&rosa, &tom).contains(&(Some(ILL), Some(HealthProblem::Missing))));
    let error = rosa
        .core
        .health_restore_vaults(tom.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Server { ref code, .. } if code == "erased"));
    assert!(problems_of(&rosa, &tom).contains(&(Some(ILL), Some(HealthProblem::Missing))));
    assert_eq!(rosa.notes(&old), set(&["the last copy"]));
    rosa.core.health_forget_vaults(tom.clone()).await.unwrap();
    assert!(rosa.core.vault_of(&tom, ILL).is_err());
}

/// After `leave_vaults` another adult can set the child up, and the vaults
/// nobody reaches do not stand in the way.
#[tokio::test]
async fn after_leave_vaults_another_adult_can_set_the_child_up() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Max")
        .unwrap()
        .person_id;
    ben.core.refresh_households().await.unwrap();
    ben.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    assert!(rosa.core.vault_of(&max, ILL).unwrap().can_write);
}

/// A guardian who was taken out cannot put an erased vault back with the old
/// chain he holds: the server remembers its id.
#[tokio::test]
async fn a_removed_guardian_cannot_bring_an_erased_vault_back() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let old = listed(&family, &ben)
        .await
        .into_iter()
        .filter(|vault| vault.person_id == tom)
        .collect::<Vec<_>>();
    for area in [
        ILL,
        HealthArea::Fitness,
        HealthArea::Cycle,
        HealthArea::CycleForecast,
    ] {
        rosa.core
            .health_unshare(tom.clone(), area, ben.id())
            .await
            .unwrap();
        rosa.core
            .health_delete_vault(tom.clone(), area)
            .await
            .unwrap();
    }
    let ben_identity = identity_of(&ben);
    let one = &old[0];
    let key = grant_key(one, &ben.id(), &ben_identity);
    let place = GrantPlace {
        vault: &one.id,
        epoch: 1,
        recipient: &ben.id(),
    };
    let sealed = URL_SAFE_NO_PAD
        .encode(lafamilia_crypto::seal_grant(&key, 2, &place, ben_identity.public()).unwrap());
    let body = json!({"person_id": tom, "known": 0, "vaults": [{"id": one.id, "epochs": one.epochs,
        "grants": [{"person_id": ben.id(), "sealed": sealed}]}]});
    let answer = family
        .raw_json(&ben, "POST", "/v1/vaults", Some(body))
        .await;
    assert_eq!(answer.0, 409);
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap();
}

// --- the fourth review ------------------------------------------------------------

/// Ben was taken out of one area but keeps the others. With the server he shows
/// a vault of his own for that area and hides the true one. "Bring back" copies
/// into nothing he signed: it is refused, and the true vault stays.
#[tokio::test]
async fn bringing_back_is_refused_into_a_vault_a_removed_keeper_signed() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    rosa.core
        .health_unshare(tom.clone(), ILL, ben.id())
        .await
        .unwrap();
    let true_one = rosa.vault(&tom, ILL);
    rosa.write(&true_one, "symptom", "written after Ben was taken out");
    rosa.sync().await;
    let key = VaultKey::from_bytes([0x99; 32]);
    let (bi, ri) = (identity_of(&ben), identity_of(&rosa));
    let (ben_id, me) = (ben.id(), rosa.id());
    let mut second = empty(FORGED, &tom);
    extend(
        &mut second,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true), (&me, ri.public(), true)],
        &key,
        None,
        &me,
    );
    let t = true_one.id.clone();
    listing(&rosa, move |vaults| {
        vaults.retain(|vault| vault.id != t);
        vaults.push(second.clone());
    });
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.vault(&tom, ILL).id, true_one.id);
    assert_eq!(
        problem_of(rosa.core.health_restore_vaults(tom.clone()).await),
        HealthProblem::Untrusted
    );
    assert_eq!(
        rosa.vault(&tom, ILL).id,
        true_one.id,
        "nothing was let go of"
    );
    assert_eq!(
        rosa.notes(&true_one),
        set(&["written after Ben was taken out"])
    );
    let _ = rosa.core.sync().await;
    assert!(
        sent_ops(&rosa, FORGED)
            .iter()
            .all(|op| !opened_with(&key, FORGED, op)),
        "nothing was sealed under the key Ben and the server hold"
    );
}

/// The server alone: "Ben", checked, becomes another id with the server's key,
/// and a vault of that id, signed by it, is listed with it. Nobody the
/// household does not list is pinned, and the swapped person is a changed key
/// before Rosa shares.
#[tokio::test]
async fn a_vault_of_a_swapped_person_pins_nobody_and_sharing_is_refused() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (me, ben_id) = (rosa.id(), ben.id());
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    let evil = Identity::generate().unwrap();
    let evil_key = evil.public().to_text();
    let mine = identity_of(&rosa);
    let mut bait = empty(FORGED, "someone-else");
    extend(
        &mut bait,
        2,
        ("someone-else", &evil),
        &[
            ("someone-else", evil.public(), true),
            (&me, mine.public(), false),
        ],
        &VaultKey::from_bytes([0x99; 32]),
        None,
        &me,
    );
    bait.grant = None;
    let real = ben_id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/households") && request.method == "GET" {
            let mut all: Households = serde_json::from_slice(&response.body).unwrap();
            for member in all.households.iter_mut().flat_map(|h| &mut h.members) {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                }
            }
            response.body = text(&all);
        } else if request.url.ends_with("/v1/keys") && request.method == "GET" {
            let mut keys: Keys = serde_json::from_slice(&response.body).unwrap();
            for member in &mut keys.members {
                if member.person_id == real {
                    member.person_id = "someone-else".to_owned();
                    member.public_key = evil_key.clone();
                }
            }
            response.body = text(&keys);
        } else if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.push(bait.clone());
            response.body = text(&listing);
        }
        response
    });
    let _ = rosa.core.sync().await;
    let members = rosa.core.health_members().unwrap();
    assert_eq!(members[0].trust, KeyTrust::Changed, "not an unchecked key");
    assert!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .any(|vault| vault.person_id == "someone-else"
                && vault.problem == Some(HealthProblem::KeyChanged)),
        "the vault of the swapped person is not believed"
    );
    assert_eq!(
        problem_of(
            rosa.core
                .health_share(me.clone(), HealthArea::Cycle, "someone-else".to_owned())
                .await
        ),
        HealthProblem::KeyChanged
    );
    assert!(rosa.phone.http.sent_to("/epochs").is_empty());
}

/// A vault signed by somebody the household does not list is not believed at
/// first contact, and nobody is pinned for it.
#[tokio::test]
async fn a_vault_signed_by_somebody_the_household_does_not_list_is_not_believed() {
    let (_family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let stranger = Identity::generate().unwrap();
    let mine = identity_of(&rosa);
    let me = rosa.id();
    let mut bait = empty(FORGED, "nobody-at-all");
    extend(
        &mut bait,
        2,
        ("nobody-at-all", &stranger),
        &[
            ("nobody-at-all", stranger.public(), true),
            (&me, mine.public(), false),
        ],
        &VaultKey::from_bytes([0x99; 32]),
        None,
        &me,
    );
    listing(&rosa, move |vaults| vaults.push(bait.clone()));
    rosa.core.health_refresh().await.unwrap();
    assert!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .any(|vault| vault.person_id == "nobody-at-all"
                && vault.problem == Some(HealthProblem::Untrusted))
    );
    assert!(rosa.core.vault_of(&tom, ILL).is_ok());
}

/// Ben's phone is stolen, he starts over, and Rosa checks his new key. The
/// thief and the server sign a roster with the old key that names "eve", whose
/// key a made-up vault has put on the phone, and eve signs the next: nobody who
/// is no keeper of the vault vouches for the old key.
#[tokio::test]
async fn a_stolen_old_key_does_not_sign_again_through_a_pinned_stranger() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    let (me, ben_id) = (rosa.id(), ben.id());
    let stolen = identity_of(&ben);
    ben.core.health_start_over().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_verify(ben.core.health_verify_code().unwrap())
        .unwrap();
    let handle = rosa.vault(&tom, ILL);
    let mut chain = listed(&family, &rosa)
        .await
        .into_iter()
        .find(|v| v.id == handle.id)
        .unwrap();
    let mine = identity_of(&rosa);
    let eve = Identity::generate().unwrap();
    let (k1, key) = (
        VaultKey::from_bytes([0x98; 32]),
        VaultKey::from_bytes([0x99; 32]),
    );
    let mut bait = empty(FORGED, "nobody-at-all");
    extend(
        &mut bait,
        2,
        ("eve", &eve),
        &[("eve", eve.public(), true), (&me, mine.public(), false)],
        &k1,
        None,
        &me,
    );
    extend(
        &mut chain,
        2,
        (&ben_id, &stolen),
        &[
            (&ben_id, stolen.public(), true),
            ("eve", eve.public(), true),
            (&me, mine.public(), true),
        ],
        &k1,
        None,
        &me,
    );
    extend(
        &mut chain,
        2,
        ("eve", &eve),
        &[("eve", eve.public(), true), (&me, mine.public(), true)],
        &key,
        Some(&k1),
        &me,
    );
    let id = handle.id.clone();
    let b = bait.clone();
    listing(&rosa, move |vaults| {
        for held in vaults.iter_mut().filter(|v| v.id == id) {
            *held = chain.clone();
        }
        vaults.insert(0, b.clone());
    });
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_refresh().await.unwrap();
    let now = rosa.vault(&tom, ILL);
    assert_eq!(now.epoch, 1, "the forged epochs are not taken");
    assert_eq!(
        shown(&rosa, ILL, &tom).problem,
        Some(HealthProblem::KeyChanged)
    );
    rosa.write(&now, "symptom", "fever");
    let _ = rosa.core.sync().await;
    assert!(
        sent_ops(&rosa, &now.id)
            .iter()
            .all(|op| !opened_with(&key, &now.id, op))
    );
}

/// A server that hides a vault and then answers "erased" does not make the
/// phone delete the copy the person asked to bring back.
#[tokio::test]
async fn the_word_erased_does_not_delete_the_copy_on_the_phone() {
    let (_family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    let hidden = vault.id.clone();
    rosa.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.retain(|vault| vault.id != hidden);
            response.body = text(&listing);
        } else if request.url.ends_with("/v1/vaults") && request.method == "POST" {
            response.status = 409;
            response.body = text(&ErrorBody {
                code: "erased".to_owned(),
                reason: "this vault was erased".to_owned(),
            });
        }
        response
    });
    rosa.core.health_refresh().await.unwrap();
    let error = rosa
        .core
        .health_restore_vaults(me.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Server { ref code, .. } if code == "erased"));
    assert_eq!(rosa.notes(&vault), set(&["years of notes"]));
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(rosa.vault(&me, ILL).id, vault.id, "taken again");
    assert_eq!(rosa.notes(&vault), set(&["years of notes"]));
    assert!(
        problems_of(&rosa, &me)
            .iter()
            .all(|(_, found)| found.is_none())
    );
}

/// An honest server that lost the vaults: a reader who knows a vault's id makes
/// a vault of his own under it. The owner's "bring back" is not blocked: her
/// vault is made under a new id, and her entries are copied into it.
#[tokio::test]
async fn a_reader_who_took_the_id_of_a_lost_vault_does_not_block_the_owner() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    rosa.sync().await;
    lose_vaults(&family).await;
    let (bi, ben_id) = (identity_of(&ben), ben.id());
    let mut squat = empty(&vault.id, &ben_id);
    extend(
        &mut squat,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true)],
        &VaultKey::from_bytes([0x99; 32]),
        None,
        &ben_id,
    );
    let body = json!({"person_id": ben_id, "known": 0, "vaults": [{"id": squat.id,
        "epochs": squat.epochs, "grants": [{"person_id": ben_id, "sealed": squat.grant}]}]});
    let made = family
        .raw_json(&ben, "POST", "/v1/vaults", Some(body))
        .await;
    assert_eq!(made.0, 201, "{}", made.1);
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    let now = rosa.vault(&me, ILL);
    assert_ne!(now.id, vault.id, "made under a new id");
    assert_eq!(rosa.notes(&now), set(&["years of notes"]));
    assert!(
        problems_of(&rosa, &me)
            .iter()
            .all(|(_, found)| found.is_none())
    );
    rosa.sync().await;
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert_eq!(two.notes(&two.vault(&me, ILL)), set(&["years of notes"]));
    // Ben erases his; her vault, under the new id, is untouched. The readers
    // are not carried over: Ben holds nothing of hers.
    let gone = family
        .raw(&ben, "DELETE", &format!("/v1/vaults/{}", vault.id))
        .await;
    assert_eq!(gone.0, 204);
    rosa.sync().await;
    assert_eq!(rosa.notes(&rosa.vault(&me, ILL)), set(&["years of notes"]));
    assert!(
        listed(&family, &ben)
            .await
            .iter()
            .all(|held| held.person_id != me)
    );
}

/// The same, with the squatter's vault erased already: the id is Ben's to lose,
/// not Rosa's, and she makes her own vault again under it.
#[tokio::test]
async fn a_vault_id_another_person_erased_is_the_owners_to_bring_back() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "episode", "years of notes");
    rosa.sync().await;
    lose_vaults(&family).await;
    let (bi, ben_id) = (identity_of(&ben), ben.id());
    let mut squat = empty(&vault.id, &ben_id);
    extend(
        &mut squat,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true)],
        &VaultKey::from_bytes([0x99; 32]),
        None,
        &ben_id,
    );
    let body = json!({"person_id": ben_id, "known": 0, "vaults": [{"id": squat.id,
        "epochs": squat.epochs, "grants": [{"person_id": ben_id, "sealed": squat.grant}]}]});
    assert_eq!(
        family
            .raw_json(&ben, "POST", "/v1/vaults", Some(body))
            .await
            .0,
        201
    );
    let gone = family
        .raw(&ben, "DELETE", &format!("/v1/vaults/{}", vault.id))
        .await;
    assert_eq!(gone.0, 204);
    rosa.core.health_refresh().await.unwrap();
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(rosa.vault(&me, ILL).id, vault.id, "her own id again");
    assert_eq!(rosa.notes(&vault), set(&["years of notes"]));
    rosa.sync().await;
    let two = linked(&family, &rosa).await;
    two.sync().await;
    assert_eq!(two.notes(&two.vault(&me, ILL)), set(&["years of notes"]));
}

/// After an honest restore a reader's phone queues nothing of what others
/// wrote: the server would refuse all of it at every sync, one by one.
#[tokio::test]
async fn a_reader_queues_nothing_again_after_a_restore() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let vault = rosa.vault(&me, ILL);
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    for n in 0..60 {
        rosa.write(&vault, "symptom", &format!("n{n}"));
    }
    rosa.sync().await;
    ben.sync().await;
    assert_eq!(ben.notes(&vault).len(), 60);
    family
        .server
        .state
        .db
        .call(|conn| lafamilia_server::store::renew_generation(conn).map(drop))
        .await
        .unwrap();
    for _ in 0..3 {
        let before = ben.phone.http.sent.load(Ordering::Relaxed);
        let _ = ben.core.sync().await;
        let used = ben.phone.http.sent.load(Ordering::Relaxed) - before;
        assert!(used < 30, "{used} requests for a sync with nothing to send");
    }
    assert_eq!(ben.core.sync().await.unwrap().rejected, 0);
    // The keeper does send hers again.
    let _ = rosa.core.sync().await;
    assert!(!sent_ops(&rosa, &vault.id).is_empty());
}

/// A phone syncs while locked and takes in a newer epoch with an entry it
/// cannot open yet. The server then loses the vault: the newer state is not
/// thrown away, it opens at unlock, and bringing the vault back keeps it.
#[tokio::test]
async fn a_listing_not_opened_yet_is_kept_when_the_vault_goes_missing() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    two.sync().await;
    let vault = two.vault(&me, ILL);
    two.core.health_lock();
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    rosa.write(&vault, "episode", "under the new key");
    rosa.sync().await;
    two.sync().await;
    lose_vaults(&family).await;
    two.sync().await;
    two.core.health_unlock().unwrap();
    assert!(
        two.notes(&two.vault(&me, ILL))
            .contains("under the new key")
    );
    assert_eq!(shown(&two, ILL, &me).problem, Some(HealthProblem::Missing));
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    assert_eq!(shown(&two, ILL, &me).problem, None);
    let three = linked(&family, &two).await;
    three.sync().await;
    assert!(
        three
            .notes(&three.vault(&me, ILL))
            .contains("under the new key")
    );
}

/// A phone that opened epoch 2 and saw epoch 3 while locked does not build an
/// epoch 3 of its own from 2 when the server is set back to epoch 1: that would
/// give the reader who was taken out in 3 the new key.
#[tokio::test]
async fn a_repair_never_signs_from_an_older_state_than_the_phone_has_seen() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    back_up(&family.server).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    assert_eq!(two.vault(&me, ILL).epoch, 2);
    two.core.health_lock();
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.sync().await;
    restore(&family.server).await;
    two.sync().await;
    two.core.health_unlock().unwrap();
    two.core.health_refresh().await.unwrap();
    for _ in 0..2 {
        rosa.core.health_refresh().await.unwrap();
        two.core.health_refresh().await.unwrap();
    }
    // Whatever the repair made, nothing of epoch 3 or later is Ben's.
    for held in listed(&family, &ben).await {
        assert!(
            held.epochs.len() < 3,
            "Ben holds the key of epoch {}",
            held.epochs.len()
        );
    }
}

/// The server withholds the grant of the epoch without Ben from Rosa's second
/// phone. The phone knows of the removal, and sends nothing under the old key,
/// locked or unlocked; the problem stays on the vault at every listing.
#[tokio::test]
async fn a_vault_whose_newer_state_does_not_open_sends_nothing_locked_or_unlocked() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    ben.core.health_refresh().await.unwrap();
    let id = rosa.vault(&me, ILL).id;
    let bens = listed(&family, &ben)
        .await
        .into_iter()
        .find(|v| v.id == id)
        .unwrap();
    let old = grant_key(&bens, &ben.id(), &identity_of(&ben));
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let t = id.clone();
    listing(&two, move |vaults| {
        for held in vaults.iter_mut().filter(|vault| vault.id == t) {
            held.grant = None;
        }
    });
    two.core.health_refresh().await.unwrap();
    assert_eq!(
        shown(&two, ILL, &me).problem,
        Some(HealthProblem::NotAllowed)
    );
    two.write(
        &two.vault(&me, ILL),
        "symptom",
        "after the removal was known",
    );
    let _ = two.core.sync().await;
    assert!(sent_ops(&two, &id).is_empty(), "unlocked it waits");
    assert_eq!(
        shown(&two, ILL, &me).problem,
        Some(HealthProblem::NotAllowed),
        "and the problem stays at the next listing"
    );
    two.core.health_lock();
    let _ = two.core.sync().await;
    assert!(
        sent_ops(&two, &id)
            .iter()
            .all(|op| !opened_with(&old, &id, op)),
        "locked it sends nothing under the key Ben holds"
    );
    // Nor can a roster be signed from the older state.
    two.core.health_unlock().unwrap();
    assert!(
        two.core
            .health_unshare(me.clone(), ILL, "nobody".to_owned())
            .await
            .is_err()
    );
}

/// An entry written before the phone learned that somebody was taken out
/// waits; it goes out under the new key, from a locked phone not before it is
/// unlocked.
#[tokio::test]
async fn what_waits_is_sealed_with_the_newest_key_before_it_is_sent() {
    for locked in [false, true] {
        let (family, rosa, ben) = rosa_and_ben().await;
        let me = rosa.id();
        let two = linked(&family, &rosa).await;
        rosa.core
            .health_share(me.clone(), ILL, ben.id())
            .await
            .unwrap();
        two.sync().await;
        two.core.health_refresh().await.unwrap();
        ben.core.health_refresh().await.unwrap();
        let id = rosa.vault(&me, ILL).id;
        let bens = listed(&family, &ben)
            .await
            .into_iter()
            .find(|v| v.id == id)
            .unwrap();
        let old = grant_key(&bens, &ben.id(), &identity_of(&ben));
        two.write(&two.vault(&me, ILL), "symptom", "written on the train");
        rosa.core
            .health_unshare(me.clone(), ILL, ben.id())
            .await
            .unwrap();
        if locked {
            two.core.health_lock();
            two.sync().await;
            two.sync().await;
            assert!(sent_ops(&two, &id).is_empty(), "locked it waits");
            two.core.health_unlock().unwrap();
        }
        two.sync().await;
        let sent = sent_ops(&two, &id);
        assert!(!sent.is_empty() && sent.iter().all(|op| !opened_with(&old, &id, op)));
        // Both phones read it, the one that wrote it from its new sealing.
        rosa.sync().await;
        for phone in [&rosa, &two] {
            assert!(
                phone
                    .notes(&phone.vault(&me, ILL))
                    .contains("written on the train")
            );
        }
    }
}

/// The answer to bringing a vault back is lost, on a server whose data has no
/// new name: what the phone holds was queued before the request, so the vault
/// is not left empty.
#[tokio::test]
async fn a_lost_answer_to_bringing_back_leaves_the_entries_waiting() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let areas = [
        ILL,
        HealthArea::Fitness,
        HealthArea::Cycle,
        HealthArea::CycleForecast,
    ];
    for area in areas {
        rosa.write(&rosa.vault(&me, area), "episode", "years of notes");
    }
    rosa.sync().await;
    family
        .server
        .state
        .db
        .call(|conn| conn.execute_batch("DELETE FROM vaults;"))
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.phone.http.tamper(|request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "POST" {
            response.status = 502;
            response.body = b"{}".to_vec();
        }
        response
    });
    assert!(rosa.core.health_restore_vaults(me.clone()).await.is_err());
    rosa.phone.http.honest();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    rosa.sync().await;
    assert!(
        problems_of(&rosa, &me)
            .iter()
            .all(|(_, found)| found.is_none())
    );
    let three = linked(&family, &rosa).await;
    three.sync().await;
    let empty = areas
        .iter()
        .filter(|area| three.notes(&three.vault(&me, **area)).is_empty())
        .count();
    assert_eq!(empty, 0, "every area has its entries");
}

/// An admin who could read the vaults of a removed sole keeper sets the child up
/// all the same, and may erase what nobody reaches; somebody who is not an admin
/// of the child's household may not.
#[tokio::test]
async fn an_admin_who_reads_stranded_vaults_sets_the_child_up_and_erases_them() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Max")
        .unwrap()
        .person_id;
    ben.core.refresh_households().await.unwrap();
    ben.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    ben.core
        .health_share(max.clone(), ILL, rosa.id())
        .await
        .unwrap();
    rosa.sync().await;
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    assert_eq!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .filter(|vault| vault.stranded)
            .map(|vault| (vault.person_id.clone(), vault.area))
            .collect::<Vec<_>>(),
        [(max.clone(), Some(ILL))]
    );
    assert_eq!(
        problem_of(rosa.core.health_erase_stranded(ben.id()).await),
        HealthProblem::NotAllowed,
        "only for the people of a household of hers"
    );
    rosa.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    assert!(rosa.core.vault_of(&max, ILL).unwrap().can_write);
    assert_eq!(
        problems_of(&rosa, &max).len(),
        6,
        "one stranded she reads, five new"
    );
    assert_eq!(
        problem_of(ben.core.health_erase_stranded(max.clone()).await),
        HealthProblem::NotAllowed
    );
    rosa.core.health_erase_stranded(max.clone()).await.unwrap();
    assert_eq!(problems_of(&rosa, &max).len(), 5);
    assert_eq!(listed(&family, &rosa).await.len(), 10, "hers and Max's");
    assert!(rosa.core.vault_of(&max, ILL).unwrap().can_write);
    // Nothing is left to erase.
    assert!(
        rosa.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|v| !v.stranded)
    );
    rosa.core.health_erase_stranded(max).await.unwrap();
}

/// Entries of the lost vault that do not open stop the copying: the lost vault
/// stays, with them. The phone took in an entry of a newer epoch while locked,
/// and the server withholds the grant that would open it.
#[tokio::test]
async fn entries_of_the_lost_vault_that_do_not_open_stop_the_copy_and_the_lost_vault_stays() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    two.sync().await;
    let old = two.vault(&me, ILL);
    let id = old.id.clone();
    listing(&two, move |vaults| {
        for held in vaults.iter_mut().filter(|vault| vault.id == id) {
            if held.epochs.len() > 1 {
                held.grant = None;
            }
        }
    });
    two.core.health_lock();
    rosa.core
        .health_unshare(me.clone(), ILL, "nobody".to_owned())
        .await
        .unwrap();
    rosa.write(&old, "episode", "under the new key");
    rosa.sync().await;
    two.sync().await;
    rosa.core
        .health_delete_vault(me.clone(), ILL)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    two.sync().await;
    two.core.health_unlock().unwrap();
    two.core.health_refresh().await.unwrap();
    let out = two.core.health_restore_vaults(me.clone()).await;
    assert_eq!(problem_of(out), HealthProblem::Unreadable);
    assert!(
        problems_of(&two, &me)
            .iter()
            .any(|(_, found)| *found == Some(HealthProblem::Missing)),
        "the lost vault stays"
    );
}

/// Another guardian erased an area and made it anew. Rosa's phone still uses
/// the lost one, so taking Ben out changes both it and the listed one, where
/// Ben still held the key; what is brought back goes into a vault that Ben no
/// longer opens.
#[tokio::test]
async fn taking_somebody_out_while_a_vault_is_missing_takes_him_out_of_the_listed_one_too() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    ben.core
        .health_delete_vault(tom.clone(), ILL)
        .await
        .unwrap();
    ben.core
        .health_set_up_child(tom.clone(), vec![rosa.id()])
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_unshare(tom.clone(), ILL, ben.id())
        .await
        .unwrap();
    assert!(
        shown(&rosa, ILL, &tom).readers.is_empty(),
        "out of the lost one"
    );
    rosa.write(&rosa.vault(&tom, ILL), "symptom", "not for Ben");
    rosa.core.health_restore_vaults(tom.clone()).await.unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    let heard = ben
        .core
        .vault_of(&tom, ILL)
        .map(|vault| ben.notes(&vault))
        .unwrap_or_default();
    assert!(!heard.contains("not for Ben"));
    let theirs = listed(&family, &ben).await;
    assert!(
        theirs
            .iter()
            .filter(|held| held.person_id == tom)
            .all(|held| held.epochs.len() < 2),
        "Ben holds no key of the vault she wrote into"
    );
    assert!(shown(&rosa, ILL, &tom).readers.is_empty());
}

// --- the fifth look ------------------------------------------------------------
// Each test turns a proof of the fifth review round: what it showed to happen
// must not happen now.

const VAULT_TABLES: [&str; 5] = [
    "vaults",
    "vault_epochs",
    "vault_holders",
    "vault_ops",
    "erased_vaults",
];

/// A backup of everything the server holds of vaults, entries included.
async fn back_up_all(server: &TestServer) {
    server
        .state
        .db
        .call(|conn| {
            for table in VAULT_TABLES {
                conn.execute_batch(&format!(
                    "DROP TABLE IF EXISTS full_{table}; CREATE TABLE full_{table} AS SELECT * FROM {table};"
                ))?;
            }
            Ok(())
        })
        .await
        .unwrap();
}

/// An honest restore of it, with the new name a restore gives the data.
async fn restore_all(server: &TestServer) {
    server
        .state
        .db
        .call(|conn| {
            conn.execute_batch("DELETE FROM vaults; DELETE FROM erased_vaults;")?;
            for table in VAULT_TABLES {
                conn.execute_batch(&format!("INSERT INTO {table} SELECT * FROM full_{table};"))?;
            }
            lafamilia_server::store::renew_generation(conn).map(drop)
        })
        .await
        .unwrap();
}

async fn everybody_refreshes(phones: &[&Member]) {
    for _ in 0..2 {
        for phone in phones {
            let _ = phone.core.refresh_households().await;
            let _ = phone.core.health_refresh().await;
            let _ = phone.core.sync().await;
        }
    }
}

/// After a restore the phone sends the epochs the server lost. If that request
/// does not get through, it is tried again, also after the app was started
/// anew.
#[tokio::test]
async fn a_repair_that_did_not_get_through_is_tried_again_when_the_network_is_back() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    back_up_all(&family.server).await;
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "symptom", "before the restore");
    rosa.sync().await;
    restore_all(&family.server).await;
    rosa.phone.http.rewrite(|request| {
        if request.url.ends_with("/epochs") {
            request.url = "http://127.0.0.1:1/none".to_owned();
        }
    });
    let _ = rosa.core.health_refresh().await;
    rosa.phone.http.honest();
    let again = rosa.phone.start();
    again.health_unlock().unwrap();
    for _ in 0..3 {
        again.health_refresh().await.unwrap();
        again.sync().await.unwrap();
    }
    let rosa = Member {
        core: again,
        ..rosa
    };
    assert_eq!(shown(&rosa, ILL, &me).problem, None);
    rosa.write(&vault, "symptom", "after the restore");
    rosa.sync().await;
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0, "everything is sent");
    assert!(
        !listed(&family, &ben).await.iter().any(|v| v.id == vault.id),
        "Ben, taken out, holds nothing on the server"
    );
}

/// A guardian who joined and was added after the backup is no keeper of the
/// restored server's chain, but of a roster in the middle of the one the phone
/// sends. Only the last roster decides.
#[tokio::test]
async fn a_guardian_added_after_the_backup_does_not_block_the_repair() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    back_up_all(&family.server).await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.set_up().await;
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    rosa.core
        .health_add_guardian(tom.clone(), cy.id())
        .await
        .unwrap();
    let vault = rosa.vault(&tom, ILL);
    rosa.write(&vault, "symptom", "fever");
    rosa.sync().await;
    ben.sync().await;
    // The restored server knows nothing of Cy.
    let gone = cy.id();
    family
        .server
        .state
        .db
        .call(move |conn| conn.execute("DELETE FROM members WHERE person_id = ?1", [gone]))
        .await
        .unwrap();
    restore_all(&family.server).await;
    everybody_refreshes(&[&rosa, &ben]).await;
    for phone in [&rosa, &ben] {
        assert_eq!(shown(phone, ILL, &tom).problem, None);
    }
    assert!(rosa.notes(&vault).contains("fever"));
    rosa.write(&vault, "symptom", "better");
    everybody_refreshes(&[&rosa, &ben]).await;
    assert!(ben.notes(&ben.vault(&tom, ILL)).contains("better"));
}

/// What "bring back" copied waits in the slot of another phone. When somebody
/// is taken out before it is sent, it is sealed anew first.
#[tokio::test]
async fn copied_entries_in_the_slot_of_another_phone_are_sealed_anew_before_they_are_sent() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let lost = rosa.vault(&me, ILL);
    let record = rosa.write(&lost, "symptom", "written before");
    rosa.sync().await;
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    rosa.core
        .health_delete_vault(me.clone(), ILL)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let new = rosa.vault(&me, ILL).id;
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    let bens = listed(&family, &ben)
        .await
        .into_iter()
        .find(|v| v.id == new)
        .unwrap();
    let old = grant_key(&bens, &ben.id(), &identity_of(&ben));
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.sync().await;
    assert_eq!(two.vault(&me, ILL).epoch, 3, "the phone knows Ben is out");
    let op = op_of(&two, &new, &record);
    assert!(
        !opened_with(&old, &new, &op),
        "not sent under the key Ben has"
    );
}

/// The server passes a new epoch on with a wrong box of the previous key. The
/// older keys stay on the phone, and what waits is not sent under the old key.
#[tokio::test]
async fn a_wrong_box_does_not_cost_the_older_keys_or_send_under_the_old_key() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    rosa.write(&rosa.vault(&me, ILL), "symptom", "old entry");
    everybody_refreshes(&[&rosa, &two, &ben]).await;
    let id = rosa.vault(&me, ILL).id;
    let bens = listed(&family, &ben)
        .await
        .into_iter()
        .find(|v| v.id == id)
        .unwrap();
    let old = grant_key(&bens, &ben.id(), &identity_of(&ben));
    let handle = two.vault(&me, ILL);
    let record = two.write(&handle, "symptom", "written on the train");
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let wrong = seal_previous(
        &VaultKey::from_bytes([1; 32]),
        &VaultKey::from_bytes([2; 32]),
        &id,
        3,
    )
    .unwrap();
    let v = id.clone();
    listing(&two, move |vaults| {
        for vault in vaults.iter_mut().filter(|x| x.id == v) {
            vault.epochs[2].previous = Some(URL_SAFE_NO_PAD.encode(&wrong));
        }
    });
    two.core.health_lock();
    two.sync().await;
    two.core.health_unlock().unwrap();
    two.sync().await;
    assert_eq!(
        shown(&two, ILL, &me).problem,
        Some(HealthProblem::Unreadable)
    );
    assert!(sent_ops(&two, &id).iter().all(|op| op.record != record));
    // After the next lock the older entries are still there.
    two.core.health_lock();
    two.core.health_unlock().unwrap();
    assert_eq!(
        two.notes(&handle),
        set(&["old entry", "written on the train"])
    );
    // Once the server shows the true box, the entry goes out, and not under
    // the key Ben has.
    two.phone.http.honest();
    two.core.health_refresh().await.unwrap();
    two.sync().await;
    assert_eq!(shown(&two, ILL, &me).problem, None);
    let op = op_of(&two, &id, &record);
    assert!(!opened_with(&old, &id, &op), "not under Ben's key");
}

/// Honest server, honest people. Rosa erases what she shared with Ben and
/// begins anew, for herself. The server is restored from before. On her other
/// phone the old vault is listed again, and "bring back" would copy the new,
/// private entries into the vault Ben reads: it is refused with its own
/// problem, writes wait in the vault that stays, and taking Ben out is the way
/// to bring it back.
#[tokio::test]
async fn bringing_back_never_hands_private_entries_to_a_former_reader() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let old = rosa.vault(&me, ILL).id;
    everybody_refreshes(&[&rosa, &two, &ben]).await;
    back_up_all(&family.server).await;
    rosa.core
        .health_delete_vault(me.clone(), ILL)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    let private = rosa.vault(&me, ILL);
    assert_ne!(private.id, old);
    rosa.write(&private, "symptom", "for nobody but me");
    everybody_refreshes(&[&rosa, &two]).await;
    assert_eq!(two.vault(&me, ILL).id, private.id);
    restore_all(&family.server).await;
    let _ = two.core.sync().await;
    let _ = two.core.health_refresh().await;
    // The vault with the readers is listed again, and is not the vault.
    let shown_old = || {
        two.core
            .health_vaults()
            .unwrap()
            .into_iter()
            .find(|v| v.problem == Some(HealthProblem::MoreReaders))
    };
    assert!(
        shown_old().is_some(),
        "the old vault says why it is not used"
    );
    assert_eq!(two.vault(&me, ILL).id, private.id, "writes stay in the new");
    two.write(&two.vault(&me, ILL), "symptom", "still for nobody but me");
    assert_eq!(
        problem_of(two.core.health_restore_vaults(me.clone()).await),
        HealthProblem::MoreReaders
    );
    two.sync().await;
    everybody_refreshes(&[&ben]).await;
    let bens = ben.vault(&me, ILL);
    assert!(!ben.notes(&bens).contains("for nobody but me"));
    assert!(!ben.notes(&bens).contains("still for nobody but me"));
    // The way out: take Ben out, then bring back.
    two.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(two.vault(&me, ILL).id, old, "the old vault is the vault");
    assert!(shown(&two, ILL, &me).readers.is_empty());
    assert!(
        two.notes(&two.vault(&me, ILL))
            .contains("for nobody but me")
    );
}

/// "Bring back" is told that the id is taken, and while the new vault is made
/// the server hides it and shows an erased one that Ben kept. A phone
/// recovered from paper does not know that it was erased: nothing is copied
/// into a vault it did not make.
#[tokio::test]
async fn restoring_under_a_new_id_copies_only_into_the_vault_it_just_made() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    let paper = rosa.set_up().await;
    ben.set_up().await;
    everybody_refreshes(&[&rosa, &ben]).await;
    let (_, tom) = tom(&rosa, &ben).await;
    let erased = rosa.vault(&tom, ILL).id;
    let old = listed(&family, &rosa)
        .await
        .into_iter()
        .find(|v| v.id == erased)
        .unwrap();
    rosa.core
        .health_delete_vault(tom.clone(), ILL)
        .await
        .unwrap();
    rosa.core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap();
    let lost = rosa.vault(&tom, ILL).id;
    rosa.write(&rosa.vault(&tom, ILL), "symptom", "after Ben");
    rosa.sync().await;
    let new = family.another_phone(&rosa).await;
    new.core.health_refresh().await.unwrap();
    new.core.health_recover(paper).await.unwrap();
    everybody_refreshes(&[&new]).await;
    assert_eq!(new.vault(&tom, ILL).id, lost);
    let (bi, ri, ben_id, me) = (identity_of(&ben), identity_of(&rosa), ben.id(), rosa.id());
    let k1 = grant_key(&old, &me, &ri);
    let key = VaultKey::from_bytes([0x99; 32]);
    let mut forked = old.clone();
    extend(
        &mut forked,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true), (&me, ri.public(), true)],
        &key,
        Some(&k1),
        &me,
    );
    let known: BTreeSet<String> = listed(&family, &rosa)
        .await
        .into_iter()
        .map(|v| v.id)
        .collect();
    let made = Arc::new(AtomicBool::new(false));
    let l = lost.clone();
    new.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing
                .vaults
                .retain(|v| v.id != l && known.contains(&v.id));
            if made.load(Ordering::Relaxed) {
                listing.vaults.push(forked.clone());
            }
            response.body = text(&listing);
        } else if request.url.ends_with("/v1/vaults") && request.method == "POST" {
            let body = String::from_utf8_lossy(request.body.as_ref().unwrap()).into_owned();
            if body.contains(&l) {
                response.status = 409;
                response.body = text(&ErrorBody {
                    code: "vault_id_taken".to_owned(),
                    reason: String::new(),
                });
            } else {
                made.store(true, Ordering::Relaxed);
                response.status = 201;
                response.body = Vec::new();
            }
        }
        response
    });
    new.core.health_refresh().await.unwrap();
    assert!(new.core.health_restore_vaults(tom.clone()).await.is_err());
    let _ = new.core.sync().await;
    assert!(
        sent_ops(&new, &erased)
            .iter()
            .all(|op| !opened_with(&key, &erased, op)),
        "nothing goes out under the key of a vault this phone did not make"
    );
}

/// A phone that was linked remembers the vaults it was told of. The server
/// hides the true one from it and lists one that Ben, taken out of this area
/// only, made with it: that vault does not take the place of the one that is
/// missing, and nothing is written into it.
#[tokio::test]
async fn a_linked_phone_does_not_let_a_vault_it_was_told_of_be_replaced_unnoticed() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    rosa.core
        .health_unshare(tom.clone(), ILL, ben.id())
        .await
        .unwrap();
    let true_one = rosa.vault(&tom, ILL).id;
    let two = family.another_phone(&rosa).await;
    let key = VaultKey::from_bytes([0x99; 32]);
    let (bi, ri, ben_id, me) = (identity_of(&ben), identity_of(&rosa), ben.id(), rosa.id());
    let mut made_up = empty(FORGED, &tom);
    extend(
        &mut made_up,
        2,
        (&ben_id, &bi),
        &[(&ben_id, bi.public(), true), (&me, ri.public(), true)],
        &key,
        None,
        &me,
    );
    let hidden = true_one.clone();
    listing(&two, move |vaults| {
        vaults.retain(|v| v.id != hidden);
        vaults.push(made_up.clone());
    });
    two.core.health_refresh().await.unwrap();
    let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
        panic!("not waiting")
    };
    rosa.core.health_approve_link(qr).await.unwrap();
    two.core.health_poll_link().await.unwrap();
    let _ = two.core.health_refresh().await;
    let seen = problems_of(&two, &tom);
    assert!(
        seen.iter()
            .any(|(_, problem)| *problem == Some(HealthProblem::Missing)),
        "the vault it was told of is shown as missing: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|(_, problem)| *problem == Some(HealthProblem::Untrusted)),
        "the one the server made up is not used: {seen:?}"
    );
    assert!(two.core.vault_of(&tom, ILL).is_err(), "nothing to write to");
    let _ = two.core.sync().await;
    assert!(sent_ops(&two, FORGED).is_empty());
    // The server shows the true vault again: it is the vault.
    two.phone.http.honest();
    two.core.health_refresh().await.unwrap();
    assert_eq!(two.vault(&tom, ILL).id, true_one);
    assert_eq!(shown(&two, ILL, &tom).problem, None);
}

/// Honest server, two honest phones of one person. One had not seen the last
/// change when the server was restored, and repairs first. The other phone's
/// vault is a fork of what the server shows, and it brings its entries over
/// instead of having to forget them.
#[tokio::test]
async fn the_phone_that_repaired_second_takes_the_listed_chain_over_with_its_entries() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    back_up_all(&family.server).await;
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    rosa.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    let vault = rosa.vault(&me, ILL);
    rosa.write(&vault, "symptom", "seen by the first phone only");
    rosa.sync().await;
    restore_all(&family.server).await;
    everybody_refreshes(&[&two, &rosa]).await;
    everybody_refreshes(&[&two, &rosa]).await;
    assert_eq!(shown(&two, ILL, &me).problem, None);
    assert_eq!(
        shown(&rosa, ILL, &me).problem,
        Some(HealthProblem::WentBack)
    );
    assert!(rosa.core.waiting_edits().unwrap() > 0);
    // Ben reads the listed state again, and nothing of the first phone's
    // goes into it while he does.
    assert!(!shown(&two, ILL, &me).readers.is_empty());
    assert_eq!(
        problem_of(rosa.core.health_restore_vaults(me.clone()).await),
        HealthProblem::MoreReaders
    );
    assert_eq!(
        shown(&rosa, ILL, &me).problem,
        Some(HealthProblem::WentBack)
    );
    two.core
        .health_unshare(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    everybody_refreshes(&[&two, &rosa]).await;
    assert_eq!(shown(&rosa, ILL, &me).problem, None);
    assert_eq!(rosa.vault(&me, ILL).id, vault.id, "the same vault goes on");
    assert!(
        rosa.notes(&rosa.vault(&me, ILL))
            .contains("seen by the first phone only")
    );
    assert!(
        two.notes(&two.vault(&me, ILL))
            .contains("seen by the first phone only")
    );
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    // Nothing of it is under a key that Ben holds.
    let bens = listed(&family, &ben).await;
    assert!(bens.iter().all(|v| v.id != vault.id), "Ben holds nothing");
}

/// Honest server. Both guardians start over; somebody who read the child's
/// entries accepts both new keys, and the new vaults open without anything
/// else to do: the old memory had two keepers, and both have another key now.
#[tokio::test]
async fn a_reader_who_accepts_the_new_keys_of_both_guardians_who_started_over_reads_on() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.set_up().await;
    let (_, tom) = tom(&rosa, &ben).await;
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    rosa.core
        .health_share(tom.clone(), ILL, cy.id())
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    assert!(cy.core.vault_of(&tom, ILL).is_ok());
    rosa.core.health_start_over().await.unwrap();
    ben.core.health_start_over().await.unwrap();
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    let accept = |who: &Member, of: &Member| {
        who.core
            .health_verify(of.core.health_verify_code().unwrap())
            .unwrap();
    };
    accept(&rosa, &ben);
    rosa.core
        .health_set_up_child(tom.clone(), vec![ben.id()])
        .await
        .unwrap();
    rosa.core
        .health_share(tom.clone(), ILL, cy.id())
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &cy]).await;
    // Accepting one of them is not enough, the other one still stands for the
    // old vaults.
    accept(&cy, &rosa);
    everybody_refreshes(&[&cy]).await;
    assert!(cy.core.vault_of(&tom, ILL).is_err());
    accept(&cy, &ben);
    everybody_refreshes(&[&cy]).await;
    assert_eq!(shown(&cy, ILL, &tom).problem, None);
    let record = rosa.write(&rosa.vault(&tom, ILL), "symptom", "after both started over");
    everybody_refreshes(&[&rosa, &cy]).await;
    assert!(
        cy.notes(&cy.vault(&tom, ILL))
            .contains("after both started over")
    );
    let _ = record;
}

/// Honest server. The only guardian left, the admin sets the child up anew
/// with somebody who read before. On that phone the new vaults are refused,
/// the memory of the old ones is what refuses them. Forgetting the person
/// lets go of that memory and of the old vaults, and the new ones are taken;
/// "delete from this phone" afterwards does not bar them.
#[tokio::test]
async fn a_new_guardian_who_read_before_gets_the_vaults_made_anew_by_forgetting_the_person() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let cy = family.join(&rosa, "Cy", MemberRole::Adult).await;
    cy.set_up().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|m| m.name == "Max")
        .unwrap()
        .person_id;
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    ben.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    ben.core
        .health_share(max.clone(), ILL, cy.id())
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &ben, &cy]).await;
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &cy]).await;
    rosa.core
        .health_set_up_child(max.clone(), vec![cy.id()])
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &cy]).await;
    cy.core
        .health_verify(rosa.core.health_verify_code().unwrap())
        .unwrap();
    everybody_refreshes(&[&cy]).await;
    assert!(
        problems_of(&cy, &max)
            .iter()
            .any(|(_, p)| *p == Some(HealthProblem::Untrusted)),
        "refused for the memory of the old ones"
    );
    cy.core.health_forget_person(max.clone()).await.unwrap();
    // What the app does next, with the same switch.
    cy.core.health_forget_vaults(max.clone()).await.unwrap();
    everybody_refreshes(&[&rosa, &cy]).await;
    for area in [HealthArea::Fitness, ILL] {
        let vault = cy.core.vault_of(&max, area).unwrap();
        assert!(vault.can_write, "{area:?}");
    }
    assert!(
        problems_of(&cy, &max).iter().all(|(_, p)| p.is_none()),
        "{:?}",
        problems_of(&cy, &max)
    );
    cy.write(&cy.vault(&max, ILL), "symptom", "from the new guardian");
    everybody_refreshes(&[&rosa, &cy]).await;
    assert!(
        rosa.notes(&rosa.vault(&max, ILL))
            .contains("from the new guardian")
    );
}

/// Honest server that lost everything. The other parent, who knew of nothing,
/// sets the child up anew with Rosa. Her phone keeps its copy of the old
/// vaults as missing, and shows the new ones as second vaults of their areas;
/// forgetting the person makes them trusted, and "delete from this phone" then
/// lets go of the old copy only, not of the new vaults.
#[tokio::test]
async fn after_a_total_loss_the_other_parents_set_up_is_taken_when_the_old_copy_is_let_go() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household, "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|m| m.name == "Max")
        .unwrap()
        .person_id;
    everybody_refreshes(&[&rosa, &ben]).await;
    rosa.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    let old = rosa.vault(&max, ILL);
    rosa.write(&old, "symptom", "old");
    rosa.sync().await;
    lose_vaults(&family).await;
    everybody_refreshes(&[&ben]).await;
    ben.core
        .health_set_up_child(max.clone(), vec![rosa.id()])
        .await
        .unwrap();
    ben.write(&ben.vault(&max, ILL), "symptom", "new");
    everybody_refreshes(&[&rosa, &ben]).await;
    let refused = |member: &Member| {
        member
            .core
            .health_vaults()
            .unwrap()
            .iter()
            .filter(|v| v.person_id == max && v.problem == Some(HealthProblem::Untrusted))
            .count()
    };
    assert_eq!(refused(&rosa), 5, "the new ones are not used");
    assert_eq!(rosa.vault(&max, ILL).id, old.id);
    // The person forgets whom they trusted, as the app asks first: the old
    // copy stays, and so does what is in it.
    rosa.core.health_forget_person(max.clone()).await.unwrap();
    everybody_refreshes(&[&rosa, &ben]).await;
    assert_eq!(rosa.vault(&max, ILL).id, old.id, "the copy stays the vault");
    assert!(rosa.notes(&old).contains("old"));
    assert_eq!(
        shown(&rosa, ILL, &max).problem,
        Some(HealthProblem::Missing)
    );
    // Then "delete from this phone" lets go of the copy and not of the new.
    rosa.core.health_forget_vaults(max.clone()).await.unwrap();
    everybody_refreshes(&[&rosa, &ben]).await;
    let new = rosa.vault(&max, ILL);
    assert_ne!(new.id, old.id);
    assert!(new.can_write);
    assert!(rosa.notes(&new).contains("new"));
    assert!(problems_of(&rosa, &max).iter().all(|(_, p)| p.is_none()));
}

// --- the sixth look: what the hostile server found ---------------------------------

/// A person erased an area on purpose and a new vault was made; then the
/// server was restored from before that. The erased vault is listed again
/// and stood in the way of the new one for good (`vaults_exist`).
#[tokio::test]
async fn an_area_erased_on_purpose_is_erased_again_when_the_server_comes_back_from_before() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    back_up_all(&family.server).await;
    let erased = rosa.vault(&me, HealthArea::Fitness).id;
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    let new = rosa.vault(&me, HealthArea::Fitness);
    assert_ne!(new.id, erased);
    rosa.write(&new, "weight", "after the erase");
    rosa.sync().await;
    restore_all(&family.server).await;
    rosa.core.health_refresh().await.unwrap();
    assert!(listed(&family, &rosa).await.iter().any(|v| v.id == erased));
    assert!(
        problems_of(&rosa, &me)
            .contains(&(Some(HealthArea::Fitness), Some(HealthProblem::Missing)))
    );
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    rosa.sync().await;
    rosa.core.health_refresh().await.unwrap();
    let back = listed(&family, &rosa).await;
    assert!(back.iter().all(|v| v.id != erased), "erased again");
    assert!(back.iter().any(|v| v.id == new.id));
    assert!(problems_of(&rosa, &me).iter().all(|(_, p)| p.is_none()));
    assert!(
        rosa.notes(&rosa.vault(&me, HealthArea::Fitness))
            .contains("after the erase")
    );
}

/// What the phone erased is told to a phone that is linked afterwards.
#[tokio::test]
async fn the_memory_of_an_erase_goes_with_a_link() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    back_up_all(&family.server).await;
    let erased = rosa.vault(&me, HealthArea::Fitness).id;
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    rosa.sync().await;
    let two = linked(&family, &rosa).await;
    restore_all(&family.server).await;
    two.core.health_refresh().await.unwrap();
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    assert!(listed(&family, &two).await.iter().all(|v| v.id != erased));
}

/// Only what this phone erased is erased again: a vault another keeper of a
/// child erased on purpose is not deleted by the phone that did not.
#[tokio::test]
async fn a_vault_another_keeper_erased_is_not_erased_again_by_this_phone() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let (_, tom) = tom(&rosa, &ben).await;
    back_up_all(&family.server).await;
    let erased = ben.vault(&tom, ILL).id;
    ben.core
        .health_delete_vault(tom.clone(), ILL)
        .await
        .unwrap();
    ben.core.health_refresh().await.unwrap();
    ben.core
        .health_set_up_child(tom.clone(), vec![rosa.id()])
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &ben]).await;
    restore_all(&family.server).await;
    everybody_refreshes(&[&rosa, &ben]).await;
    // Rosa did not erase it: whatever she does, the vault stays listed.
    let _ = rosa.core.health_restore_vaults(tom.clone()).await;
    assert!(listed(&family, &rosa).await.iter().any(|v| v.id == erased));
    // Ben did: he erases it again, and the child's vaults are whole.
    ben.core.health_restore_vaults(tom.clone()).await.unwrap();
    assert!(listed(&family, &ben).await.iter().all(|v| v.id != erased));
    ben.core.health_refresh().await.unwrap();
    assert!(problems_of(&ben, &tom).iter().all(|(_, p)| p.is_none()));
}

/// A guardian whose phone refuses all of a child's vaults, since those who
/// signed them have a new key, is a keeper by the server's list. The vaults
/// stay shown, so that she may erase them for everybody, and the child can
/// be set up anew. "Delete from this phone" alone led to nothing: the server
/// counted them (`vaults_exist`).
#[tokio::test]
async fn a_guardian_whose_phone_refuses_the_childs_vaults_may_erase_them_and_set_the_child_up_anew()
{
    let (family, rosa, ben) = rosa_and_ben().await;
    let alma = family.join(&rosa, "Alma", MemberRole::Adult).await;
    alma.set_up().await;
    everybody_refreshes(&[&rosa, &ben, &alma]).await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    everybody_refreshes(&[&rosa, &ben, &alma]).await;
    // Ben looks after Tom alone, and lets Alma read one area.
    ben.core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap();
    ben.core
        .health_share(tom.clone(), ILL, alma.id())
        .await
        .unwrap();
    ben.sync().await;
    alma.sync().await;
    // Ben leaves and leaves the vaults; Rosa sets Tom up anew with Alma.
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &alma]).await;
    rosa.core
        .health_set_up_child(tom.clone(), vec![alma.id()])
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &alma]).await;
    assert!(
        problems_of(&alma, &tom).contains(&(None, Some(HealthProblem::Untrusted))),
        "Alma remembers Ben as the keeper and refuses Rosa's vaults"
    );
    // Everybody who signed has a new key.
    rosa.core.health_start_over().await.unwrap();
    ben.core.health_start_over().await.unwrap();
    everybody_refreshes(&[&rosa, &alma]).await;
    let erasable = |member: &Member| {
        member
            .core
            .health_vaults()
            .unwrap()
            .iter()
            .filter(|v| v.person_id == tom && v.erasable)
            .count()
    };
    assert_eq!(erasable(&alma), 5);
    // "Forget" does not make them vanish: they are still listed.
    alma.core.health_forget_person(tom.clone()).await.unwrap();
    alma.core.health_forget_vaults(tom.clone()).await.unwrap();
    assert_eq!(erasable(&alma), 5, "they stay shown until erased");
    let error = alma
        .core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap_err();
    assert_eq!(Member::problem(error), HealthProblem::AlreadySetUp);
    alma.core.health_erase_stranded(tom.clone()).await.unwrap();
    assert!(
        problems_of(&alma, &tom).is_empty(),
        "nothing of Tom is left on Alma's phone"
    );
    assert!(
        listed(&family, &alma)
            .await
            .iter()
            .all(|v| v.person_id != tom)
    );
    alma.core
        .health_set_up_child(tom.clone(), Vec::new())
        .await
        .unwrap();
    assert!(alma.core.vault_of(&tom, ILL).unwrap().can_write);
    assert!(problems_of(&alma, &tom).iter().all(|(_, p)| p.is_none()));
}

/// Only a keeper who looks after the child erases what the phone refuses:
/// a reader of an adult's vaults, and an adult's own vaults, never.
#[tokio::test]
async fn what_a_phone_refuses_of_an_adults_vaults_is_never_offered_for_erasing() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let me = rosa.id();
    rosa.core
        .health_share(me.clone(), ILL, ben.id())
        .await
        .unwrap();
    rosa.sync().await;
    // The key Ben knows of Rosa changes: Ben refuses what she makes.
    rosa.core.health_start_over().await.unwrap();
    everybody_refreshes(&[&rosa, &ben]).await;
    assert!(
        ben.core
            .health_vaults()
            .unwrap()
            .iter()
            .all(|v| !v.erasable)
    );
    let error = ben
        .core
        .health_erase_stranded(me.clone())
        .await
        .unwrap_err();
    assert_eq!(Member::problem(error), HealthProblem::NotAllowed);
    let _ = family;
}

/// Another phone of the person, linked before the erase, saw the vault go and
/// the server bring it back: it copies the newer vault into it. The phone that
/// erased it deletes it again and makes the newer one anew under its old id,
/// which the other phone had let go of after copying. It takes it back.
#[tokio::test]
async fn another_phone_of_the_person_takes_back_the_vault_the_erasing_phone_made_anew() {
    let (family, rosa) = Family::start().await;
    rosa.set_up().await;
    let me = rosa.id();
    let two = linked(&family, &rosa).await;
    back_up_all(&family.server).await;
    let erased = rosa.vault(&me, HealthArea::Fitness).id;
    rosa.core
        .health_delete_vault(me.clone(), HealthArea::Fitness)
        .await
        .unwrap();
    rosa.core.health_refresh().await.unwrap();
    let new = rosa.vault(&me, HealthArea::Fitness);
    rosa.write(&new, "weight", "after the erase");
    rosa.sync().await;
    two.sync().await;
    two.core.health_refresh().await.unwrap();
    restore_all(&family.server).await;
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    assert_eq!(two.vault(&me, HealthArea::Fitness).id, erased);
    assert!(
        two.notes(&two.vault(&me, HealthArea::Fitness))
            .contains("after the erase")
    );
    rosa.core.health_restore_vaults(me.clone()).await.unwrap();
    two.core.health_refresh().await.unwrap();
    two.core.health_restore_vaults(me.clone()).await.unwrap();
    two.sync().await;
    rosa.sync().await;
    for phone in [&rosa, &two] {
        phone.core.health_refresh().await.unwrap();
        assert!(problems_of(phone, &me).iter().all(|(_, p)| p.is_none()));
        assert_eq!(phone.vault(&me, HealthArea::Fitness).id, new.id);
        assert!(
            phone
                .notes(&phone.vault(&me, HealthArea::Fitness))
                .contains("after the erase")
        );
    }
    assert!(listed(&family, &rosa).await.iter().all(|v| v.id != erased));
}

/// The server lists a person's vaults in the order of `rank` of their ids:
/// the phone must not depend on the order it takes them in.
fn list_ordered(member: &Member, reversed: bool) {
    member.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.sort_by(|a, b| a.id.cmp(&b.id));
            if reversed {
                listing.vaults.reverse();
            }
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
}

/// Rosa sets up the child Tom with Ben. Ben has two phones; on the first he
/// takes Rosa out of one area only, so that he signs its next roster. His
/// second phone, which has not looked at Tom's vaults yet.
async fn ben_took_rosa_out_of_one_area() -> (Family, Member, Member, Member, String) {
    let (family, rosa, ben) = rosa_and_ben().await;
    let ben_two = linked(&family, &ben).await;
    let (_, tom) = tom(&rosa, &ben).await;
    ben.core
        .health_unshare(tom.clone(), HealthArea::Cycle, rosa.id())
        .await
        .unwrap();
    ben.sync().await;
    (family, rosa, ben, ben_two, tom)
}

/// The same, with the second phone looking now.
async fn ben_took_rosa_out_of_one_area_and_his_other_phone_sees_tom_now(
    reversed: bool,
) -> (Family, Member, Member, Member, String) {
    let both = ben_took_rosa_out_of_one_area().await;
    list_ordered(&both.3, reversed);
    both.3.core.refresh_households().await.unwrap();
    both.3.core.health_refresh().await.unwrap();
    both
}

fn rows_of(member: &Member, person: &str) -> Vec<lafamilia_core::HealthVault> {
    member
        .core
        .health_vaults()
        .unwrap()
        .into_iter()
        .filter(|v| v.person_id == person)
        .collect()
}

/// Ben's second phone believes the area he signed himself, takes Tom's
/// keepers to be Ben alone, and refuses the four others, which Rosa signed.
/// Whichever of them the server lists first, the same: nobody is hostile,
/// and neither "delete from this phone" nor "forget whom I trusted" leads
/// anywhere. The person is asked first, with Rosa's name, and only if they
/// say no may the vaults be erased for everybody.
#[tokio::test]
async fn a_guardian_who_took_one_area_over_does_not_lock_his_other_phone_out_of_the_rest() {
    for reversed in [false, true] {
        let (_family, rosa, ben, ben_two, tom) =
            ben_took_rosa_out_of_one_area_and_his_other_phone_sees_tom_now(reversed).await;
        let cycle = ben_two.vault(&tom, HealthArea::Cycle);
        let note = ben.write(
            &ben.vault(&tom, HealthArea::Cycle),
            "cycle_day",
            "ben wrote",
        );
        let _ = note;
        ben.sync().await;
        ben_two.sync().await;
        let refused = |rows: &[lafamilia_core::HealthVault]| {
            rows.iter()
                .filter(|v| v.problem == Some(HealthProblem::Untrusted))
                .count()
        };
        let rows = rows_of(&ben_two, &tom);
        assert_eq!(refused(&rows), 4, "reversed={reversed}");
        // Rosa's key is new to this phone, on the server's word alone: she is
        // named, but the codes come first, and nothing is offered for erasing.
        for row in rows.iter().filter(|v| v.problem.is_some()) {
            let signer = row.signer.as_ref().unwrap();
            assert!(signer.compare_first && signer.person_id == rosa.id());
        }
        assert!(rows.iter().all(|v| !v.erasable));
        assert_eq!(
            Member::problem(
                ben_two
                    .core
                    .health_accept_keeper(tom.clone(), rosa.id())
                    .unwrap_err()
            ),
            HealthProblem::NotAllowed
        );
        ben_two
            .core
            .health_verify(rosa.core.health_verify_code().unwrap())
            .unwrap();
        // Still refused, but now the person is asked, and nothing is offered
        // for erasing.
        let rows = rows_of(&ben_two, &tom);
        assert_eq!(refused(&rows), 4);
        for row in rows.iter().filter(|v| v.problem.is_some()) {
            let signer = row.signer.as_ref().unwrap();
            assert_eq!(
                (signer.person_id.as_str(), signer.name.as_str()),
                (rosa.id().as_str(), "Rosa")
            );
            assert!(!signer.compare_first && !row.erasable);
        }
        assert_eq!(
            Member::problem(
                ben_two
                    .core
                    .health_erase_stranded(tom.clone())
                    .await
                    .unwrap_err()
            ),
            HealthProblem::NotAllowed
        );
        // Forgetting does not change the question.
        ben_two
            .core
            .health_forget_vaults(tom.clone())
            .await
            .unwrap();
        assert_eq!(refused(&rows_of(&ben_two, &tom)), 4);
        ben_two
            .core
            .health_accept_keeper(tom.clone(), rosa.id())
            .unwrap();
        let rows = rows_of(&ben_two, &tom);
        assert!(
            rows.iter()
                .all(|v| v.problem.is_none() && !v.erasable && v.signer.is_none())
        );
        let mut areas: Vec<_> = rows.iter().filter_map(|v| v.area).collect();
        areas.sort_by_key(|a| *a as u8);
        assert_eq!(areas.len(), 5, "{areas:?}");
        // What Ben wrote before stays in the vault he wrote it in.
        assert_eq!(ben_two.vault(&tom, HealthArea::Cycle).id, cycle.id);
        assert!(ben_two.notes(&cycle).contains("ben wrote"));
        let error = ben_two
            .core
            .health_set_up_child(tom.clone(), Vec::new())
            .await
            .unwrap_err();
        assert_eq!(Member::problem(error), HealthProblem::AlreadySetUp);
        // The memory is the person's until they let go of it.
        let rosa_one = ben_two.vault(&tom, HealthArea::Fitness);
        ben_two.write(&rosa_one, "workout", "from the second phone");
        ben_two.sync().await;
        rosa.sync().await;
        assert!(
            rosa.notes(&rosa.vault(&tom, HealthArea::Fitness))
                .contains("from the second phone")
        );
    }
}

/// "No" to the question leaves the harsher way: the vaults may be erased for
/// everybody then, and the child set up anew.
#[tokio::test]
async fn a_guardian_who_does_not_know_the_signer_may_erase_what_the_phone_refuses() {
    let (_family, rosa, _ben, ben_two, tom) =
        ben_took_rosa_out_of_one_area_and_his_other_phone_sees_tom_now(false).await;
    let key = ben_two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == rosa.id())
        .and_then(|m| m.key)
        .unwrap();
    ben_two.core.health_accept_key(rosa.id(), key).unwrap();
    assert!(rows_of(&ben_two, &tom).iter().all(|v| !v.erasable));
    ben_two
        .core
        .health_decline_keeper(tom.clone(), rosa.id())
        .unwrap();
    let rows = rows_of(&ben_two, &tom);
    assert_eq!(rows.iter().filter(|v| v.erasable).count(), 4);
    // Still there to be asked again.
    assert_eq!(rows.iter().filter(|v| v.signer.is_some()).count(), 4);
    ben_two
        .core
        .health_erase_stranded(tom.clone())
        .await
        .unwrap();
    assert!(
        rows_of(&ben_two, &tom)
            .iter()
            .all(|v| v.problem != Some(HealthProblem::Untrusted))
    );
}

/// Only for a child the caller looks after, never for oneself or another
/// adult, and never for somebody whose key is not believed.
#[tokio::test]
async fn nobody_is_taken_for_a_keeper_but_a_signer_of_a_childs_refused_vault() {
    let (family, rosa, _ben, ben_two, tom) =
        ben_took_rosa_out_of_one_area_and_his_other_phone_sees_tom_now(false).await;
    let key = ben_two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == rosa.id())
        .and_then(|m| m.key)
        .unwrap();
    ben_two.core.health_accept_key(rosa.id(), key).unwrap();
    let denied = |result: Result<(), CoreError>| Member::problem(result.unwrap_err());
    // The caller's own vaults, an adult's, a person who signed nothing.
    for (person, keeper) in [
        (ben_two.id(), rosa.id()),
        (rosa.id(), ben_two.id()),
        (tom.clone(), ben_two.id()),
        (tom.clone(), tom.clone()),
        (tom.clone(), "nobody".to_owned()),
    ] {
        assert_eq!(
            denied(ben_two.core.health_accept_keeper(person, keeper)),
            HealthProblem::NotAllowed
        );
    }
    // A signer who started over has a key that is not the one believed.
    rosa.core.health_start_over().await.unwrap();
    everybody_refreshes(&[&rosa, &ben_two]).await;
    assert!(rows_of(&ben_two, &tom).iter().all(|v| v.signer.is_none()));
    assert_eq!(
        denied(ben_two.core.health_accept_keeper(tom.clone(), rosa.id())),
        HealthProblem::NotAllowed
    );
    let _ = family;
}

/// Rosa, taken out by Ben, works with the server and has a vault of her own
/// listed for Tom beside the true Cycle one, after Ben said yes to "Rosa set
/// these up". What he wrote into the true vault stays there and is not copied
/// into hers, and nothing is sent to hers: of two vaults of an area the first
/// stays the vault.
#[tokio::test]
async fn a_second_vault_of_an_area_from_a_keeper_taken_in_gets_nothing_copied_into_it() {
    let (_family, rosa, _ben, ben_two, tom) =
        ben_took_rosa_out_of_one_area_and_his_other_phone_sees_tom_now(false).await;
    let key = ben_two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == rosa.id())
        .and_then(|m| m.key)
        .unwrap();
    ben_two.core.health_accept_key(rosa.id(), key).unwrap();
    ben_two
        .core
        .health_accept_keeper(tom.clone(), rosa.id())
        .unwrap();
    let cycle = ben_two.vault(&tom, HealthArea::Cycle);
    ben_two.write(&cycle, "cycle_day", "ben wrote before");
    ben_two.sync().await;
    let rosa_identity = identity_of(&rosa);
    let ben_key = *identity_of(&ben_two).public();
    let rosas = forged_vault(
        FORGED,
        &tom,
        (&rosa.id(), &rosa_identity),
        (&ben_two.id(), &ben_key),
        &VaultKey::from_bytes([0x77; 32]),
    );
    show_also(&ben_two, rosas);
    ben_two.core.health_refresh().await.unwrap();
    ben_two.write(
        &ben_two.vault(&tom, HealthArea::Cycle),
        "cycle_day",
        "ben wrote after",
    );
    let _ = ben_two.core.sync().await;
    ben_two.core.health_refresh().await.unwrap();
    assert_eq!(ben_two.vault(&tom, HealthArea::Cycle).id, cycle.id);
    let notes = ben_two.notes(&cycle);
    assert!(notes.contains("ben wrote before") && notes.contains("ben wrote after"));
    assert!(
        sent_ops(&ben_two, FORGED).is_empty(),
        "nothing went to her vault"
    );
    assert!(
        rows_of(&ben_two, &tom)
            .iter()
            .any(|v| v.problem == Some(HealthProblem::Untrusted))
    );
}

/// A vault that Rosa made up for an area of which the true one is there too,
/// or that this phone holds already: yes could only make second vaults and
/// would take the erasing away, so the person is not asked, and Rosa is not
/// taken for a keeper.
#[tokio::test]
async fn nobody_is_asked_about_when_two_vaults_claim_an_area_or_the_phone_holds_it() {
    let (_family, rosa, _ben, ben_two, tom) = ben_took_rosa_out_of_one_area().await;
    let rosa_identity = identity_of(&rosa);
    let ben_key = *identity_of(&ben_two).public();
    // Fitness is code 1: hers beside the true one, listed first.
    let hers = forged_vault_of(
        FORGED,
        &tom,
        (&rosa.id(), &rosa_identity),
        (&ben_two.id(), &ben_key),
        &VaultKey::from_bytes([0x77; 32]),
        1,
    );
    ben_two.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.insert(0, hers.clone());
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
    ben_two.core.refresh_households().await.unwrap();
    ben_two.core.health_refresh().await.unwrap();
    let key = ben_two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == rosa.id())
        .and_then(|m| m.key)
        .unwrap();
    ben_two.core.health_accept_key(rosa.id(), key).unwrap();
    let rows = rows_of(&ben_two, &tom);
    assert!(rows.iter().all(|v| v.signer.is_none()));
    // Her own is no vault that Ben keeps, so only the four true ones are
    // offered.
    assert_eq!(rows.iter().filter(|v| v.erasable).count(), 4);
    assert_eq!(
        Member::problem(
            ben_two
                .core
                .health_accept_keeper(tom.clone(), rosa.id())
                .unwrap_err()
        ),
        HealthProblem::NotAllowed
    );
}

/// The honest cost of saying yes (docs/security.md, "A keeper the person took
/// on their word"): where the server shows the phone no vault of an area but
/// one that Rosa made up, it is taken in with the true ones and is the vault
/// of that area.
#[tokio::test]
async fn saying_yes_lets_a_vault_hers_take_an_area_the_server_shows_no_other_of() {
    let (_family, rosa, ben, ben_two, tom) = ben_took_rosa_out_of_one_area().await;
    let hidden = ben.vault(&tom, HealthArea::Fitness).id;
    let rosa_identity = identity_of(&rosa);
    let ben_key = *identity_of(&ben_two).public();
    let hers = forged_vault_of(
        FORGED,
        &tom,
        (&rosa.id(), &rosa_identity),
        (&ben_two.id(), &ben_key),
        &VaultKey::from_bytes([0x77; 32]),
        1,
    );
    ben_two.phone.http.tamper(move |request, mut response| {
        if request.url.ends_with("/v1/vaults") && request.method == "GET" {
            let mut listing: Vaults = serde_json::from_slice(&response.body).unwrap();
            listing.vaults.retain(|vault| vault.id != hidden);
            listing.vaults.push(hers.clone());
            response.body = serde_json::to_vec(&listing).unwrap();
        }
        response
    });
    ben_two.core.refresh_households().await.unwrap();
    ben_two.core.health_refresh().await.unwrap();
    let key = ben_two
        .core
        .health_members()
        .unwrap()
        .into_iter()
        .find(|m| m.person_id == rosa.id())
        .and_then(|m| m.key)
        .unwrap();
    ben_two.core.health_accept_key(rosa.id(), key).unwrap();
    ben_two
        .core
        .health_accept_keeper(tom.clone(), rosa.id())
        .unwrap();
    assert_eq!(ben_two.vault(&tom, HealthArea::Fitness).id, FORGED);
    assert_ne!(ben_two.vault(&tom, ILL).id, FORGED);
}

/// Alma reads an area of the child that Ben keeps. Ben leaves the household:
/// nobody is left to vouch for his key, and she lets go of what she read. The
/// row would otherwise ask her for ever to compare codes with nobody.
#[tokio::test]
async fn a_reader_lets_go_of_a_childs_vault_whose_signer_has_left() {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0).id;
    rosa.core
        .add_managed_member(household.clone(), "Max".to_owned())
        .await
        .unwrap();
    let max = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|m| m.name == "Max")
        .unwrap()
        .person_id;
    everybody_refreshes(&[&rosa, &ben]).await;
    ben.core
        .health_set_up_child(max.clone(), Vec::new())
        .await
        .unwrap();
    ben.core
        .health_share(max.clone(), ILL, rosa.id())
        .await
        .unwrap();
    everybody_refreshes(&[&rosa, &ben]).await;
    assert_eq!(shown(&rosa, ILL, &max).problem, None);
    rosa.core
        .remove_member(household, ben.id(), true)
        .await
        .unwrap();
    everybody_refreshes(&[&rosa]).await;
    // She can read on, until she forgets whom she trusted for the child.
    rosa.core.health_forget_person(max.clone()).await.unwrap();
    everybody_refreshes(&[&rosa]).await;
    let rows = rows_of(&rosa, &max);
    assert!(
        rows.iter()
            .any(|v| v.problem == Some(HealthProblem::KeyChanged) && !v.erasable)
    );
    rosa.core.health_forget_vaults(max.clone()).await.unwrap();
    everybody_refreshes(&[&rosa]).await;
    assert!(rows_of(&rosa, &max).is_empty());
    drop(family);
}
