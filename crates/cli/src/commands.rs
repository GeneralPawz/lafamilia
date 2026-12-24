//! The commands. Each one asks the core and returns what to print.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lafamilia_core::{
    Account, AgendaKind, Core, CoreConfig, CoreError, EntryInfo, EventDraft, HouseholdInfo,
    MemberRole, PlainHttp, QuickEntry, QuickPerson, RepeatRule, Status, TaskDraft, TaskInfo,
    TaskState, read_quick,
};
use serde_json::{Value, json};

use crate::clock::{self, Clock};
use crate::error::Fail;
use crate::names::pick;
use crate::store::{FileStore, make_private_dir};
use crate::transport::{self, Http};
use crate::{login, store};

/// The name this program signs in under at the server.
const CLIENT_ID: &str = "lafamilia-cli";
/// A redirect address for what does not sign in: the core wants one.
const NO_REDIRECT: &str = "http://127.0.0.1/callback";

/// What a command prints: JSON for `--json`, text otherwise.
pub struct Out {
    pub json: Value,
    pub text: String,
    pub code: u8,
}

impl Out {
    fn new(json: Value, text: impl Into<String>) -> Self {
        Self {
            json,
            text: text.into(),
            code: 0,
        }
    }
}

/// What every command shares.
pub struct Ctx {
    pub profile: String,
    pub allow_http: bool,
    pub household: Option<String>,
}

impl Ctx {
    fn dir(&self) -> Result<PathBuf, Fail> {
        store::profile_dir(&self.profile)
    }

    fn core(&self, redirect: &str) -> Result<Arc<Core>, Fail> {
        let dir = self.dir()?;
        make_private_dir(&dir).map_err(Fail::failed)?;
        let secrets = FileStore::open(&dir).map_err(Fail::failed)?;
        let http = Http::new().map_err(Fail::failed)?;
        let config = CoreConfig {
            db_path: dir.join("core.db").to_string_lossy().into_owned(),
            client_id: CLIENT_ID.to_owned(),
            redirect_uri: redirect.to_owned(),
            files_dir: dir.join("photos").to_string_lossy().into_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            plain_http: if self.allow_http {
                PlainHttp::Loopback
            } else {
                PlainHttp::Never
            },
        };
        Ok(Core::open(config, Arc::new(http), Arc::new(secrets))?)
    }

    /// The core of a signed-in profile, and who is signed in.
    fn signed_in(&self) -> Result<(Arc<Core>, Account), Fail> {
        let core = self.core(NO_REDIRECT)?;
        match core.status()? {
            Status::SignedIn { account, .. } => Ok((core, account)),
            Status::NoServer | Status::SignedOut { .. } => Err(Fail::signed_out()),
        }
    }

    /// The household the command is about: the only one, or the one named
    /// with `--household`.
    async fn family(&self) -> Result<Family, Fail> {
        let (core, account) = self.signed_in()?;
        let mut households = core.households()?;
        if households.is_empty() {
            households = core.refresh_households().await?;
        }
        let household = match (&self.household, households.len()) {
            (Some(query), _) => {
                pick("household", &households, query, |h| &h.id, |h| &h.name)?.clone()
            }
            (None, 0) => {
                return Err(Fail::failed(
                    "no household yet: `lafamilia join <code>` with an invitation",
                ));
            }
            (None, 1) => households.remove(0),
            (None, _) => {
                let mut message = "several households; name one with --household:".to_owned();
                for h in &households {
                    message.push_str(&format!("\n  {}  {}", short(&h.id), h.name));
                }
                return Err(Fail::usage(message));
            }
        };
        Ok(Family {
            space: household.shared_space.clone(),
            core,
            account,
            household,
        })
    }
}

struct Family {
    core: Arc<Core>,
    account: Account,
    household: HouseholdInfo,
    /// The space every member shares.
    space: String,
}

fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

fn role_name(role: MemberRole) -> &'static str {
    match role {
        MemberRole::Admin => "admin",
        MemberRole::Adult => "adult",
        MemberRole::Teen => "teen",
        MemberRole::Child => "child",
        MemberRole::Guest => "guest",
    }
}

