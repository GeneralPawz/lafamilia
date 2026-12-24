# 8. Health records are sealed on the phone

Status: accepted

## Context

Fitness, illness and cycle records are nobody's business but the person's
and those they choose, not even the family member's who runs the server.
Yet they must sync, merge and be shared like everything else, and a lost
phone must not mean lost records. ADR 4 promised this; this record says how.
The design, with its formats and tests, is docs/health-vaults.md.

## Decision

- A person has vaults, one per area. A vault's records travel through the
  ordinary sync as opaque text. The server checks who may write and that
  what arrives looks sealed. It cannot tell which vault is which area.
- Each device writes its whole view of a record, sealed, into its own field
  of that record. Readers merge these with the usual rule. The stamps that
  decide are inside, where the server cannot change them.
- The server keeps the latest version only, so that what was corrected or
  deleted does not stay.
- Entries use XChaCha20-Poly1305 under the vault's key, are bound to vault,
  record, device and key epoch, and are padded to 1 KiB at least.
- A person has one identity, made when they first use health: an X25519 key
  to receive keys and an Ed25519 key, derived from it, to sign. Vault keys
  are wrapped to people with HPKE Base.
- Who may open a vault is written in a signed roster, one per key epoch,
  each naming the digest of the one before. A keeper of one signs the next.
  A phone takes a key only if it matches the roster, and a roster only if
  it continues what the phone remembers, it signed it itself, or somebody
  signed it who kept the person's other vaults. The server enforces the
  same chain but decides nothing the phones do not check.
- Every change of members makes a new key and one request carrying the
  roster, the box of the previous key and the grants. Un-sharing is such a
  change.
- A new phone shows a code with a one-time public key; a phone that has the
  keys scans it and sends them sealed. Or the recovery key opens a copy
  that lies sealed on the server.
- Keys of others are remembered at first sight, checked by scanning each
  other's code, and a change is shown and stops sharing. Accepting a change
  names the key that was shown.
- A child's vaults belong to the guardians who set them up or were added as
  keepers; a role change later takes nothing away and gives nothing. A teen's
  are their own. A child
  without a phone is a managed member: a household member with no sign-in.
- A partner may be given the cycle's dates and forecast only. That is a
  vault of its own, so the rest is closed to them, not just hidden.
- Reminders for medication open the vault for a moment in the background.
  Asking for a fingerprint guards the screens, not the stored key.

Whether an emergency card exists outside the vaults is still open, and
nothing here depends on it.

## Consequences

- Whoever runs the server sees who has vaults, who shares with whom, when
  something was written and roughly how much. They can delete, not read.
- A key swapped at the very first contact goes unnoticed until two people
  scan each other's codes.
- A server that shows an old state, or one invented vault of the person's,
  is noticed by a phone that remembers the newer one, and a keeper's phone
  repairs it. A phone that remembers nothing cannot tell, so after a
  recovery it asks the person to look through who may read.
- An involuntary sign-out only locks: identity, pins, sealed records and
  unsent edits stay.
- Somebody who is removed keeps what they have seen.
- Without any phone and without the recovery key the records are gone.
- One lost phone cannot be shut out by itself, since keys are per person.
- The server cannot search, remind or compute anything from these records;
  the phones do.
