# 10. Closed apps are woken by a Web Push through the family's own distributor

Status: accepted

## Context

ADR 7 left closed apps to a periodic sync, every 30 minutes, so that no push
service learns that the family exists. A shopping list that is half an hour
behind is the one complaint left. Android has a way to wake an app that does
not go through Google: UnifiedPush. A distributor app the person installs
(ntfy, for one, which a family can run at home) holds one connection for all
apps and hands each app its messages.

## Decision

- Optional, per person and per phone, and off until the person turns it on
  ("Know at once"). It needs a distributor on the phone; without one the app
  says so and points at ntfy.
- The phone registers with its distributor, asking for an endpoint tied to
  the server's VAPID key (`GET /v1/push/key`), and gives the server what
  comes back: `PUT /v1/push` with the endpoint, the phone's P-256 key and
  its 16-byte secret. One target per sign-in, in `push_targets`, which goes
  with the sign-in. `DELETE /v1/push` forgets it. The core remembers what
  the server has, so repeating is free.
- Whenever a live notice goes out (ADR 7), each sign-in that would hear it,
  has a target and has no stream open, except the device that caused it,
  gets one message. The message is the same four bytes for every reason,
  encrypted for the phone (RFC 8291, `aes128gcm`), signed with the server's
  VAPID key (RFC 8292), with `TTL: 86400`, `Topic: sync` (waiting messages
  replace each other) and `Urgency: normal`. The phone answers it as it
  answers an event of the stream: it syncs.
- At most one message per sign-in every 10 seconds. What comes in meanwhile
  is one more message at the end, so the last change is never left waiting.
- Sending never delays or fails a request: the notices are read from the
  same broadcast channel as the streams, messages wait in a bounded queue
  and four workers send them; a full queue drops one, and the periodic sync
  is still there. A 404 or 410 removes the target; any other failure backs
  off, and the twentieth in a row removes it.
- The endpoint is an address that a member chose and the server calls, so:
  `https` only, no redirects, no proxy, and the server's own resolver
  refuses a name with any loopback, private, link-local, unique-local,
  multicast or shared (tailnet) address, and connects to an address it
  checked. A literal address is checked the same. A family's own ntfy is
  named in `push_hosts` (`LAFAMILIA_PUSH_HOSTS`), and only those names are
  exempt. The answer's body is never read.
- The VAPID key pair is made on first use and kept in the database, sealed
  with the server's key, so a backup carries both.

## Why not a hosted push service by default

Firebase or APNs would need an account with a company and an app that
carries its code. The server, the phones and the distributor are the
family's own here; the only outsider is a push service the family picks
(ntfy.sh, or its own).

## Consequences

- The push service learns that a phone of the family was woken and when,
  not why: see docs/security.md.
- The message carries nothing, so a lost or replayed one costs a sync.
- `GET /v1/push/key` is open to anybody signed in; the key is public.
- A second server process on the same database would not see the first's
  notices, as for the streams (ADR 7).
- Tested against the example of RFC 8291 and a fake push service on this
  machine; a real distributor on a phone is tried by hand.