fn household_json(h: &HouseholdInfo) -> Value {
    json!({
        "id": h.id,
        "name": h.name,
        "role": role_name(h.role),
        "shared_space": h.shared_space,
        "personal_space": h.personal_space,
        "members": h.members.iter().map(|m| json!({
            "person_id": m.person_id,
            "name": m.name,
            "role": role_name(m.role),
        })).collect::<Vec<_>>(),
    })
}

fn account_json(a: &Account) -> Value {
    json!({
        "person_id": a.person_id,
        "name": a.name,
        "instance_admin": a.instance_admin,
    })
}

// ---- signing in and out ----

pub async fn login(
    ctx: &Ctx,
    server: &str,
    provider: Option<String>,
    open: bool,
) -> Result<Out, Fail> {
    let (listener, redirect) = login::listen().await?;
    let core = ctx.core(&redirect)?;
    let info = core.connect(server.to_owned()).await.map_err(|e| match e {
        CoreError::Insecure => Fail::usage(
            "the address is not secure: use https, or --allow-http for a development server",
        ),
        other => other.into(),
    })?;
    let address = core.begin_sign_in(provider)?;
    let state = url::Url::parse(&address)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .ok_or_else(|| Fail::failed("the sign-in address holds no state"))?;
    eprintln!(
        "Open this address in a browser to sign in to {}:\n{address}",
        info.name
    );
    if open && !open_browser(&address) {
        eprintln!("(no browser could be started: open the address yourself)");
    }
    eprintln!("Waiting for the answer on {redirect} ...");
    let answer = login::wait(&listener, &redirect, &state).await?;
    let finished = core.finish_sign_in(answer.callback.clone()).await;
    answer.reply(finished.is_ok()).await;
    let account = finished?;
    Ok(Out::new(
        json!({"server": info.url, "account": account_json(&account)}),
        format!("Signed in to {} as {}", info.name, account.name),
    ))
}

fn open_browser(address: &str) -> bool {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(address)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

pub async fn logout(ctx: &Ctx, delete_health_key: bool) -> Result<Out, Fail> {
    let core = ctx.core(NO_REDIRECT)?;
    if delete_health_key {
        core.allow_health_wipe();
    }
    match core.sign_out().await {
        Err(CoreError::HealthOfOther { .. }) => {
            return Err(Fail::usage(
                "this machine holds a health key, perhaps the only one: signing out deletes it \
                 and the health records with it. Run `lafamilia logout --delete-health-key` if \
                 that is meant",
            ));
        }
        other => other?,
    }
    Ok(Out::new(json!({"signed_in": false}), "Signed out"))
}

pub fn status(ctx: &Ctx) -> Result<Out, Fail> {
    let core = ctx.core(NO_REDIRECT)?;
    Ok(match core.status()? {
        Status::NoServer => Out {
            code: 3,
            ..Out::new(json!({"signed_in": false, "server": null}), "No server")
        },
        Status::SignedOut { server } => Out {
            code: 3,
            ..Out::new(
                json!({"signed_in": false, "server": server.url}),
                format!("Not signed in to {} ({})", server.name, server.url),
            )
        },
        Status::SignedIn { server, account } => {
            let waiting = core.waiting_edits()?;
            Out::new(
                json!({
                    "signed_in": true,
                    "server": server.url,
                    "server_name": server.name,
                    "account": account_json(&account),
                    "waiting_edits": waiting,
                }),
                format!(
                    "Signed in to {} ({}) as {}; {waiting} edits wait for the server",
                    server.name, server.url, account.name
                ),
            )
        }
    })
}

// ---- households ----

pub async fn sync(ctx: &Ctx) -> Result<Out, Fail> {
    let (core, _) = ctx.signed_in()?;
    let s = core.sync().await?;
    Ok(Out::new(
        json!({"sent": s.sent, "received": s.received, "rejected": s.rejected}),
        format!(
            "Sent {}, received {}, refused {}",
            s.sent, s.received, s.rejected
        ),
    ))
}

pub async fn households(ctx: &Ctx) -> Result<Out, Fail> {
    let (core, _) = ctx.signed_in()?;
    let all = core.refresh_households().await?;
    let text = all
        .iter()
        .map(|h| {
            format!(
                "{}  {}  {}  {} members",
                short(&h.id),
                h.name,
                role_name(h.role),
                h.members.len()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Out::new(
        Value::Array(all.iter().map(household_json).collect()),
        text,
    ))
}

pub async fn invite(ctx: &Ctx, role: MemberRole) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let made = family
        .core
        .invite(family.household.id.clone(), role)
        .await?;
    Ok(Out::new(
        json!({"code": made.code, "link": made.link, "expires_in_seconds": made.expires_in_seconds}),
        format!(
            "{}\n{}\nvalid for {} minutes",
            made.code,
            made.link,
            made.expires_in_seconds / 60
        ),
    ))
}

pub async fn join(ctx: &Ctx, code: &str) -> Result<Out, Fail> {
    let (core, _) = ctx.signed_in()?;
    let joined = core.accept_invitation(code.to_owned()).await?;
    Ok(Out::new(
        household_json(&joined),
        format!("Joined {} as {}", joined.name, role_name(joined.role)),
    ))
}

pub async fn household_create(ctx: &Ctx, name: &str) -> Result<Out, Fail> {
    let (core, _) = ctx.signed_in()?;
    let made = core.create_household(name.to_owned()).await?;
    Ok(Out::new(
        household_json(&made),
        format!("Created {}  {}", short(&made.id), made.name),
    ))
}

// ---- tasks ----

fn state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Overdue => "overdue",
        TaskState::Today => "today",
        TaskState::Upcoming => "upcoming",
        TaskState::Whenever => "whenever",
        TaskState::Waiting => "waiting",
        TaskState::Done => "done",
        TaskState::Paused => "paused",
    }
}

