//! The server's commands, run as the real binary against a data folder: a
//! backup beside a running server, a restore that a running server refuses,
//! and the administration commands.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use lafamilia_server::db;

const BIN: &str = env!("CARGO_BIN_EXE_lafamilia-server");

fn command(data: &Path, port: u16) -> Command {
    let mut command = Command::new(BIN);
    command
        .env_clear()
        .env("LAFAMILIA_PUBLIC_URL", format!("http://127.0.0.1:{port}"))
        .env("LAFAMILIA_ALLOW_HTTP", "true")
        .env("LAFAMILIA_LISTEN", format!("127.0.0.1:{port}"))
        .env("LAFAMILIA_DATA_DIR", data)
        .stdin(Stdio::null());
    command
}

fn run(data: &Path, args: &[&str]) -> Output {
    command(data, 1).args(args).output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A server that is stopped when the test ends, however it ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(data: &Path) -> Running {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = command(data, port)
        .arg("serve")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = Running(child);
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            stream
                .write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            if answer.starts_with("HTTP/1.1 200") {
                return server;
            }
        }
        assert!(Instant::now() < until, "the server did not come up");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn add_person(data: &Path, id: &str, admin: bool) {
    let conn = db::open_existing(&data.join("lafamilia.db")).unwrap();
    conn.execute(
        "INSERT INTO people (id, name, email, instance_admin, created_at) VALUES (?1, ?2, NULL, ?3, 1)",
        rusqlite::params![id, format!("Person {id}"), admin],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO identities (issuer, subject, person_id, created_at, last_sign_in)
         VALUES ('https://id.example.org', ?1, ?1, 1, 1)",
        [id],
    )
    .unwrap();
}

#[test]
fn a_server_that_runs_is_backed_up_but_not_restored_over() {
    let data = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let server = start(data.path());
    add_person(data.path(), "ada", true);

    // To a directory, to a file, and to standard output, all beside the server.
    let dir = out.path().to_str().unwrap();
    let made = run(data.path(), &["backup", dir, "--keep", "3"]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    assert!(text(&made.stdout).contains("Backup written"));
    let file = out.path().join("by-name.tar.zst");
    let made = run(data.path(), &["backup", file.to_str().unwrap()]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    let piped = run(data.path(), &["backup", "-"]);
    assert!(piped.status.success(), "{}", text(&piped.stderr));
    assert_eq!(
        &piped.stdout[..4],
        &[0x28, 0xb5, 0x2f, 0xfd],
        "a zstd stream"
    );
    assert!(text(&piped.stderr).contains("Encrypt it"));

    // A second backup of the same file name is refused.
    let again = run(data.path(), &["backup", file.to_str().unwrap()]);
    assert!(!again.status.success());
    assert!(text(&again.stderr).contains("exists already"));

    // The running server holds the data folder.
    let refused = run(data.path(), &["restore", file.to_str().unwrap(), "--force"]);
    assert!(!refused.status.success());
    assert!(
        text(&refused.stderr).contains("a server is using the data folder"),
        "{}",
        text(&refused.stderr)
    );

    // Stopped, it may be restored: into an empty folder, and over this one.
    drop(server);
    let fresh = tempfile::tempdir().unwrap();
    let restored = run(fresh.path(), &["restore", file.to_str().unwrap()]);
    assert!(restored.status.success(), "{}", text(&restored.stderr));
    let checked = run(fresh.path(), &["check"]);
    assert!(checked.status.success(), "{}", text(&checked.stdout));
    let people = run(fresh.path(), &["people", "--json"]);
    let people: serde_json::Value = serde_json::from_slice(&people.stdout).unwrap();
    assert_eq!(people[0]["id"], "ada");
    // It says that everybody signs in again, unless it was told to keep them.
    assert!(text(&restored.stdout).contains("everybody signs in again"));
    let kept = tempfile::tempdir().unwrap();
    let moved = run(
        kept.path(),
        &["restore", file.to_str().unwrap(), "--keep-sign-ins"],
    );
    assert!(moved.status.success(), "{}", text(&moved.stderr));
    assert!(!text(&moved.stdout).contains("signs in again"));

    let over = run(data.path(), &["restore", file.to_str().unwrap()]);
    assert!(!over.status.success());
    assert!(text(&over.stderr).contains("--force"));
    let over = run(data.path(), &["restore", file.to_str().unwrap(), "--force"]);
    assert!(over.status.success(), "{}", text(&over.stderr));
    assert!(text(&over.stdout).contains("before-restore-"));
}

#[test]
fn the_administration_commands_change_the_data_and_say_what_they_did() {
    let data = tempfile::tempdir().unwrap();
    // A new folder is a new server: the check passes, the commands have no
    // database to work on.
    assert!(run(data.path(), &["check"]).status.success());
    assert!(!run(data.path(), &["people"]).status.success());
    drop(start(data.path()));
    add_person(data.path(), "ada", false);
    add_person(data.path(), "bo", false);

    let link = run(data.path(), &["setup-link"]);
    assert!(link.status.success());
    assert!(text(&link.stdout).starts_with("http://127.0.0.1:1/setup?token=lfs_"));

    assert!(run(data.path(), &["admin", "add", "ada"]).status.success());
    let list = run(data.path(), &["admin", "list", "--json"]);
    let list: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], "ada");

    let refused = run(data.path(), &["setup-link"]);
    assert!(!refused.status.success());
    assert!(text(&refused.stderr).contains("--force"));
    assert!(
        run(data.path(), &["setup-link", "--force"])
            .status
            .success()
    );

    let last = run(data.path(), &["admin", "remove", "ada"]);
    assert!(!last.status.success());
    assert!(text(&last.stderr).contains("only administrator"));
    let unknown = run(data.path(), &["sign-out", "nobody"]);
    assert!(!unknown.status.success());
    assert!(text(&unknown.stderr).contains("no person"));
    let out = run(data.path(), &["sign-out", "bo"]);
    assert!(text(&out.stdout).contains("0 sign-ins ended"));
    assert!(run(data.path(), &["households"]).status.success());
}

/// What the umask of whoever starts the server would give is not what the
/// data of a family is kept under.
#[cfg(unix)]
#[test]
fn the_data_folder_and_the_database_are_private_to_the_server_user() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("lafamilia");
    let config = |data: &Path| {
        lafamilia_server::config::Config::from_raw(
            lafamilia_server::config::RawConfig {
                public_url: Some("https://f.example.org".into()),
                data_dir: Some(data.to_owned()),
                ..Default::default()
            },
            &|_| None,
        )
        .unwrap()
    };
    // Open, so that the -wal and -shm files exist.
    let state = lafamilia_server::AppState::open(config(&data)).unwrap();
    assert_eq!(mode(&data), 0o700);
    for name in ["lafamilia.db", "lafamilia.db-wal", "lafamilia.db-shm"] {
        assert_eq!(mode(&data.join(name)) & 0o077, 0, "{name}");
    }

    drop(state);

    // A folder that an older version made open is closed at the next start.
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(
        data.join("lafamilia.db"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    drop(lafamilia_server::AppState::open(config(&data)).unwrap());
    assert_eq!(mode(&data), 0o700);
    assert_eq!(mode(&data.join("lafamilia.db")), 0o600);
}

#[test]
fn a_certificate_that_cannot_be_read_is_named_and_the_log_has_no_colours() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("lafamilia.toml");
    std::fs::write(&config, "extra_ca_file = \"/nowhere/ca.crt\"\n").unwrap();
    let out = command(&dir.path().join("data"), 1)
        .env("LAFAMILIA_CONFIG", &config)
        .arg("serve")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = text(&out.stderr);
    assert!(
        said.contains("extra_ca_file, /nowhere/ca.crt") && !said.contains("data folder"),
        "{said}"
    );
    assert!(!said.contains('\u{1b}'), "{said}");
}
