# La Familia

A family's own place for chores, a shared calendar, lists, recipes, the home
and what is in it, and health records. You run the server yourself; the
family's data stays on it.

![Today, the agenda, the shopping list, a recipe, the floor plan, the pin board, fitness, and Today in the dark](docs/pictures/app.png)

- **Tasks**: chores that repeat and rotate, routines for mornings and
  evenings, points and pocket money, photos as proof.
- **Calendar**: shared, with reminders; links that any calendar app
  subscribes to, and calendars from outside, such as waste collection and
  school holidays, among your own events.
- **Lists**: shopping sorted by aisle, wishlists that relatives open without
  the app and reserve presents on.
- **Kitchen**: recipes (also taken over from web pages), a meal plan, a cook
  mode, and what is missing goes on the shopping list.
- **Home**: a floor plan to draw with rooms, doors, windows and furniture,
  the same plan in 3D, maintenance, meter readings, a house manual.
- **Inventory**: what lies where, best-before dates, barcodes and labels to
  scan, and the way to a thing shown in the 3D home.
- **Family**: members and roles, children without a phone, a pin board with
  photos, contacts, documents.

One search finds all of it. The home screen has widgets, and a tablet on the
wall shows the day in two columns.

Everything works without a network and syncs when the server is in reach.

**State:** early, and not released yet. The Android app and the server do
the above. Health records, sealed so that the server cannot read them, work
too, but their review is still going on
([#39](https://github.com/GeneralPawz/lafamilia/issues/39)): do not rely on
them yet when the server is restored from a backup. The iPhone app comes later, on the same core. The
[issues](https://github.com/GeneralPawz/lafamilia/issues) say what is next.

## How it is built

| Part | What it is |
| --- | --- |
| `crates/core` | The client engine in Rust. Android and iPhone both run it; they only draw, send requests and keep secrets. |
| `crates/ffi` | The core as a native library, with Kotlin and Swift bindings written by UniFFI. |
| `crates/server` | The server: one binary, one SQLite database. Signs people in with OpenID Connect (Keycloak, Authentik, Dex and the like). |
| `crates/cli` | `lafamilia`, the core on the command line: for tests, scripting and the terminal. |
| `crates/sync` | How edits from different devices become one state: clock, operations, merge. |
| `crates/plan` | A home's floor plan: the rules of its geometry, what a touch on it means, and its 3D model. |
| `crates/crypto` | The sealed formats of the health vaults: entries, grants, keys, the recovery key and the link between two phones. Pure bytes, no I/O. |
| `crates/model` | Days, recurrence and calendar files: when a repeating thing falls, what an event looks like in another time zone, and the `.ics` text. Pure, shared by core and server. |
| `crates/api` | The types that server and core exchange. |
| `crates/i18n`, `i18n/` | Every text, in English and German, from one source. |
| `android/` | The Android app (Kotlin, Jetpack Compose). |
| `deploy/` | The container image and compose files. |
| `docs/adr/` | Why it is built this way. |
| [`docs/security.md`](docs/security.md) | What it protects, and what it does not. |
| [`docs/releasing.md`](docs/releasing.md) | How a version is made. |

There are no passwords in La Familia. People sign in at an identity provider
that you choose, and are known by what that provider says about them.

## Run a server

```sh
cd deploy
LAFAMILIA_PUBLIC_URL=https://family.example.org docker compose up --detach
docker compose logs server    # shows the setup link
```

The server speaks plain http on `127.0.0.1:8787`; put a reverse proxy with
https in front of it. Open the setup link, enter your identity provider and
sign in: you are the administrator. The page then shows the code that phones
scan to connect.

No identity provider yet? [`deploy/keycloak/`](deploy/keycloak/README.md) brings up
the server together with a Keycloak that is already set up for it.

[`docs/self-hosting.md`](docs/self-hosting.md) is the whole way from an empty
machine to a signed-in phone: your provider's settings, https with Caddy,
nginx or Tailscale, the family, daily backups, a restore drill, updates and
a table of what its error messages mean.

The server binary also takes commands beside `serve`: `backup`, `restore`,
`check`, `people`, `households`, `admin`, `setup-link` and `sign-out`
(`lafamilia-server --help`). A backup holds the family's data and the
server's key; it is not encrypted, so encrypt it (age, restic) before it
leaves the machine.

Photos (of recipes, things, documents and chores done) are files in the data
folder, under `blobs/`, and count against a household's room: `blob_quota_mb`
(or `LAFAMILIA_BLOB_QUOTA_MB`), 2048 by default. Back up the whole folder,
not the database alone. See [ADR 9](docs/adr/0009-photos-as-content-addressed-files.md).

The records of one space (what the family writes into it, and what it
deletes) may add up to `space_quota_mb` (or `LAFAMILIA_SPACE_QUOTA_MB`), 256
by default. Over it the server answers `507 space_full` to a request that sets
something and still takes deletions; the app keeps the edits and says so.

Phones whose app is closed can be woken at once through a UnifiedPush
distributor such as ntfy; see
[self-hosting](docs/self-hosting.md#waking-phones-whose-app-is-closed) and
[ADR 10](docs/adr/0010-wake-closed-apps-with-unifiedpush.md).

From source: `cargo run -p lafamilia-server -- serve`, with the same
`LAFAMILIA_*` variables or a configuration file (`--config`); see
[from source](docs/self-hosting.md#from-source).

## Command line

`lafamilia` is the same core as in the apps, with a terminal in front. It
signs in through your browser, which is sent back to a port of `127.0.0.1`
(RFC 8252), and keeps its state per profile in
`$XDG_DATA_HOME/lafamilia/<profile>/`. `secrets.json` there holds the
sign-in: treat it like a password. `--json` makes every command print JSON;
exit codes are 0 done, 1 failed, 2 wrong usage or an ambiguous name, 3 not
signed in.

```sh
lafamilia login https://familie.example.org      # opens nothing; add --open
lafamilia task add "Müll jeden Dienstag um 8" && lafamilia sync
lafamilia --json event list --days 14
```

`lafamilia --help` lists the rest: `task`, `event`, `shop` (`list`, `add`,
`tick`, `done`: the shared shopping list), `recipe` (`list`, `import <url>`),
`household create`, `find`, `invite`, `join`, `records` and `watch`. Run it against a development server with
`--allow-http`.

The roles in a household and who may do what are in
[`docs/roles.md`](docs/roles.md).

## Develop

You need Rust (the version in `rust-toolchain.toml`), and for the app a JDK,
the Android SDK with its NDK, and `cargo install cargo-ndk`. Copy
`local.env.example` to `local.env` and fill in your paths.

```sh
make test          # format, lints, all Rust tests
make dev           # a server with a test identity provider, in Docker
make smoke         # sign in against it, as the app would
make android       # build the debug app
make android-test  # test the bindings on this machine's JVM
make install       # put the app on your phone
make reverse       # let the phone reach the dev server on its own loopback
```

Without Tailscale or a certificate, run the dev server over plain http on the
loopback: put `LAFAMILIA_PUBLIC_URL=http://127.0.0.1:8787`,
`DEX_ISSUER=http://127.0.0.1:5556/dex` and `LAFAMILIA_ALLOW_HTTP=true` in
`local.env` (see `local.env.example`), run `make dev`, and on a phone
`make reverse`; an emulator reaches the machine as `10.0.2.2` or, after
`make reverse`, as `127.0.0.1`. Only the debug app speaks plain http, and
only to `localhost`, `127.0.0.1`, `[::1]` and `10.0.2.2`: the core
(`PlainHttp::Loopback`) and the debug network security config both enforce
it. The release app refuses plain http.

The debug app is called "La Familia dev" and has its own id, so it lives
beside a real install without touching it.

## Licence

AGPL-3.0-only. See `LICENSE`.
