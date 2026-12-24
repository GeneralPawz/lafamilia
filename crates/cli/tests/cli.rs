//! The command line against a real server: signing in through the browser's
//! loopback redirect, working on tasks and events, syncing between two
//! profiles, and the exit codes.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use lafamilia_api::{NewHousehold, family_paths};
use lafamilia_server::testing::{Browser, Landed, TestProvider, TestServer, TestUser};
use serde_json::Value;

/// What a run printed, and how it ended.
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|_| panic!("not JSON ({}): {}", self.code, self.out))
    }

    fn ok(self) -> Self {
        assert_eq!(self.code, 0, "{}\n{}", self.out, self.err);
        self
    }
}

/// A machine: a data folder that several profiles live in.
struct Machine {
    data: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        Self {
            data: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self, profile: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lafamilia"));
        command
            .env("XDG_DATA_HOME", self.data.path())
            .env("TZ", "Europe/Berlin")
            .env_remove("LAFAMILIA_PROFILE")
            .args(["--profile", profile, "--allow-http"])
            .args(args);
        command
    }

    async fn run(&self, profile: &str, args: &[&str]) -> Ran {
        let mut command = self.command(profile, args);
        tokio::task::spawn_blocking(move || {
            let output = command.output().expect("the program runs");
            Ran {
                code: output.status.code().unwrap_or(-1),
                out: String::from_utf8_lossy(&output.stdout).into_owned(),
                err: String::from_utf8_lossy(&output.stderr).into_owned(),
            }
        })
        .await
        .unwrap()
    }

    fn secrets(&self, profile: &str) -> PathBuf {
        self.data
            .path()
            .join("lafamilia")
            .join(profile)
            .join("secrets.json")
    }

    /// Signs the person the provider presents in, through a browser that is
    /// sent back to the program's own port.
    async fn login(&self, profile: &str, server: &TestServer) {
        let mut command = self.command(profile, &["login", &server.url]);
        let mut child: Child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (address, _stderr) = tokio::task::spawn_blocking(move || {
            let mut lines = BufReader::new(stderr);
            loop {
                let mut line = String::new();
                assert!(
                    lines.read_line(&mut line).unwrap() > 0,
                    "no address printed"
                );
                if line.starts_with("http") {
                    return (line.trim().to_owned(), lines);
                }
            }
        })
        .await
        .unwrap();
        let landed = Browser::new().open(&address).await;
        let Landed::Page(status, page) = landed else {
            panic!("the browser was not sent back to the program");
        };
        assert_eq!(status, 200, "{page}");
        assert!(page.contains("Signed in"), "{page}");
        let output = tokio::task::spawn_blocking(move || child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("Signed in to Test family"), "{text}");
    }
}

/// A server whose administrator is Rosa, who has a household, and a
/// machine on which Rosa and Grace each have a profile.
struct Family {
    provider: TestProvider,
    server: TestServer,
    machine: Machine,
}

impl Family {
    async fn start() -> Self {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let token = server.access_token().await;
        let made = reqwest::Client::new()
            .post(format!("{}{}", server.url, family_paths::HOUSEHOLDS))
            .bearer_auth(token)
            .json(&NewHousehold {
                name: "Hopper".to_owned(),
            })
            .send()
            .await
            .unwrap();
        assert!(made.status().is_success());
        Self {
            provider,
            server,
            machine: Machine::new(),
        }
    }

    async fn rosa_and_grace(&self) {
        self.provider.set_user(TestUser::new("rosa", "Rosa"));
        self.machine.login("rosa", &self.server).await;
        let invitation = self
            .machine
            .run("rosa", &["--json", "invite", "adult"])
            .await
            .ok()
            .json();
        let code = invitation["code"].as_str().unwrap().to_owned();
        self.provider.set_user(TestUser::new("grace", "Grace"));
        self.machine.login("grace", &self.server).await;
        let joined = self
            .machine
            .run("grace", &["--json", "join", &code])
            .await
            .ok()
            .json();
        assert_eq!(joined["name"], "Hopper");
        assert_eq!(joined["role"], "adult");
    }

