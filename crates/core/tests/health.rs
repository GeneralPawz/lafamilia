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
        self.provider.set_user(TestUser::new(subject, name));
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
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
    open_entry, seal_grant,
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
    (signer_id, signer): (&str, &Identity),
    (to_id, to): (&str, &PublicKey),
    key: &VaultKey,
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
        key_check: key_check(key, 3, id, 1).unwrap(),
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
    let grant = seal_grant(key, 3, &place, to).unwrap();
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
    let vault = two.vault(&me, HealthArea::Cycle);
    assert_eq!(vault.id, FORGED);
    assert!(!vault.can_write);
    assert_eq!(
        problem_of(two.core.vault_put(
            &vault,
            &two.core.new_record_id().unwrap(),
            vec![("a".into(), json!(1))]
        )),
        HealthProblem::NotAllowed
    );
    assert!(!shown(&two, HealthArea::Cycle, &me).can_write);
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
    // Somebody else signs in: nothing of Rosa's is left.
    family.sign_in(&rosa.core, "ben", "Ben").await;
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
            )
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
async fn a_server_that_swaps_a_box_or_a_roster_costs_older_entries_at_most() {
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
    assert_eq!(rosa.notes(&vault), set(&["epoch three"]));
    assert_eq!(rosa.core.vault_records(&vault).unwrap().unreadable, 1);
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
