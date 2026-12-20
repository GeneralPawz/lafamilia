# 4. Offline-first sync and end-to-end encrypted health data

Status: accepted; built in later milestones

## Decision

- Each phone holds a full copy of what its person may read and works
  without the server. Edits are stamped with a hybrid logical clock and
  merged per field, the later stamp winning. What must never be lost
  (a chore done, stock taken) is an appended record, not an overwritten
  field.
- Every record lives in one space (household, group, personal, vault), and
  membership of the space decides who receives it.
- Health records live in vaults that are encrypted on the phone. The server
  and its administrator see ciphertext. A lost recovery key with no
  remaining device means the data is gone; the app says so before anyone
  relies on it.

## Consequences

The sync protocol carries opaque vault payloads from its first version, so
adding health later changes no protocol.