fn task_json(t: &TaskInfo) -> Value {
    json!({
        "id": t.id,
        "name": t.name,
        "state": state_name(t.state),
        "day": t.day,
        "time": t.time,
        "due": t.due,
        "days_left": t.days_left,
        "points": t.points,
        "who": t.who,
    })
}

/// What the members' names make of `@name` in a line.
fn people(family: &Family) -> Vec<QuickPerson> {
    family
        .household
        .members
        .iter()
        .map(|m| QuickPerson {
            id: m.person_id.clone(),
            name: m.name.clone(),
        })
        .collect()
}

fn read_line(family: &Family, clock: &Clock, line: &str) -> Result<QuickEntry, Fail> {
    Ok(read_quick(
        line.to_owned(),
        clock.today(),
        clock.time(),
        people(family),
    )?)
}

pub async fn task_list(ctx: &Ctx, all: bool) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let tasks: Vec<TaskInfo> = family
        .core
        .tasks(family.space.clone(), clock.today())?
        .into_iter()
        .filter(|t| all || t.state != TaskState::Done)
        .collect();
    let text = tasks
        .iter()
        .map(|t| {
            format!(
                "{}  {:<8}  {:<10}  {}",
                short(&t.id),
                state_name(t.state),
                t.due.as_deref().unwrap_or("-"),
                t.name
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Out::new(
        Value::Array(tasks.iter().map(task_json).collect()),
        text,
    ))
}

pub async fn task_add(ctx: &Ctx, line: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let q = read_line(&family, &clock, line)?;
    let draft = TaskDraft {
        id: String::new(),
        name: q.text,
        note: String::new(),
        room: None,
        day: q.day,
        time: q.time,
        repeat: q.repeat,
        who: q.people,
        rotates: false,
        points: 0,
        check: false,
        steps: Vec::new(),
    };
    let id = family
        .core
        .save_task(family.space.clone(), draft, clock.today())?;
    let task = family.core.task(family.space.clone(), id, clock.today())?;
    Ok(Out::new(
        task_json(&task),
        format!("Added {}  {}", short(&task.id), task.name),
    ))
}

pub async fn task_done(ctx: &Ctx, query: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let open: Vec<TaskInfo> = family
        .core
        .tasks(family.space.clone(), clock.today())?
        .into_iter()
        .filter(|t| {
            matches!(
                t.state,
                TaskState::Overdue | TaskState::Today | TaskState::Upcoming | TaskState::Whenever
            )
        })
        .collect();
    let task = pick("open task", &open, query, |t| &t.id, |t| &t.name)?;
    let done = family.core.complete_task(
        family.space.clone(),
        task.id.clone(),
        family.account.person_id.clone(),
        clock.today(),
    )?;
    Ok(Out::new(
        json!({"task": task.id, "name": task.name, "done": done}),
        format!("Done: {}", task.name),
    ))
}

// ---- shopping ----

/// What the shared shopping list is called where it is made.
const SHOPPING: &str = "Shopping";

fn entry_json(e: &EntryInfo) -> Value {
    json!({
        "id": e.id,
        "name": e.name,
        "quantity": e.quantity,
        "unit": e.unit,
        "section": e.section,
        "by": e.by,
        "done_at": e.done_at,
        "done_by": e.done_by,
    })
}

fn entry_line(e: &EntryInfo) -> String {
    let amount = match (e.quantity, e.unit.is_empty()) {
        (Some(q), true) => format!("{q} "),
        (Some(q), false) => format!("{q} {} ", e.unit),
        (None, _) => String::new(),
    };
    format!("{}  {amount}{}", short(&e.id), e.name)
}

/// The household's shopping list, made if there is none: its id.
fn shopping_id(family: &Family) -> Result<String, Fail> {
    Ok(family
        .core
        .shopping_list(family.space.clone(), SHOPPING.to_owned())?)
}

pub async fn shop_list(ctx: &Ctx) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let list = shopping_id(&family)?;
    let view = family.core.list(family.space.clone(), list)?;
    let mut lines = Vec::new();
    for group in &view.open {
        if !group.section.is_empty() {
            lines.push(format!("{}:", group.section));
        }
        lines.extend(group.entries.iter().map(|e| format!("  {}", entry_line(e))));
    }
    lines.extend(view.done.iter().map(|e| format!("  [x] {}", entry_line(e))));
    Ok(Out::new(
        json!({
            "id": view.info.id,
            "name": view.info.name,
            "open": view.open.iter().map(|group| json!({
                "section": group.section,
                "entries": group.entries.iter().map(entry_json).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "done": view.done.iter().map(entry_json).collect::<Vec<_>>(),
        }),
        lines.join("\n"),
    ))
}

pub async fn shop_add(ctx: &Ctx, line: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let list = shopping_id(&family)?;
    let id = family.core.add_quick(
        family.space.clone(),
        list.clone(),
        line.to_owned(),
        family.account.person_id.clone(),
    )?;
    let view = family.core.list(family.space.clone(), list)?;
    let entry = view
        .open
        .iter()
        .flat_map(|group| &group.entries)
        .find(|e| e.id == id)
        .ok_or_else(|| Fail::failed("the new entry is not on the list"))?;
    Ok(Out::new(
        entry_json(entry),
        format!("Added {}", entry_line(entry)),
    ))
}

pub async fn shop_tick(ctx: &Ctx, query: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let list = shopping_id(&family)?;
    let view = family.core.list(family.space.clone(), list)?;
    let open: Vec<&EntryInfo> = view.open.iter().flat_map(|g| &g.entries).collect();
    let entry = pick("open item", &open, query, |e| &e.id, |e| &e.name)?;
    family.core.tick_entry(
        family.space.clone(),
        entry.id.clone(),
        family.account.person_id.clone(),
        true,
    )?;
    Ok(Out::new(
        json!({"entry": entry.id, "name": entry.name, "ticked": true}),
        format!("Ticked: {}", entry.name),
    ))
}

pub async fn shop_done(ctx: &Ctx) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let list = shopping_id(&family)?;
    let stocked = family.core.finish_shopping(
        family.space.clone(),
        list,
        family.account.person_id.clone(),
    )?;
    Ok(Out::new(
        json!({"stocked": stocked}),
        format!("Shopping done; {stocked} went into the inventory"),
    ))
}

// ---- recipes ----

pub async fn recipe_list(ctx: &Ctx) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let cards = family
        .core
        .recipes(family.space.clone(), String::new(), None)?;
    let text = cards
        .iter()
        .map(|c| {
            format!(
                "{}  {}{}  {} min  {}/{} in stock",
                short(&c.id),
                if c.favourite { "* " } else { "" },
                c.title,
                c.minutes,
                c.in_stock,
                c.ingredients
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Out::new(
        Value::Array(
            cards
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "title": c.title,
                        "tags": c.tags,
                        "minutes": c.minutes,
                        "servings": c.servings,
                        "favourite": c.favourite,
                        "cooked": c.cooked,
                        "in_stock": c.in_stock,
                        "ingredients": c.ingredients,
                    })
                })
                .collect(),
        ),
        text,
    ))
}

