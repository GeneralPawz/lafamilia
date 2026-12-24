# 7. Phones are woken by a Server-Sent Events stream

Status: accepted

## Context

Sync is a request the phone makes: it sends what it did and reads what the
others did. Without more, a change reaches another phone when that phone next
asks, and a household that edits the shopping list together wants it within a
second while the app is open. Closed apps cannot hold a connection, and need
only a sync now and then.

The server needs a way to say "something changed, ask now". It never needs
to say what: the operations stay in `POST /v1/sync`, which already numbers,
orders and de-duplicates them.

## Decision

- `GET /v1/live` is a Server-Sent Events stream (`text/event-stream`) with a
  bearer access token. A phone listens while its app is open and answers
  every event by syncing. It is a poke, not a second way to transfer data.
- Not WebSocket. Only the server speaks, so one direction is enough. SSE is
  plain HTTP, which every reverse proxy, VPN and OkHttp passes without
  an upgrade handshake; a dropped connection is simply opened again; axum
  has it built in and no new protocol, library or framing is needed.
- Events: `hello` when the stream is open, `changed` (`{"space": "<id>"}`)
  after a sync stored a new operation in a space the listener belongs to,
  `household` (`{"household": "<id>"}`) after someone joined a household of
  the listener, `resync` when the listener fell behind and missed events. A
  client may treat everything but `hello` as "sync now". The device that
  caused an event is not sent it.
- Who hears is decided when the event is sent, from the database, so a
  member who lost access while connected hears nothing more.
- A comment every 25 seconds keeps proxies from closing a quiet stream and is
  when the server checks that the sign-in still lives. A stream ends when its
  access token expires (15 minutes at most) or its grant is revoked; the
  client connects again with a new token. A person has at most 6 streams, the
  oldest is closed for a seventh. A stopping server ends all of them.
- The answer is `Cache-Control: no-store` and `X-Accel-Buffering: no`.
- Closed apps sync from a periodic background job (every 30 minutes, which is
  also Android's smallest interval); no push service is involved, so no
  third party learns that the family exists. ADR 10 adds an optional wake-up
  for closed apps through a distributor the person chooses.

## Consequences

- The stream lives in one server process: notices are an in-memory broadcast
  channel. A second server instance on the same database would not know of
  the other's syncs. The server is one process by design (ADR 2).
- A missed event costs nothing but time: the next event, the next reconnect
  and the periodic job all sync.
