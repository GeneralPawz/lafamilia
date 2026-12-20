# 1. One Rust core, native apps

Status: accepted

## Context

The family uses Android phones now and iPhones later. Each platform has
things only it can do well: LiDAR room scans and HealthKit on iPhone, Health
Connect and widgets on Android. The rules of the app (what a recurring chore
means, how two edits merge, how health data is encrypted) must be the same
everywhere.

## Decision

Everything that decides lives in Rust crates. `lafamilia-core` is the client
engine; UniFFI writes its Kotlin and Swift bindings from the compiled
library. The user interface is native: Jetpack Compose on Android, SwiftUI on
iPhone.

The core is sans-IO. It builds requests and reads answers; the platform
sends them (`Transport`) and stores the few secrets (`SecureStore`).

## Consequences

- One implementation of every rule, tested on a desktop against a real
  server without a phone.
- Two user interfaces to write. That is the price for using each platform
  as it is meant to be used.
- The binding types are part of `lafamilia-core` behind its `uniffi`
  feature; `lafamilia-ffi` only packages them into one library.
- A macOS job in the CI builds the core for iPhone from the start, so it
  stays buildable while the iPhone app waits.