/// Reads the recipe of a web page, saves it, and shows it.
pub async fn recipe_import(ctx: &Ctx, url: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let draft = family.core.import_recipe(url.to_owned()).await?;
    let id = family.core.save_recipe(
        family.space.clone(),
        draft.clone(),
        family.account.person_id.clone(),
    )?;
    let ingredients: Vec<&str> = draft.ingredients.iter().map(|i| i.line.as_str()).collect();
    let mut text = format!("Saved {}  {}", short(&id), draft.title);
    for line in &ingredients {
        text.push_str(&format!("\n  {line}"));
    }
    for (n, step) in draft.steps.iter().enumerate() {
        text.push_str(&format!("\n{}. {step}", n + 1));
    }
    Ok(Out::new(
        json!({
            "id": id,
            "title": draft.title,
            "servings": draft.servings,
            "source": draft.source,
            "ingredients": ingredients,
            "steps": draft.steps,
        }),
        text,
    ))
}

// ---- events ----

pub async fn event_list(ctx: &Ctx, days: u32) -> Result<Out, Fail> {
    if !(1..=400).contains(&days) {
        return Err(Fail::usage("--days is 1 to 400"));
    }
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let agenda = family.core.agenda(
        family.space.clone(),
        clock.today(),
        clock.in_days(i64::from(days) - 1)?,
        clock.today(),
        clock.zone.clone(),
    )?;
    let kind = |k: AgendaKind| match k {
        AgendaKind::Event => "event",
        AgendaKind::Birthday => "birthday",
        AgendaKind::Task => "task",
        AgendaKind::Maintenance => "maintenance",
        AgendaKind::Document => "document",
        AgendaKind::Medication => "medication",
        AgendaKind::Outside => "outside",
    };
    let mut lines = Vec::new();
    for day in &agenda {
        for e in &day.entries {
            let when = match (&e.starts, &e.ends) {
                (Some(s), Some(end)) => format!("{s}-{end}"),
                (Some(s), None) => s.clone(),
                _ => "all day".to_owned(),
            };
            let place = if e.place.is_empty() {
                String::new()
            } else {
                format!("  ({})", e.place)
            };
            lines.push(format!("{}  {:<11}  {}{place}", day.day, when, e.title));
        }
    }
    Ok(Out::new(
        Value::Array(
            agenda
                .iter()
                .map(|day| {
                    json!({"day": day.day, "entries": day.entries.iter().map(|e| json!({
                        "id": e.id,
                        "kind": kind(e.kind),
                        "title": e.title,
                        "place": e.place,
                        "all_day": e.all_day,
                        "starts": e.starts,
                        "ends": e.ends,
                        "done": e.done,
                    })).collect::<Vec<_>>()})
                })
                .collect(),
        ),
        lines.join("\n"),
    ))
}