    async fn run(&self, profile: &str, args: &[&str]) -> Ran {
        self.machine.run(profile, args).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_signed_in_on_a_new_profile() {
    let machine = Machine::new();
    for args in [
        &["status"][..],
        &["sync"],
        &["households"],
        &["task", "list"],
        &["event", "list"],
        &["records"],
    ] {
        let ran = machine.run("new", args).await;
        assert_eq!(ran.code, 3, "{args:?}: {}{}", ran.out, ran.err);
    }
    let status = machine.run("new", &["--json", "status"]).await;
    assert_eq!(status.json()["signed_in"], false);
    // Usage errors are the parser's, with its code.
    assert_eq!(machine.run("new", &["nonsense"]).await.code, 2);
    assert_eq!(machine.run("new", &["invite", "king"]).await.code, 2);
    assert_eq!(machine.run("bad/name", &["status"]).await.code, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_on_plain_http_needs_the_flag() {
    let provider = TestProvider::start().await;
    let server = TestServer::start(&[("test", &provider)]).await;
    let machine = Machine::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lafamilia"));
    command
        .env("XDG_DATA_HOME", machine.data.path())
        .args(["login", &server.url]);
    let output = tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--allow-http"));
}

#[tokio::test(flavor = "multi_thread")]
async fn login_keeps_the_sign_in_in_a_private_file_and_logout_removes_it() {
    let family = Family::start().await;
    family.machine.login("rosa", &family.server).await;

    let status = family.run("rosa", &["--json", "status"]).await.ok().json();
    assert_eq!(status["signed_in"], true);
    assert_eq!(status["account"]["name"], "Rosa");
    assert_eq!(status["account"]["instance_admin"], true);

    let file = family.machine.secrets("rosa");
    let secrets = std::fs::read_to_string(&file).unwrap();
    let refresh = serde_json::from_str::<Value>(&secrets).unwrap()["refresh_token"]
        .as_str()
        .unwrap()
        .to_owned();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }

    // Nothing printed holds a secret.
    for args in [&["status"][..], &["households"], &["sync"], &["records"]] {
        let ran = family.run("rosa", args).await.ok();
        assert!(!ran.out.contains(&refresh) && !ran.err.contains(&refresh));
    }
    let failed = family.run("rosa", &["task", "done", "nothing"]).await;
    assert!(!failed.err.contains(&refresh));

    // A file that others can read is refused.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let ran = family.run("rosa", &["status"]).await;
        assert_eq!(ran.code, 1, "{}", ran.err);
        assert!(!ran.err.contains(&refresh));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    family.run("rosa", &["logout"]).await.ok();
    assert_eq!(family.run("rosa", &["status"]).await.code, 3);
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(!after.contains(&refresh));
}

#[tokio::test(flavor = "multi_thread")]
async fn tasks_are_added_listed_and_done_between_two_profiles() {
    let family = Family::start().await;
    family.rosa_and_grace().await;

    let households = family
        .run("rosa", &["--json", "households"])
        .await
        .ok()
        .json();
    assert_eq!(households[0]["name"], "Hopper");
    assert_eq!(households[0]["members"].as_array().unwrap().len(), 2);

    let added = family
        .run(
            "rosa",
            &["--json", "task", "add", "Müll", "rausbringen", "morgen"],
        )
        .await
        .ok()
        .json();
    assert_eq!(added["name"], "Müll rausbringen");
    assert_eq!(added["state"], "upcoming");
    family
        .run("rosa", &["task", "add", "Bad putzen"])
        .await
        .ok();

    // Edits wait on this machine until the sync.
    let before = family.run("grace", &["--json", "task", "list"]).await.ok();
    assert_eq!(before.json().as_array().unwrap().len(), 0);
    let sent = family.run("rosa", &["--json", "sync"]).await.ok().json();
    assert!(sent["sent"].as_u64().unwrap() > 0);
    let got = family.run("grace", &["--json", "sync"]).await.ok().json();
    assert!(got["received"].as_u64().unwrap() > 0);

    let tasks = family
        .run("grace", &["--json", "task", "list"])
        .await
        .ok()
        .json();
    let names: Vec<_> = tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"Bad putzen") && names.contains(&"Müll rausbringen"));

    // Grace does one, by name in another case, and Rosa sees it done.
    let done = family
        .run("grace", &["--json", "task", "done", "bad", "PUTZEN"])
        .await
        .ok()
        .json();
    assert_eq!(done["name"], "Bad putzen");
    family.run("grace", &["sync"]).await.ok();
    family.run("rosa", &["sync"]).await.ok();
    let open = family
        .run("rosa", &["--json", "task", "list"])
        .await
        .ok()
        .json();
    assert_eq!(open.as_array().unwrap().len(), 1);
    let all = family
        .run("rosa", &["--json", "task", "list", "--all"])
        .await
        .ok()
        .json();
    assert_eq!(all.as_array().unwrap().len(), 2);

    // The raw records.
    let records = family
        .run("rosa", &["records", "--kind", "task"])
        .await
        .ok()
        .json();
    assert_eq!(records.as_array().unwrap().len(), 2);
    assert_eq!(records[0]["fields"]["kind"], "task");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_fits_two_things_or_none_is_a_usage_error() {
    let family = Family::start().await;
    family.rosa_and_grace().await;
    family.run("rosa", &["task", "add", "Müll"]).await.ok();
    family.run("rosa", &["task", "add", "müll"]).await.ok();
    family.run("rosa", &["task", "add", "Bad"]).await.ok();

    let two = family.run("rosa", &["task", "done", "MÜLL"]).await;
    assert_eq!(two.code, 2);
    assert!(
        two.err.contains("  Müll\n") && two.err.contains("  müll\n"),
        "{}",
        two.err
    );
    assert!(two.err.contains("2 open tasks match"), "{}", two.err);
    let none = family.run("rosa", &["task", "done", "Garten"]).await;
    assert_eq!(none.code, 2);
    // Nothing was done meanwhile.
    let open = family
        .run("rosa", &["--json", "task", "list"])
        .await
        .ok()
        .json();
    assert_eq!(open.as_array().unwrap().len(), 3);

    // An id is always one thing.
    let id = open[0]["id"].as_str().unwrap().to_owned();
    family.run("rosa", &["task", "done", &id[..8]]).await.ok();

    let error = family
        .run("rosa", &["--json", "task", "done", "Garten"])
        .await;
    assert_eq!(error.code, 2);
    assert!(serde_json::from_str::<Value>(error.err.trim()).unwrap()["error"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn events_are_added_from_a_line_and_listed_by_day() {
    let family = Family::start().await;
    family.rosa_and_grace().await;

    let added = family
        .run(
            "rosa",
            &[
                "--json", "event", "add", "Zahnarzt", "heute", "um", "23", "Uhr", "für", "30",
                "Minuten",
            ],
        )
        .await;
    let added = added.ok().json();
    assert_eq!(added["title"], "Zahnarzt");
    assert_eq!(added["start_time"], "23:00");
    assert_eq!(added["end_time"], "23:30");
    assert_eq!(added["zone"], "Europe/Berlin");
    // A time without an end is refused, not guessed.
    let half = family
        .run("rosa", &["event", "add", "Kino heute um 20 Uhr"])
        .await;
    assert_eq!(half.code, 2, "{}", half.err);

    family.run("rosa", &["sync"]).await.ok();
    family.run("grace", &["sync"]).await.ok();
    let listed = family
        .run("grace", &["--json", "event", "list", "--days", "3"])
        .await
        .ok()
        .json();
    assert_eq!(listed[0]["entries"][0]["title"], "Zahnarzt");
    let text = family.run("grace", &["event", "list"]).await.ok();
    assert!(
        text.out.contains("23:00-23:30") && text.out.contains("Zahnarzt"),
        "{}",
        text.out
    );
    assert_eq!(
        family
            .run("grace", &["event", "list", "--days", "0"])
            .await
            .code,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shopping_list_is_added_to_ticked_and_finished() {
    let family = Family::start().await;
    family.rosa_and_grace().await;

    let added = family
        .run("rosa", &["--json", "shop", "add", "2", "l", "Milch"])
        .await
        .ok()
        .json();
    assert_eq!(added["name"], "Milch");
    assert_eq!(added["quantity"], 2.0);
    assert_eq!(added["unit"], "l");
    family.run("rosa", &["shop", "add", "Brot"]).await.ok();
    // The same name grows the entry instead of making a second.
    family.run("rosa", &["shop", "add", "brot"]).await.ok();

    let text = family.run("rosa", &["shop", "list"]).await.ok().out;
    assert!(
        text.contains("2 l Milch") && text.contains("Brot"),
        "{text}"
    );
    let listed = family
        .run("rosa", &["--json", "shop", "list"])
        .await
        .ok()
        .json();
    let open: usize = listed["open"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["entries"].as_array().unwrap().len())
        .sum();
    assert_eq!(open, 2);
    assert_eq!(listed["done"].as_array().unwrap().len(), 0);

    // A name that fits nothing is a usage error and ticks nothing.
    assert_eq!(family.run("rosa", &["shop", "tick", "Käse"]).await.code, 2);

    let ticked = family
        .run("rosa", &["--json", "shop", "tick", "milch"])
        .await
        .ok()
        .json();
    assert_eq!(ticked["name"], "Milch");
    let listed = family
        .run("rosa", &["--json", "shop", "list"])
        .await
        .ok()
        .json();
    assert_eq!(listed["done"].as_array().unwrap().len(), 1);

    // The list is shared: Grace sees it after a sync, and the ticked go.
    family.run("rosa", &["sync"]).await.ok();
    family.run("grace", &["sync"]).await.ok();
    let theirs = family
        .run("grace", &["--json", "shop", "list"])
        .await
        .ok()
        .json();
    assert_eq!(theirs["done"][0]["name"], "Milch");
    let finished = family
        .run("grace", &["--json", "shop", "done"])
        .await
        .ok()
        .json();
    assert_eq!(finished["stocked"], 0);
    let after = family
        .run("grace", &["--json", "shop", "list"])
        .await
        .ok()
        .json();
    assert_eq!(after["done"].as_array().unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn recipes_are_listed_and_an_import_that_is_refused_fails_closed() {
    let family = Family::start().await;
    family.rosa_and_grace().await;
    let none = family
        .run("rosa", &["--json", "recipe", "list"])
        .await
        .ok()
        .json();
    assert_eq!(none.as_array().unwrap().len(), 0);
    // An address at home is never fetched: nothing is saved.
    let refused = family
        .run("rosa", &["recipe", "import", "https://127.0.0.1/rezept"])
        .await;
    assert_ne!(refused.code, 0, "{}", refused.out);
    assert!(refused.out.is_empty());
    assert!(!refused.err.is_empty());
    let still = family.run("rosa", &["--json", "recipe", "list"]).await.ok();
    assert_eq!(still.json().as_array().unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_administrator_founds_a_household() {
    let family = Family::start().await;
    family.rosa_and_grace().await;
    let made = family
        .run("rosa", &["--json", "household", "create", "Second", "home"])
        .await
        .ok()
        .json();
    assert_eq!(made["name"], "Second home");
    assert_eq!(made["role"], "admin");
    let all = family
        .run("rosa", &["--json", "households"])
        .await
        .ok()
        .json();
    assert_eq!(all.as_array().unwrap().len(), 2);

    let refused = family.run("grace", &["household", "create", "Mine"]).await;
    assert_ne!(refused.code, 0);
    assert!(!refused.err.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn find_looks_in_the_inventory() {
    let family = Family::start().await;
    family.rosa_and_grace().await;
    let found = family
        .run("rosa", &["--json", "find", "Milch"])
        .await
        .ok()
        .json();
    assert_eq!(found["items"].as_array().unwrap().len(), 0);
    assert_eq!(family.run("rosa", &["find", "  "]).await.code, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_prints_what_others_change() {
    let family = Family::start().await;
    family.rosa_and_grace().await;

    let mut command = family.machine.command("grace", &["--json", "watch"]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let reader = tokio::task::spawn_blocking(move || {
        let mut lines = BufReader::new(stdout).lines();
        let first = lines.next().unwrap().unwrap();
        let second = lines.next().unwrap().unwrap();
        (first, second)
    });
    // Give the stream a moment to open, then Rosa adds a task.
    tokio::time::sleep(Duration::from_secs(2)).await;
    family
        .run("rosa", &["task", "add", "Fenster putzen"])
        .await
        .ok();
    family.run("rosa", &["sync"]).await.ok();
    let (first, second) = tokio::time::timeout(Duration::from_secs(30), reader)
        .await
        .expect("the change was printed")
        .unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        serde_json::from_str::<Value>(&first).unwrap()["event"],
        "start"
    );
    let second: Value = serde_json::from_str(&second).unwrap();
    assert_eq!(second["event"], "changed");
    assert_eq!(second["changes"][0]["change"], "added");
}
