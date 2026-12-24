//! `lafamilia`: La Familia on the command line. A client on the core, for
//! tests, scripting and people who like terminals. The core decides; this
//! only asks, over reqwest and with a file for its secrets.

mod clock;
mod commands;
mod error;
mod login;
mod names;
mod store;
mod transport;

use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use lafamilia_core::MemberRole;

use crate::commands::{Ctx, Out};
use crate::error::{Fail, OK};

#[derive(Parser)]
#[command(
    name = "lafamilia",
    version,
    about = "La Familia on the command line",
    long_about = "La Familia on the command line.\n\n\
        A profile keeps its state in $XDG_DATA_HOME/lafamilia/<profile>/ (without \
        XDG_DATA_HOME, ~/.local/share/lafamilia/<profile>/): the core's database, and \
        secrets.json, which holds the sign-in. Whoever can read secrets.json is signed \
        in as you, so treat it like a password; it is made readable by you alone and a \
        copy that others can read is refused.\n\n\
        Edits are made on this machine and wait until `lafamilia sync`.",
    after_help = "Exit codes: 0 done, 1 failed, 2 wrong usage or a name that fits no \
        or several things, 3 not signed in."
)]
struct Cli {
    /// The profile: one server, one person, one folder of state.
    #[arg(
        long,
        global = true,
        default_value = "default",
        env = "LAFAMILIA_PROFILE"
    )]
    profile: String,
    /// Accept a server on plain http. For development servers only.
    #[arg(long, global = true)]
    allow_http: bool,
    /// Print JSON instead of text, for every command.
    #[arg(long, global = true)]
    json: bool,
    /// The household, by name or id, when the person has several.
    #[arg(long, global = true)]
    household: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Role {
    Admin,
    Adult,
    Teen,
    Child,
    Guest,
}

