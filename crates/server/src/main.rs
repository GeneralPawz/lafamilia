use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use lafamilia_server::config::Config;
use lafamilia_server::{AppState, router, setup};

#[derive(Parser)]
#[command(name = "lafamilia-server", version, about = "The La Familia server")]
struct Cli {
    /// The configuration file. Without one, the settings come from the
    /// LAFAMILIA_* environment variables.
    #[arg(long, short, global = true, env = "LAFAMILIA_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the server.
    Serve,
    /// Reads the configuration and says whether the server would start with it.
    Check,
    /// Asks the running server on this machine whether it is ready. For
    /// container health checks.
    Healthcheck,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("LAFAMILIA_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    match cli.command {
        Command::Check => {
            println!(
                "The configuration is good: {} at {}",
                config.name, config.public_url
            );
            ExitCode::SUCCESS
        }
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

async fn serve(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    if config.allow_http {
        tracing::warn!("allow_http is set: plain http is accepted. Use this for testing only");
    }
    let listen = config.listen;
    let state = AppState::open(config)?;
    let _clean_up = state.spawn_clean_up();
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
