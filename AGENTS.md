# Working in this repository

For people and for coding agents. `README.md` says what the parts are.

## Rules

- **Logic lives in Rust, once.** A rule, a validation, a state machine or a
  text belongs in a crate. The apps draw, handle gestures, send the core's
  requests and keep its secrets. If Kotlin starts to decide something, move
  it into `crates/core`.
- **The core opens no socket and keeps no secret itself.** It asks the
  platform through `Transport` and `SecureStore`. That is what lets the whole
  client be tested on a desktop against a real server.
- **No `unsafe`.** The workspace forbids it. The only exception is what
  UniFFI generates for the bindings.
- **Fail closed.** Plain http, an unknown client, a wrong issuer, a missing
  setting: refuse, and say why.
- **People are an issuer and a subject**, never an email address.
- **Texts come from `i18n/*.toml`**, in English and German. A missing key
  fails the build. `cargo xtask i18n` writes Android's string resources.
- **This repository is public.** Names of machines, tailnets, addresses and
  device serials go into `local.env`, which git ignores.

## Before a change lands

`make test` must pass: rustfmt, clippy with warnings as errors, all tests.
When the bindings or the app changed, also `make android android-test`.
`scripts/device-test.sh` runs the app on an emulator, touched from outside; the
`Device` workflow does it for every change and keeps the pictures and films.
Tests come with the change that needs them, in the same commit.

## Commits

Scoped Conventional Commits (`feat(server): …`, `fix(core): …`, `docs: …`),
subject in the imperative. The body says why. `main` is linear: rebase.

## Where things are

- Generated and not in git: `android/bridge/src/generated/` (Kotlin
  bindings), `android/bridge/src/main/jniLibs/` (the core for Android),
  `android/app/src/main/res/values*/strings.xml` (texts). `make android`
  writes all three.
- A change to what server and core exchange starts in `crates/api`.
- A database change is a new entry at the end of `MIGRATIONS`; existing
  entries are never edited.
- A decision that shapes the system gets a record in `docs/adr/`.