pub async fn event_add(ctx: &Ctx, line: &str) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let q = read_line(&family, &clock, line)?;
    let start_day = q.day.clone().unwrap_or_else(|| clock.today());
    let (end_day, end_time) = match (&q.time, &q.end_time, q.minutes) {
        (None, None, None) => (start_day.clone(), None),
        (Some(_), Some(end), _) => (start_day.clone(), Some(end.clone())),
        (Some(start), None, Some(minutes)) => {
            let (day, time) = clock::after(&start_day, start, minutes)?;
            (day, Some(time))
        }
        _ => {
            return Err(Fail::usage(
                "an event with a time needs its end: say until when or for how long",
            ));
        }
    };
    let draft = EventDraft {
        id: String::new(),
        title: q.text,
        note: String::new(),
        place: String::new(),
        start_day,
        start_time: q.time,
        end_day,
        end_time,
        zone: clock.zone.clone(),
        repeat: q.repeat,
        until: None,
        who: q.people,
        remind: Vec::new(),
    };
    let id = family.core.save_event(family.space.clone(), draft)?;
    let event = family.core.event(family.space.clone(), id)?;
    let when = match (&event.start_time, &event.end_time) {
        (Some(s), Some(e)) => format!("{} {s}-{e}", event.start_day),
        _ => format!("{} all day", event.start_day),
    };
    Ok(Out::new(
        json!({
            "id": event.id,
            "title": event.title,
            "start_day": event.start_day,
            "start_time": event.start_time,
            "end_day": event.end_day,
            "end_time": event.end_time,
            "zone": event.zone,
            "repeats": event.repeat != RepeatRule::Never,
        }),
        format!("Added {}  {}  {when}", short(&event.id), event.title),
    ))
}