#[derive(Subcommand)]
enum Command {
    /// Signs in through the browser, which is sent back to a port of 127.0.0.1.
    Login {
        /// The server's address.
        server: String,
        /// The identity provider, if the server offers several.
        #[arg(long)]
        provider: Option<String>,
        /// Open the browser (the address is printed either way).
        #[arg(long)]
        open: bool,
    },
    /// Signs out and forgets the sign-in. Where the health key of the person
    /// is on this machine, it refuses unless asked to delete it too.
    Logout {
        /// Delete the health key and the health records on this machine.
        /// Without a recovery key or another phone they are gone for good.
        #[arg(long)]
        delete_health_key: bool,
    },
    /// Says who is signed in where. Exit 3 when nobody is.
    Status,
    /// Sends the edits that wait and takes in what others did.
    Sync,
    /// Lists the households.
    Households,
    /// Households.
    #[command(subcommand)]
    Household(Household),
    /// Makes an invitation into the household.
    Invite {
        #[arg(value_enum)]
        role: Role,
    },
    /// Joins a household with an invitation code or link.
    Join { code: String },
    /// Chores.
    #[command(subcommand)]
    Task(Task),
    /// The calendar.
    #[command(subcommand)]
    Event(Event),
    /// The shared shopping list.
    #[command(subcommand)]
    Shop(Shop),
    /// Recipes.
    #[command(subcommand)]
    Recipe(Recipe),
    /// Looks for things in the home's inventory.
    Find {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Prints the household's records as raw JSON.
    Records {
        /// Only records of this kind.
        #[arg(long)]
        kind: Option<String>,
    },
    /// Prints changes as others make them, until interrupted.
    Watch,
}

#[derive(Subcommand)]
enum Household {
    /// Founds a household (the server's administrator may).
    Create {
        #[arg(required = true)]
        name: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Shop {
    /// Lists what is to buy, by section, and what is ticked.
    List,
    /// Adds what a line says, such as "2 l Milch".
    Add {
        #[arg(required = true)]
        line: Vec<String>,
    },
    /// Ticks an entry off, by id or name.
    Tick {
        #[arg(required = true)]
        entry: Vec<String>,
    },
    /// Finishes the shopping: ticked entries go, and are booked into the inventory.
    Done,
}

#[derive(Subcommand)]
enum Recipe {
    /// Lists the recipes.
    List,
    /// Reads the recipe of a web page, saves it and prints its id.
    Import {
        /// The page's address (https).
        url: String,
    },
}

#[derive(Subcommand)]
enum Task {
    /// Lists the tasks that are not done.
    List {
        /// The done ones too.
        #[arg(long)]
        all: bool,
    },
    /// Adds a task from one line, such as "Müll jeden Dienstag um 8".
    Add {
        #[arg(required = true)]
        line: Vec<String>,
    },
    /// Does a task, by id or name.
    Done {
        #[arg(required = true)]
        task: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Event {
    /// Lists what is on in the next days.
    List {
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// Adds an event from one line, such as "Zahnarzt morgen 15 bis 16 Uhr".
    Add {
        #[arg(required = true)]
        line: Vec<String>,
    },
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

fn show(out: &Out, json: bool) {
    if json {
        if !out.json.is_null() {
            println!("{}", out.json);
        }
    } else if !out.text.is_empty() {
        println!("{}", out.text);
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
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
    match runtime.block_on(run(cli)) {
        Ok(out) => {
            show(&out, json);
            ExitCode::from(if out.code == 0 { OK } else { out.code })
        }
        Err(fail) => {
            if json {
                eprintln!("{}", serde_json::json!({"error": fail.message()}));
            } else {
                eprintln!("lafamilia: {}", fail.message());
            }
            ExitCode::from(fail.code())
        }
    }
}

async fn run(cli: Cli) -> Result<Out, Fail> {
    let ctx = Ctx {
        profile: cli.profile,
        allow_http: cli.allow_http,
        household: cli.household,
    };
    let words = |w: Vec<String>| w.join(" ");
    match cli.command {
        Command::Login {
            server,
            provider,
            open,
        } => commands::login(&ctx, &server, provider, open).await,
        Command::Logout { delete_health_key } => commands::logout(&ctx, delete_health_key).await,
        Command::Status => commands::status(&ctx),
        Command::Sync => commands::sync(&ctx).await,
        Command::Households => commands::households(&ctx).await,
        Command::Household(Household::Create { name }) => {
            commands::household_create(&ctx, &words(name)).await
        }
        Command::Invite { role } => commands::invite(&ctx, role.into()).await,
        Command::Join { code } => commands::join(&ctx, &code).await,
        Command::Task(Task::List { all }) => commands::task_list(&ctx, all).await,
        Command::Task(Task::Add { line }) => commands::task_add(&ctx, &words(line)).await,
        Command::Task(Task::Done { task }) => commands::task_done(&ctx, &words(task)).await,
        Command::Event(Event::List { days }) => commands::event_list(&ctx, days).await,
        Command::Event(Event::Add { line }) => commands::event_add(&ctx, &words(line)).await,
        Command::Shop(Shop::List) => commands::shop_list(&ctx).await,
        Command::Shop(Shop::Add { line }) => commands::shop_add(&ctx, &words(line)).await,
        Command::Shop(Shop::Tick { entry }) => commands::shop_tick(&ctx, &words(entry)).await,
        Command::Shop(Shop::Done) => commands::shop_done(&ctx).await,
        Command::Recipe(Recipe::List) => commands::recipe_list(&ctx).await,
        Command::Recipe(Recipe::Import { url }) => commands::recipe_import(&ctx, &url).await,
        Command::Find { words: w } => commands::find(&ctx, &words(w)).await,
        Command::Records { kind } => commands::records(&ctx, kind.as_deref()).await,
        Command::Watch => {
            let json = cli.json;
            commands::watch(&ctx, |out| {
                show(out, json);
            })
            .await?;
            Ok(Out {
                json: serde_json::Value::Null,
                text: String::new(),
                code: 0,
            })
        }
    }
}
