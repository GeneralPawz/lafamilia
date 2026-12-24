use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use lafamilia_server::backup::{self, Target};
use lafamilia_server::config::Config;
use lafamilia_server::lock::DataLock;
use lafamilia_server::{AppState, admin, router, setup};
use std::io::{IsTerminal, Write};

#[derive(Parser)]
#[command(name = "lafamilia-server", version, about = "The La Familia server")]
struct Cli {
    /// The configuration file. Without one, the settings come from the
    /// LAFAMILIA_* environment variables.
    #[arg(long, short, global = true, env = "LAFAMILIA_CONFIG")]
    config: Option<PathBuf>,
    /// Print what a command reports as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the server.
    Serve,
    /// Checks the configuration and the data folder: the database is whole,
    /// its foreign keys hold, and the server's key opens the sealed secrets.
    /// Prints sizes and counts. Exits 0 when all is well, 1 when not.
    Check,
    /// Asks the running server on this machine whether it is ready. For
    /// container health checks.
    Healthcheck,
    /// Makes a backup while the server runs.
    ///
    /// A backup holds the family's data and the server's key: whoever has
    /// the file can read everything on the server except what the apps
    /// sealed for themselves (the health vaults), and can open the identity
    /// providers' secrets. Encrypt it before it leaves this machine, for
    /// example with age or restic. It is not encrypted here.
    Backup {
        /// A new file ending in .tar.zst, an existing directory (the backup
        /// is named by its time), or - for standard output, to pipe:
        /// `docker compose exec -T server lafamilia-server backup - > file`.
        target: String,
        /// With a directory: afterwards delete the oldest backups that this
        /// command made there, so that this many are left.
        #[arg(long, value_name = "N")]
        keep: Option<usize>,
    },
    /// Puts a backup into the data folder. The server must be stopped. The
    /// backup is checked completely before anything changes.
    Restore {
        /// The backup, or - for standard input.
        file: String,
        /// Allow a data folder that is not empty: what is there is moved
        /// aside into `before-restore-<time>`, not deleted.
        #[arg(long)]
        force: bool,
        /// Keep the sign-ins and open invitations the backup holds. Without
        /// it everybody signs in again, since a sign-in ended after the
        /// backup was made would work again. For moving a server to another
        /// machine.
        #[arg(long)]
        keep_sign_ins: bool,
    },
    /// Who administers the server.
    Admin {
        #[command(subcommand)]
        action: AdminAction,
    },
    /// Lists the people who signed in.
    People,
    /// Lists the households and their members.
    Households,
    /// Prints a new setup link while nobody administers the server, which
    /// replaces the old one. With --force also when somebody does: whoever
    /// signs in through it becomes one more administrator, and the link ends
    /// with the next start of the server.
    SetupLink {
        #[arg(long)]
        force: bool,
    },
    /// Ends every sign-in of a person; their phones sign in again.
    SignOut {
        /// The person's id, as `people` lists it.
        person: String,
    },
}