// ---- inventory and records ----

pub async fn find(ctx: &Ctx, words: &str) -> Result<Out, Fail> {
    if words.trim().is_empty() {
        return Err(Fail::usage("say what to look for"));
    }
    let family = ctx.family().await?;
    let clock = Clock::system()?;
    let found = family
        .core
        .find_things(family.space.clone(), words.to_owned(), clock.today())?;
    let path = |steps: &[lafamilia_core::PlaceStep]| {
        steps
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(" > ")
    };
    let mut lines = Vec::new();
    for p in &found.places {
        let mut steps = p.path.clone();
        steps.push(p.place.clone());
        lines.push(format!("box   {}  {}", p.place.name, path(&steps)));
    }
    for i in &found.items {
        let unit = if i.unit.is_empty() { "" } else { " " };
        lines.push(format!(
            "item  {}  {}{unit}{}  {}",
            i.name,
            i.quantity,
            i.unit,
            path(&i.path)
        ));
    }
    Ok(Out::new(
        json!({
            "places": found.places.iter().map(|p| json!({
                "id": p.place.id,
                "name": p.place.name,
                "path": p.path.iter().map(|s| &s.name).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "items": found.items.iter().map(|i| json!({
                "id": i.id,
                "name": i.name,
                "quantity": i.quantity,
                "unit": i.unit,
                "low": i.low,
                "best_before": i.best_before,
                "path": i.path.iter().map(|s| &s.name).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
        lines.join("\n"),
    ))
}

pub async fn records(ctx: &Ctx, kind: Option<&str>) -> Result<Out, Fail> {
    let family = ctx.family().await?;
    let mut shown = Vec::new();
    for record in family.core.records(family.space.clone())? {
        let fields: Value = serde_json::from_str(&record.fields_json)
            .map_err(|_| Fail::failed("a record could not be read"))?;
        if kind.is_some_and(|k| fields.get("kind").and_then(Value::as_str) != Some(k)) {
            continue;
        }
        shown.push(json!({"id": record.id, "fields": fields}));
    }
    // Raw JSON, whatever the flag: there is no other shape for it.
    let text = serde_json::to_string(&shown).map_err(|e| Fail::failed(e.to_string()))?;
    Ok(Out::new(Value::Array(shown), text))
}

// ---- watching ----

/// Every record of every space of the person, to tell what changed.
fn snapshot(core: &Core) -> Result<BTreeMap<(String, String), String>, Fail> {
    let mut all = BTreeMap::new();
    for household in core.households()? {
        for space in std::iter::once(household.shared_space).chain(household.personal_space) {
            for record in core.records(space.clone())? {
                all.insert((space.clone(), record.id), record.fields_json);
            }
        }
    }
    Ok(all)
}

type Known = BTreeMap<(String, String), String>;

/// Syncs, and says what the others did meanwhile.
async fn report(
    core: &Core,
    why: &str,
    known: &mut Known,
    always: bool,
) -> Result<Option<Out>, Fail> {
    let summary = core.sync().await?;
    let now = snapshot(core)?;
    let mut changes = Vec::new();
    for (key, fields) in &now {
        let change = match known.get(key) {
            None => "added",
            Some(before) if before != fields => "changed",
            Some(_) => continue,
        };
        changes.push((
            change,
            key.clone(),
            serde_json::from_str::<Value>(fields).ok(),
        ));
    }
    for key in known.keys().filter(|key| !now.contains_key(*key)) {
        changes.push(("removed", key.clone(), None));
    }
    *known = now;
    if !always && changes.is_empty() && summary.sent == 0 && summary.rejected == 0 {
        return Ok(None);
    }
    let mut text = format!(
        "{why}: sent {}, received {}, refused {}",
        summary.sent, summary.received, summary.rejected
    );
    let mut listed = Vec::new();
    for (change, (space, id), fields) in changes {
        let label = fields
            .as_ref()
            .and_then(|f| f.get("name").or_else(|| f.get("title")))
            .and_then(Value::as_str)
            .unwrap_or("");
        let sign = match change {
            "added" => '+',
            "removed" => '-',
            _ => '~',
        };
        text.push_str(&format!("\n{sign} {}  {label}", short(&id)));
        listed.push(json!({"change": change, "space": space, "id": id, "fields": fields}));
    }
    Ok(Some(Out::new(
        json!({
            "event": why,
            "sent": summary.sent,
            "received": summary.received,
            "rejected": summary.rejected,
            "changes": listed,
        }),
        text,
    )))
}

/// Prints what changes as it happens, until interrupted. The server's
/// stream says when to sync; where it cannot be had, this tries again
/// after a pause, which is polling.
pub async fn watch(ctx: &Ctx, print: impl Fn(&Out)) -> Result<(), Fail> {
    let (core, _) = ctx.signed_in()?;
    let client = transport::client(None).map_err(Fail::failed)?;
    let mut known = snapshot(&core)?;
    let mut pause = 2u64;
    let run = async {
        loop {
            match round(&core, &client, &mut known, &print).await {
                Ok(()) => pause = 2,
                Err(error @ Fail::SignedOut(_)) => return Err(error),
                Err(error) => {
                    eprintln!("{}", error.message());
                    pause = (pause * 2).min(30);
                }
            }
            tokio::time::sleep(Duration::from_secs(pause)).await;
        }
    };
    tokio::select! {
        result = run => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

/// One stream, from the first sync to its end.
async fn round(
    core: &Core,
    client: &reqwest::Client,
    known: &mut Known,
    print: &impl Fn(&Out),
) -> Result<(), Fail> {
    if let Some(out) = report(core, "start", known, true).await? {
        print(&out);
    }
    let request = core.live_request().await?;
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| Fail::failed("not an HTTP method"))?;
    let mut builder = client.request(method, &request.url);
    for header in &request.headers {
        builder = builder.header(&header.name, &header.value);
    }
    let mut response = builder
        .send()
        .await
        .map_err(|e| Fail::failed(format!("no stream: {}", e.without_url())))?;
    if response.status().as_u16() != 200 {
        return Err(Fail::failed(format!(
            "the stream answered {}",
            response.status().as_u16()
        )));
    }
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| Fail::failed(format!("the stream broke: {}", e.without_url())))?
    {
        buffer.extend_from_slice(&chunk);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(name) = line.trim_end().strip_prefix("event:")
                && let Some(out) = report(core, name.trim(), known, false).await?
            {
                print(&out);
            }
        }
        if buffer.len() > 64 * 1024 {
            return Err(Fail::failed("the stream sent a line that is too long"));
        }
    }
    Ok(())
}
