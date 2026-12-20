# 2. An own server with SQLite

Status: accepted

## Context

A family should be able to run this on a small machine at home, from a
container or from source, and back it up by copying a folder.

## Decision

`lafamilia-server` is one binary. It keeps everything in one data folder: an
SQLite database, later the files people attach, and its keys. There is no
other database to choose. One server can hold several households.

Schema changes are numbered migrations that are only ever added.

## Consequences

- Nothing to install beside the server and a reverse proxy for https.
- SQLite's single writer is ample for families; it would not be for a
  hosting service with thousands of them, which this is not.