#[derive(Subcommand)]
enum AdminAction {
    /// Lists the administrators.
    List,
    /// Makes a person an administrator.
    Add { person: String },
    /// Ends a person's administration. The last administrator cannot be
    /// removed.
    Remove { person: String },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("LAFAMILIA_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        // Colours are for a terminal; in a log they are noise around the setup link.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .init();

    let config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let json = cli.json;
    match cli.command {
        Command::Check => check(&config, json),
        Command::Backup { target, keep } => finish(backup_command(&config, &target, keep, json)),
        Command::Restore {
            file,
            force,
            keep_sign_ins,
        } => finish(restore_command(&config, &file, force, keep_sign_ins, json)),
        Command::Admin { action } => finish(admin_command(&config, &action, json)),
        Command::People => finish(people_command(&config, json)),
        Command::Households => finish(households_command(&config, json)),
        Command::SetupLink { force } => finish(setup_link_command(&config, force, json)),
        Command::SignOut { person } => finish(sign_out_command(&config, &person, json)),
        Command::Healthcheck => match healthcheck(config.listen) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("not ready: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Serve => {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("cannot start: {error}");
                    return ExitCode::FAILURE;
                }
            };
            match runtime.block_on(serve(config)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

type Failure = Box<dyn std::error::Error>;

fn finish(result: Result<(), Failure>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn print_json(value: &impl serde::Serialize) -> Result<(), Failure> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn check(config: &Config, json: bool) -> ExitCode {
    let report = admin::check(&config.data_dir);
    if json {
        let shown = serde_json::json!({
            "name": config.name,
            "public_url": config.public_url,
            "data_dir": config.data_dir,
            "ok": report.ok,
            "checks": report.checks,
            "sizes": report.sizes,
            "counts": report.counts.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
        });
        let _ = print_json(&shown);
    } else {
        println!(
            "The configuration is good: {} at {}",
            config.name, config.public_url
        );
        println!("Data folder: {}", config.data_dir.display());
        for check in &report.checks {
            let mark = if check.ok { "ok  " } else { "FAIL" };
            println!("{mark} {}: {}", check.name, check.detail);
        }
        if report.sizes.database_bytes > 0 {
            println!("database: {} bytes", report.sizes.database_bytes);
        }
        for (table, n) in &report.counts {
            println!("{table}: {n}");
        }
    }
    if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn backup_command(
    config: &Config,
    target: &str,
    keep: Option<usize>,
    json: bool,
) -> Result<(), Failure> {
    let reminder = "This backup holds the family's data and the server's key. Whoever has it \
                    can read everything except sealed health data. Encrypt it before it leaves \
                    this machine (age, restic).";
    if target == "-" {
        if keep.is_some() {
            return Err("--keep needs a directory".into());
        }
        let stdout = std::io::stdout();
        if stdout.is_terminal() {
            return Err("standard output is a terminal: pipe it or redirect it to a file".into());
        }
        let mut out = std::io::BufWriter::new(stdout.lock());
        let manifest = backup::write(&config.data_dir, &mut out, now())?;
        out.flush()?;
        // Standard output is the archive; the report goes to standard error.
        eprintln!(
            "Backup written to standard output: {} files, schema version {}",
            manifest.files.len(),
            manifest.schema_version
        );
        if !json {
            eprintln!("{reminder}");
        }
        return Ok(());
    }
    let made = backup::backup(&config.data_dir, &Target::parse(target)?, keep, now())?;
    if json {
        return print_json(&made);
    }
    let path = made.path.as_deref().map(|p| p.display().to_string());
    println!(
        "Backup written: {} ({} bytes, {} files, schema version {})",
        path.unwrap_or_default(),
        made.bytes,
        made.manifest.files.len(),
        made.manifest.schema_version
    );
    for removed in &made.removed {
        println!("Deleted the older backup {}", removed.display());
    }
    eprintln!("{reminder}");
    Ok(())
}

fn restore_command(
    config: &Config,
    file: &str,
    force: bool,
    keep_sign_ins: bool,
    json: bool,
) -> Result<(), Failure> {
    let restored = if file == "-" {
        backup::restore_with(
            &config.data_dir,
            std::io::stdin().lock(),
            force,
            now(),
            keep_sign_ins,
        )?
    } else {
        let input = std::fs::File::open(file).map_err(|e| format!("cannot read {file}: {e}"))?;
        backup::restore_with(
            &config.data_dir,
            std::io::BufReader::new(input),
            force,
            now(),
            keep_sign_ins,
        )?
    };
    if json {
        return print_json(&restored);
    }
    println!(
        "Restored {} files, made at {}, schema version {}.",
        restored.manifest.files.len(),
        backup::stamp(restored.manifest.created_at),
        restored.manifest.schema_version
    );
    if let Some(aside) = &restored.moved_aside {
        println!("The data that was there is in {}.", aside.display());
    }
    if restored.sign_ins_ended {
        println!(
            "Every sign-in and open invitation was ended: everybody signs in again. \
             Use --keep-sign-ins to keep them when moving a server to another machine."
        );
    }
    println!("Run `check`, then start the server.");
    Ok(())
}

fn admin_command(config: &Config, action: &AdminAction, json: bool) -> Result<(), Failure> {
    let mut conn = admin::open(&config.data_dir)?;
    match action {
        AdminAction::List => {
            let admins = admin::people(&conn, true)?;
            print_people(&admins, json)
        }
        AdminAction::Add { person } => {
            let changed = admin::set_admin(&mut conn, person, true)?;
            report_change(
                json,
                person,
                "admin",
                changed,
                "is an administrator now",
                "was one already",
            )
        }
        AdminAction::Remove { person } => {
            let changed = admin::set_admin(&mut conn, person, false)?;
            report_change(
                json,
                person,
                "removed",
                changed,
                "is no administrator any more",
                "was none",
            )
        }
    }
}

fn report_change(
    json: bool,
    person: &str,
    what: &str,
    changed: bool,
    done: &str,
    unchanged: &str,
) -> Result<(), Failure> {
    if json {
        print_json(&serde_json::json!({ "person": person, what: true, "changed": changed }))
    } else {
        println!("{person} {}", if changed { done } else { unchanged });
        Ok(())
    }
}

fn people_command(config: &Config, json: bool) -> Result<(), Failure> {
    let conn = admin::open(&config.data_dir)?;
    print_people(&admin::people(&conn, false)?, json)
}

fn print_people(people: &[admin::PersonRow], json: bool) -> Result<(), Failure> {
    if json {
        return print_json(&people);
    }
    if people.is_empty() {
        println!("Nobody.");
    }
    for person in people {
        let role = if person.instance_admin {
            "  [administrator]"
        } else {
            ""
        };
        println!("{}  {}{role}", person.id, person.name);
        if let Some(email) = &person.email {
            println!("    email {email} (a profile, not an identity)");
        }
        println!("    {} households", person.households);
        for identity in &person.identities {
            println!(
                "    signs in as {} at {} (last {})",
                identity.subject,
                identity.issuer,
                backup::stamp(identity.last_sign_in)
            );
        }
    }
    Ok(())
}

fn households_command(config: &Config, json: bool) -> Result<(), Failure> {
    let conn = admin::open(&config.data_dir)?;
    let households = admin::households(&conn)?;
    if json {
        return print_json(&households);
    }
    if households.is_empty() {
        println!("No households.");
    }
    for household in &households {
        println!(
            "{}  {} ({} spaces)",
            household.id, household.name, household.spaces
        );
        for member in &household.members {
            println!("    {}  {}  {}", member.person_id, member.name, member.role);
        }
    }
    Ok(())
}

fn setup_link_command(config: &Config, force: bool, json: bool) -> Result<(), Failure> {
    let conn = admin::open(&config.data_dir)?;
    let link = admin::setup_link(&conn, &config.public_url, force)?;
    if json {
        print_json(&serde_json::json!({ "link": link }))
    } else {
        println!("{link}");
        Ok(())
    }
}

fn sign_out_command(config: &Config, person: &str, json: bool) -> Result<(), Failure> {
    let mut conn = admin::open(&config.data_dir)?;
    let ended = admin::sign_out(&mut conn, person)?;
    if json {
        print_json(&serde_json::json!({ "person": person, "grants_ended": ended }))
    } else {
        println!("{person}: {ended} sign-ins ended");
        Ok(())
    }
}

async fn serve(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    if config.allow_http {
        tracing::warn!("allow_http is set: plain http is accepted. Use this for testing only");
    }
    let listen = config.listen;
    // Held until the server ends: a restore refuses while it is.
    let _in_use = DataLock::acquire(&config.data_dir)?;
    let state = AppState::open(config)?;
    let _clean_up = state.spawn_clean_up();
    state.spawn_push();
    if let Some(link) = setup::prepare(&state).await? {
        // The link is the key to the server until somebody has claimed it,
        // so it goes to the log of whoever runs the server and nowhere else.
        tracing::info!("This server has no administrator yet. Open this link to set it up:");
        tracing::info!("{link}");
    }
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!(
        "{} listens on {listen} as {}",
        state.config.name,
        state.config.public_url
    );
    let live = state.live.clone();
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown().await;
        // Open streams would keep the shutdown waiting.
        live.stop();
    })
    .await?;
    Ok(())
}

async fn shutdown() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("the terminate signal can be listened for");
        tokio::select! {
            () = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    interrupt.await;
}

fn healthcheck(listen: std::net::SocketAddr) -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
    use std::time::Duration;

    // A server that listens on every address is asked on this machine's own.
    let address = match listen {
        SocketAddr::V4(a) if a.ip().is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, a.port()))
        }
        SocketAddr::V6(a) if a.ip().is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, a.port()))
        }
        other => other,
    };
    let wait = Duration::from_secs(3);
    let mut stream = TcpStream::connect_timeout(&address, wait)?;
    stream.set_read_timeout(Some(wait))?;
    stream.set_write_timeout(Some(wait))?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        lafamilia_api::paths::READYZ
    );
    stream.write_all(request.as_bytes())?;
    let mut answer = Vec::new();
    stream.take(256).read_to_end(&mut answer)?;
    if answer.starts_with(b"HTTP/1.1 200") {
        Ok(())
    } else {
        Err(std::io::Error::other("the server did not answer 200"))
    }
}
