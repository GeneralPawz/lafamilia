# Health, end-to-end encrypted: the design

The design that the health module (#7) is built from; docs/adr/0008 will
give the decisions and their reasons in short. The test vectors come from an
independent Python implementation, which also reproduces RFC 9180 A.2.1 and
A.2.3.

The emergency card (section 6) is open: it is the one thing the design leaves
unencrypted, and it is not built until that is decided.

## 0. Decisions in brief

| Topic | Decision |
| --- | --- |
| Carrier | Existing `Op`/`Record` and `POST /v1/sync`. Vaults get their own server tables, not rows in `spaces`/`changes`. |
| Record shape | One ciphertext per record **and device** ("slot"). Inside is a whole `lafamilia_sync::Record`. Readers merge all slots. |
| History | The server keeps only the current slot of each device plus deletions, not every old version. |
| Keys | One identity per person: X25519 to receive keys, and an Ed25519 key derived from it to sign. One random key per vault and epoch, wrapped with HPKE Base. |
| Who may open and who may write | A **roster**, signed by a keeper of the vault, one per epoch, each naming the hash of the one before. Not the server, not the role. |
| What the server learns | Who has vaults, how many, who may open which, times, coarse sizes. **Not** which vault is cycle, illness or fitness. |
| New phone | The **new** phone shows a QR with an ephemeral public key. The old phone scans it and relays the sealed identity through the server. No code comparison needed. |
| Partner's reduced view | A separate small vault, "cycle forecast", with its own key. The partner cannot decrypt the rest. |
| Emergency card | **Not** encrypted. An ordinary household record, opt-in, with a plain warning (section 6). Needs the owner's nod. |

### Points to confirm
1. **Emergency card in the clear.** It is the one exception to "the admin sees only ciphertext". It is built last and stands alone, so it can be dropped or changed cheaply.
2. **QR direction.** The plan can be read as "the old phone shows the code". I reversed it, because then a photographed QR is worthless.
3. **Children without a phone** become managed members. The plan names them, but they do not exist yet, and without them a toddler cannot have an illness diary. Task 2 adds them.
4. The plan demands an **independent crypto review** before M6 ships. It has been done five times; the findings are fixed as described below. A look at `Session::load`, `take_listing` and `restore_one` is still wanted after the fifth review's changes, and one case is left to the person (see "Left out of version 1": two adults who set a child up anew after a total loss).

## 1. How vault data travels

| Option | Leaks | Merge | Verdict |
| --- | --- | --- | --- |
| One ciphertext field per record | Little | Whole record, last writer wins. Two parents editing one medication plan offline silently lose a dose change. | Rejected |
| One ciphertext per field | Number of fields, which field changes when, size of each. Encrypted names still show patterns. | Good | Rejected |
| **One ciphertext per device slot** | The device id, which the stamp already shows | Lossless per field, using stamps the server cannot alter | **Chosen** |

Vaults do not become a `SpaceKind`:
- An old app fails to parse a whole `Households` answer that contains an unknown enum value.
- Feeds and wishes look only in `spaces`, so they can never reach a vault.
- Vaults need other rules for history, quota and permission.

This changes ADR 4's wording, not its intent.

### Outer record (all the server sees)
- `record`: 32 lowercase hex, random (`new_record_id`).
- `field`: the writing device as 16 lowercase hex, equal to `stamp.device`.
- `value`: base64url without padding of an *entry envelope*.
- Deletion is the ordinary `Change::Delete`. An edit made after a deletion brings the whole record back.

### Byte formats, version 1
`ctx(a, b, …)` is, for each part, a u16 big-endian length followed by the bytes. Ids are UTF-8, `be32` is u32 big-endian. Every envelope starts with version byte `01`; any other value is refused.

| Envelope | Layout | Key | AAD or info |
| --- | --- | --- | --- |
| Entry | `01 ‖ epoch be32 ‖ nonce[24] ‖ ct` | vault key of that epoch | `ctx("lafamilia/entry/1", vault, record, slot, epoch)` |
| Previous key | `01 ‖ nonce[24] ‖ ct[48]` | new vault key; plaintext is the old key | `ctx("lafamilia/previous/1", vault, new_epoch)` |
| Grant | `01 ‖ enc[32] ‖ ct[49]` (82 bytes) | HPKE Base to the recipient; plaintext `area u8 ‖ vault key[32]` | info `ctx("lafamilia/grant/1", vault, epoch, recipient)`, empty aad |
| Roster | JSON text, at most 16 KiB, passed on as signed | Ed25519 key of a keeper | signs `ctx("lafamilia/roster/1", text)`; digest = SHA-256(`ctx("lafamilia/roster-digest/1", text)`) |
| Key check | hex SHA-256 | – | `ctx("lafamilia/key-check/1", vault, epoch, area, vault key)`, inside the roster |
| Identity box | `01 ‖ nonce[24] ‖ ct[48]` (73 bytes) | recovery wrap key | `ctx("lafamilia/identity/1", person, public_key[32])` |
| Link | `01 ‖ enc[32] ‖ ct` | HPKE Base to the ephemeral key | info `ctx("lafamilia/link/1", person, ephemeral_pk[32])`, empty aad |

- AEAD for entry, previous key and identity box: XChaCha20-Poly1305 with a random nonce.
- HPKE suite: X25519-HKDF-SHA256, HKDF-SHA256, ChaCha20-Poly1305.
- **Padding** (entries and link payloads): plaintext, `80`, then zeros up to 1024, 2048, 4096, 8192, 16384 or 32768 bytes. Longer input is `TooLarge`. 1024 is the floor so that an intake, a weight and a symptom look alike. The largest entry is about 43.8 KB as text, below `MAX_OP_BYTES`.
- **Entry plaintext**: `serde_json` of the inner `Record`, holding ordinary fields such as `kind` and `at` with their own stamps.

### Reading and writing
- **Read:** open every live slot and merge. A slot counts only if the latest stamp inside it is the stamp outside: the server cannot pass old content off as new. Skip and count the others.
- A deletion is not sealed. The server can delete, but it cannot bring back what was deleted by giving it a new stamp.
- **Write:** open and merge all slots, apply every changed field with the *one* new stamp, seal into this device's own slot. One save is one operation.
- If this device's own slot does not open, refuse the write. Never overwrite what cannot be read.

### What still leaks
Time of each edit, device, author, number of records, deletions, coarse size, who holds grants and who looks after whose vault. Someone patient could guess which vault is the cycle vault from its rhythm.

The migraine vault of somebody who used health before that area existed is made alone, at the next unlocked refresh, so the server can tell which vault it is and roughly when attacks are written, never what. This is accepted: the only way round it is to give up a vault of its own, and a spare that is never written to gives itself away.

For a child who was set up before the area existed it is the same, and later still: the vault is made only when a guardian presses "turn on", so the server can tell that a migraine diary was started for this child, and when. People set up earlier thus have a vault whose existence says something; only those set up from now on have all five from the first day.

## 2. Keys and flows

```text
recovery key (128 bit, on paper) --HKDF--> wrap key --> identity box (server)
identity: X25519, one per person, in SecureStore on each of their phones
 └─ HPKE Base --> vault key, epoch N (grant, server)
                      (a signed roster per epoch says who may hold it)
                      ├─ entries of epoch N
                      └─ previous box --> key N-1 --> … --> key 1
```

### Rosters
A vault has a chain of rosters, one per key epoch. A roster lists the members with their public keys, whether each looks after the vault (a keeper) or only reads, and whether they were given this epoch's key. It holds the key's hash, the digest of the roster before, and a keeper's signature. A keeper of roster N signs roster N + 1. Every change of members makes a new key, so the holders of key N are exactly those roster N says were given it.

A phone takes a key only if it matches the roster, whoever sealed it. It accepts a chain that continues what it remembers, one it has itself signed, or, for a person whose vaults it knows, one signed by somebody who kept those. Only the first vault of a person is taken on first sight. About oneself, a phone writes only into a vault whose chain it has signed. Roles and member lists of the server decide nothing here.

Judged in this order: the chain verifies and is for this vault and subject (else `Untrusted`); it does not fall behind what the phone remembers, by epoch and digest (else `WentBack`); a roster signed by the phone's own key is accepted; a known signer must be the pinned key (else `KeyChanged`); otherwise first contact pins the signer, but only somebody the household lists (else `Untrusted`), and not somebody whose id or name is a changed key or a newcomer (`KeyChanged`): the same refusal as for sharing with them, so that a vault cannot put a person on the phone that the screen would have shown as `Changed`. A pin always has the name the household gives. A listing that is refused never replaces an entry that was trusted; the entry is kept and flagged. A vault this person keeps that is missing from the listing is kept and flagged `Missing`, and what waits for it stays. Writing goes on under the newest key it knows, and waits in the outbox until the server shows an honest state. A vault whose chain this phone cannot see, but which it was told of when it was linked to another phone and keeps by that memory, is shown as `Missing` (see "Which vault is written to").

Rule 6 (the signers) starts after the last roster that was signed with a key pinned now: that roster's signer vouches for what came before, so a guardian who started over on a new phone, and anybody who has her new key pinned, accept a chain whose first roster carries her old key. Only somebody the phone remembers as a keeper of this vault vouches, with the key it remembers, or, for a vault that is new to the phone, a known keeper of that person's other vaults; a key that was pinned some other way, or for another vault, lends nothing. If the phone knows nobody, it is a first contact, as above. A known keeper of a child's vaults is also somebody whom the person took for one on their own command (`health_accept_keeper`, see "Losing everything"): they are kept in `health_pins` (`accepted`) with their key until `health_forget_person`, or until every keeper has another key believed, and count like the keepers a vault's roster named. Nothing is taken from them by itself.

**What the phone holds of a vault** (`Kept`): the last state that really opened here (chain, grant, boxes) with its area, and, beside it, the newest accepted listing if that has not opened. A listing replaces the state held only when it opens in an unlocked session and gives every key that is held, and the keys that opened before stay. A listing that gives fewer, because a box of the previous key is wrong, is treated like one that does not open: it waits beside the state held, the vault shows `Unreadable`, and nothing is lost when the phone is locked. The listing that waits is kept when the server later loses the vault or falls back, and what the server shows then is compared with it, whether it has opened or not; a roster is never signed, and nothing is sent, while it waits (the vault only receives, locked or unlocked), or while the phone remembers a newer epoch than the one that opened. The problem stays on the vault at every listing until it opens. While the phone is locked, or if the listing does not open (a grant that is garbled or withheld, a box that is wrong), both are kept: the state that opened is used and shown with the problem (`Unreadable`, `NotAllowed`), and the listing is tried again when it changes. A vault that does not open now still holds its area, which the phone's own store keeps: it is not secret from somebody who has the phone's database, and the server never learns it.

**Which vault is written to.** Of the vaults of one person and area the first is the vault, and a second one is not trusted (`Untrusted`). First comes one that this person signed themself, then the order the vaults were accepted in. Of those the phone signed itself, one that the server still lists comes before one it lost (`Missing`), unless what is lost could not be copied into it: then the lost one stays the vault, what is written waits in it, and the listed one is shown as `MoreReaders` (see `health_restore_vaults`; taking the readers out of it with `health_unshare` works on it, after which the lost one is brought back). The area comes from the grant, or from what the phone kept when the vault did not open, and from the memory of a vault, which keeps it once it has opened. A vault that this person keeps by that memory and that is neither listed nor held (the phone was linked to another one that knew it) is kept as a vault that is only remembered: shown as `Missing`, without a copy, and holding its area, so that a vault somebody else signed is shown as a second vault of that area and not used. A memory from before the area was kept has none, and holds nothing.

### Areas
`1` fitness, `2` illness, `3` cycle, `4` cycle forecast, `5` migraine. The area is inside the grant's plaintext, so the server never sees it. All five vaults are made together at set-up, in random order, so their existence says nothing.

### Who may write
- The keepers named in the newest roster: normally the person alone; for a child, the guardians who set the vaults up or were added.
- A role counts when the first vaults of a person are made and when a keeper is added. A later change of role takes nothing away and gives nothing.
- Everyone else in the roster reads.

### SecureStore and local storage
- SecureStore, one entry: `health_identity` = `{"v":1,"person":"…","secret":"<b64url 32 bytes>"}`. Vault keys are never stored unwrapped; they are opened from grants at unlock.
- `kv` (nothing secret):
- `health_keys`: last server answer
- `health_vaults`: the last listing this phone accepted, vault by vault, and what is wrong with the server's present one
- `health_pins`: own public key, keys of others, per vault the highest epoch, its roster digest and keepers, vaults that were erased, and the keepers of a child whom the person accepted or declined
- `health_prefs`
- `health_recovery_confirmed`

**Sign-out rules**
- An involuntary end, or another address, only locks. Identity, pins, sealed records and unsent edits stay. Otherwise an expired session could lose the only key, or a hostile server could force a fresh first-trust by answering 401.
- `sign_out` and `forget_server` remove everything of health. Both fail with `HealthOfOther { name }` while a health identity is on the phone (one that cannot be read counts as there), whatever `health_state()` says: after a restore from before the set-up it says `NotSetUp` and the key is still here. The app asks, calls `allow_health_wipe()` and tries again; the CLI asks for `logout --delete-health-key`. Another person signing in does so likewise: `finish_sign_in` failed with `HealthOfOther { name }`, the app asked, and `allow_health_wipe()` was called. The consent is kept in memory only and ends with the next sign-in, sign-out or forgetting of the server, whatever comes of it. The failed sign-in has dropped its tokens and spent its one-time code, so the app starts the sign-in again after the person agreed; nothing was changed before that.
- A vault this person keeps that is missing from the listing stays on the phone until they say it may go (`health_forget_vaults`). One they only read is removed. Every id let go of goes into `gone` and is never taken again, so a vault that is refused (`Untrusted`) is not forgotten before `health_forget_person`. The ids this phone erased on the server on purpose (`health_delete_vault`, `health_erase_stranded`) are in `erased` too, a subset of `gone`: an older memory has none, and a phone that is linked is told of them. The exception to "never taken again" is a child's vault that this phone refuses while the roster lists this person as a keeper (see `HealthVault.erasable` below, and `signer`): it is not let go of by `health_forget_vaults`, since the server lists and counts it still; it stays shown. The phone also remembers, for each person, who kept their vaults last and with which keys (`keepers_of`), so that letting go of vaults never leads back to a first contact. Only `health_forget_person(person)` lets go of that, on purpose: it forgets the memory of the person's vaults that this person does not keep or that are lost (the copy of a lost vault stays on the phone), lets go of the vaults of the person that others kept and this phone only reads when something of theirs is refused (they are what the new ones replace), and judges again what was refused, which is then taken as at a first contact. It also lets go of whom the person took for a keeper of the child's vaults (`health_accept_keeper`) and of the "no". The app calls it before `health_forget_vaults`.
- `health_restore_vaults(person)`, on the person's command only, brings back vaults that a server lost (a backup from before), each area by itself:
  - for an area of which the phone holds another vault of the person, nothing is made: two vaults of one area split the people who use them for good. What the lost vault holds is copied into that one, through the ordinary merge of records, with the stamps inside and out kept where the slot allows it (a record the listed vault has read already adds nothing, so repeating changes nothing), and the lost one is let go of (`gone`). The other vault must be the vault of its area (never one shown as a second one, `Untrusted`), listed without a problem, opened here and kept by this phone, and its newest roster must be signed by somebody who keeps the lost vault in its last roster, with that key; for one's own vaults, by oneself. Otherwise `Untrusted` is returned, nothing is made and nothing is let go of. Everybody who is given the key in the other vault must have been given it, with the same key, in the lost one: what was written since the vault was lost must not reach somebody who could not read it then. If somebody was not, `MoreReaders` is returned, and the person takes them out of the other vault (`health_unshare`) first. If entries of the lost vault do not open, `Unreadable` is returned and the lost vault stays.
  - otherwise the vault is made again under the same id with the whole stored chain and grants for the last roster. What the phone holds of it is queued first, in the same step that starts its reading again, and then the request is sent: the slots and deletions of every device, not only its own, since a phone that took over the person's keys holds what the replaced ones wrote, and a lost answer leaves them waiting. A reader of the last roster who has left the household or has a new key does not stop it: the area first gets one more roster, signed by this person, in which that reader is listed without the key (`given: false`, not a keeper). The same step takes a reader out of a vault that is `Missing`; it is kept on the phone and goes with the chain.
  - if another person's vault holds the id (409 `vault_id_taken`), a new vault of the area is made, with the keepers who were given the key and are believed, and the entries are copied into it through the same code as above (they are sealed under their vault's id and cannot move); the lost one is then let go of. Readers are not carried over: the person shares with them again.
  - if the entries are copied into a vault made for it (the id was taken), only into the vault that was just made: what the server lists in its place is not looked at.
  - if the server answers 409 `erased`, a keeper erased the vault on purpose, or somebody says so: the error is returned, the copy stays, and the vault stays `Missing`. The person lets go of it with `health_forget_vaults`. The other areas are done first, and the first error is returned at the end.
  - before anything is made, the vaults of the person that this phone erased on purpose (its `erased`) and that the server lists again (it was restored from before the erase) are deleted on the server once more: the server counts them, so the new vault of their area could not be made beside them (`vaults_exist`), and the phone had let go of their ids for good. Only ids this phone itself erased, never what another keeper erased and never what the phone only let go of, and only on this command, never in a sync. The server decides whether this person may still erase them; if it refuses, its answer is returned and nothing else is done. The rule about more readers and the rest of bringing back stay as they are. Another phone of the person shows the erased vault as listed and the newer one as `Missing` until the phone that erased has done this; it then brings the newer one back into the listed one as above, or finds the listed one gone (`Missing`) and the newer one listed.
  - if the server answers 409 `vaults_exist` and it is the person's own vault, the vaults of the person that the server lists, that this phone let go of without erasing them (not in `erased`) and that were signed with the phone's key are taken back first, and the vault is brought back once more. This is the case of a second phone of the person: it had copied the newer vault into the restored one and let its id go, and the phone that erased deleted the restored one and made the newer one anew under its old id. Never for a child's vaults, never for what this phone erased, and only after the server refused.
  - if the server answers 409 `vaults_exist`, somebody else set the person up anew without them (a total loss, and another adult set a child up with other guardians): the error is returned, as it is, and the copy stays. The app tells the person that the other adult erases theirs or adds them, or that they let go of the copy.
  - for a vault that the server shows as a fork of what the phone holds (it went back, and is no prefix of it: two phones of the person repaired from different states), whose newest listed roster this person signed: what the phone holds is sealed anew with the keys of the listed chain, with its stamps kept, and queued; then the listed chain is taken over, under the same id. The same rule about readers applies (`MoreReaders`).
  - while a vault of the area is `Missing` beside another, taking somebody out (`health_unshare`) applies to every vault of that person and area that this phone keeps, or is refused with `Missing` if one cannot be changed.

  After a restore from before the set-up, `health_set_up` with the identity still on the phone leads to these missing vaults, not to a second set.

### Set-up (first use only)
1. Reuse the identity in SecureStore if it belongs to this person, else generate one and store it **first**.
2. Generate a recovery key, seal the identity box, `POST /v1/keys`. On 409 `keys_exist`, remove an identity made in step 1 and return `AlreadySetUp`.
3. Make the five vaults at epoch 1, each with a roster naming oneself as keeper (skipped if own role is `child`).
4. Return the recovery text. Once the keys are on the server, a later failure does not hide the text: it is returned, and the next refresh makes any vault still missing. If the app dies here nothing is lost: `health_new_recovery_key` makes a new one from any unlocked phone and replaces the box.

Set-up, refresh, unlock and sync run one after the other where they touch the same state: the screen asking `health_state()` never disturbs a step in progress, and a listing fetched before a change is not stored after it.

### Recovery key
- 16 random bytes ‖ first 4 bytes of `SHA-256(ctx("lafamilia/recovery-check/1", secret))`, as Crockford base32: 32 characters in 8 groups of 4.
- Input ignores case, spaces and hyphens, and reads `I`,`L` as `1` and `O` as `0`.
- Wrap key = HKDF-SHA256(no salt, ikm = secret, info = `ctx("lafamilia/recovery/1", person)`). No slow hash is needed at 128 random bits.
- Base32 rather than words: shorter, no word list, same in German and English.
- After opening, the public key derived from the secret must equal the server's, else `KeyMismatch`.
- Every path that replaces the recovery box clears the confirmed flag first and returns the new key whenever the server may have taken it. If the answer was lost, the phone asks the server which box it has.
- A recovered phone checks its own vaults by its own signatures. It cannot know whether the server shows the newest state, so it asks the person to look through who may read. The roster names exactly those who hold the key in use. Keys of people it shared with are remembered again, unchecked.

### New phone by QR
1. New phone (signed in as the same person) makes an ephemeral key in memory and shows `lafamilia-link:1:<b64url pk>`.
2. Old phone, unlocked, scans it, shows "Only continue if this code is on **your own** new phone", then seals `{"v":1,"secret","pins","vaults","gone","keepers_of"}` to that key. A vault's memory in `vaults` has its subject, epoch, digest, keepers and, once it opened, its area; a payload without the area is read as before.
3. It posts `{id, sealed}` to `/v1/keys/links`, where `id` = hex of `SHA-256(ctx("lafamilia/link-id/1", pk))`.
4. New phone polls `GET /v1/keys/links/{id}` every 2 seconds for at most 10 minutes, opens it, checks the public key against a fresh `GET /v1/keys`, stores the identity, deletes the link, unlocks.

| Threat | Outcome |
| --- | --- |
| QR photographed | Harmless alone: it holds only a public key |
| Server reads the relay | Ciphertext |
| Server injects its own identity | It never sees the ephemeral key, only a hash. It would also need a photo of the QR. Accepted. |
| Someone tricks you into scanning their QR | They must also be signed in as you, or control the server. The confirmation text is the defence. |

A comparison code would add only the "photo plus hostile server" case, so it is left out.

### Trust in other people's keys
- A key is `New` until it is first used, by sharing with the person or by a vault they signed; that pins it (`Unverified`), with the name the server gave. A pinned person is always shown under the pinned name. If the person is gone from the household, the server renamed them, or a new id carries a pinned name (trimmed, case-insensitive), trust is `Changed` and sharing refuses until `health_accept_key` (which stores the new name) or a scan of their code. A real rename is confirmed the same way.
- Names are compared without control, format and variation characters and combining marks, with spaces of any kind made one, full-width forms as plain ones, accented Latin-1 letters as plain ones, and the case folded (ß as `ss`). A full NFKC would need a Unicode table, and no crate in the lockfile has one; the fold covers what a look-alike name needs and no more. While somebody pinned is gone from the household, every new id is a `Newcomer`, whatever its name: sharing refuses as for `Changed` until the person says that they know them, and the screen asks just that.
- Verification QR: `lafamilia-verify:1:<person_id>:<b64url pk>`. Scanning compares with the server's key. Equal gives `Verified`, unequal gives `KeyMismatch` and changes nothing. Each side scans the other once.
- If the server later shows another key, trust is `Changed`. Sharing refuses until the person accepts or verifies the new key.
- A key swapped at **first** contact is found only by the QR check. The UI says "not checked yet".

### Changing who may open a vault
Sharing, un-sharing and adding a guardian are one kind of step.
1. Take the members of the newest roster and add or remove. Adding needs trust other than `Changed`.
2. New random key, epoch + 1, the box of the previous key, a signed roster, and a grant for each member whose key is the one in the roster, the one remembered and the one the server shows. Others stay listed and get no key.
3. `POST …/epochs` carries all of it in one request. 409 `epoch` means somebody else changed it: refresh and let the person retry. If the answer was lost, the next listing shows whether the server took it.
4. Use the new key at once for new entries; they wait in the outbox until the server shows the new epoch.

A new reader sees the whole vault, past included; the UI says so. The removed person keeps what they already read and the old keys. New entries are closed to them. Old entries are not re-encrypted.

**Who is a reader.** `HealthVault.readers` lists every member of the roster the phone accepted, also those the server does not list in the household (`known: false`, shown under the pinned name or a short id). Each can be taken out. When a person given a key no longer shares a household, a refresh on an unlocked keeper makes one epoch without them, once per roster, and a vault is repaired at most three times a day.

**A server that was restored** gets a new random `generation` (in `meta`, renewed by `restore`), sent with every sync answer. A phone that sees it change forgets its cursors and queues the operations of its records again, so what the old backup lacks is sent anew: in a household's space those stamped by this device, in a vault those of every device, deletions included. Connecting to another address does not forget the generation, so a server restored at a new address is noticed too. The first generation a phone sees changes nothing, and a second change in one sync ends the sync with an error (502 `generation`) instead of keeping it busy for ever.

**Epochs never go back:** a listing below the highest seen (`WentBack`) is refused and the phone keeps its entry. If the listed chain is a true prefix of what the phone holds and it keeps the vault, it sends the missing epochs again, so a server restored from a backup is repaired. A request that does not get through (offline, signed out, a 5xx answer) is no try: the next listing makes it again, also after the app was started anew. The server judges only the newest roster that arrives for keepers the roles allow, against the newest one it has stored: a guardian who joined after the backup and is in a roster in the middle does not block the repair.

### Losing everything
`health_start_over` makes a new identity. In one transaction the server replaces the key, deletes the person's holder rows, their own vaults, and any child vault left without a keeper who holds the key. A child's vault survives if another guardian holds it. A vault that no keeper reaches any more (`STRANDED`) counts for nothing on the server, and on the phone not for `AlreadySetUp` or for the count it sends; an admin of a household of the child erases it with `health_erase_stranded(person)`. A guardian whose phone refuses all of a child's vaults (everybody who signed them has a new key, so none of them can be trusted, and `health_forget_person` does not change that) is still a keeper by the server's list, and the server counts those vaults, so the child could not be set up anew (409 `vaults_exist`, `AlreadySetUp`). Such rows stay shown with `erasable`, also after "delete from this phone", and `health_erase_stranded(person)` erases them for everybody on that guardian's command; the server decides as for every erase. It is offered only for a child's vaults, to somebody who looks after the child by the household and is a keeper in the vault's roster with a grant, and never by itself; what the phone refuses of an adult's vaults is never offered for erasing.

**Which way a refused row shows.** The harmless question comes first. A row that the phone refuses (`Untrusted`) and that somebody signed whom the phone could take for a keeper (`HealthVault.signer`: their key is pinned here, the server shows it still, they are no `Changed` or `Newcomer`, they look after the child by the household, and the vaults of theirs that the phone refuses are for areas of their own: no two claim one, and the phone holds no vault of the child, not even a lost one, in any of them; the grant says, and the phone reads it without believing the vault) is not `erasable`: the screen asks "did *Rosa* set these up?", with the pinned name. Yes is `health_accept_keeper(child, keeper)`; no is `health_decline_keeper(child, keeper)`, and only then the rows of that signer are `erasable`. A row without `signer`, because a yes would only make second vaults of areas the phone has (the two sets of a child set up anew after a total loss; the erasing, or `health_forget_person` first, is the way there), or two refused vaults claim one area, or the signer's key is new to the phone (`New`: `health_accept_key` first, the members screen shows them), changed, or gone, or the chain does not verify, is `erasable` at once. The case behind it: a guardian takes one area out from a second guardian (so signs its next roster) and a phone of the first, which sees the child's vaults only now, believes that area, takes the child's keepers to be the first guardian alone, and refuses the four others, which the second signed. Nobody is hostile there. Which of the vaults the phone takes in first does not matter: those the person signed come first, whatever the server's order. The vaults did not open on this phone, but another keeper's phone may read them, and for that phone the entries are gone: the screen says so first. Readers of others' vaults must be re-shared, and everyone else sees `Changed` until they accept the new key. After a loss on the server, `health_restore_vaults(person)` makes the vaults again from the phone's chain, or `health_forget_vaults(person)` lets a phone give up the copies it kept. A guardian who started over is listed without the right to keep until they are added again, and the key they had signs nothing more on a phone that has checked or accepted her new key; on one that has not, it still does until that phone has made a new key without her. What a phone remembers of a person's vaults is forgotten once every keeper in it has another key believed, after every key that is accepted or checked, so that two guardians who both started over do not leave a reader with a memory that refuses their new vaults. Whoever is not given a new key keeps nothing in the roster, so a person who left the household cannot sign the next roster. A signer whose key this phone has never used (`New`) is named too, but with `compare_first`: the server's word is all there is for that key, so the two compare codes, and only then the question is asked; a yes before that is refused.

**Two versions of one vault.** After a loss two keepers may each make a vault anew, and the server lists one of them: a fork (`WentBack`, and no prefix of what the phone holds). Bringing back copies this phone's entries into the listed version if this person signed that one. If another keeper of the held version signed it, "delete from this phone" lets go of the own version only, and the listed one is taken. If somebody signed it who is no keeper in the held version, they were taken out of it: it is never taken, and for a child the row is `erasable`, so that the area can be made anew.

**A vault one only reads, whose signer has gone** (`KeyChanged`, with nobody left to compare codes with) can be deleted from the phone.

A new recovery key replaces the box on the server. The old sheet still opens an older box that somebody kept (a backup of the server), and with it the identity and everything written since, because the identity itself does not change. Only `health_start_over` closes that.

## 3. Crates

Workspace changes:
```toml
lafamilia-crypto = { path = "crates/crypto" }
chacha20poly1305 = { version = "0.11", default-features = false, features = ["alloc", "zeroize"] }  # was 0.10
hpke = { version = "0.15.3", default-features = false, features = ["alloc", "getrandom", "x25519", "chacha"] }
hkdf = "0.13"
zeroize = "1.9"
```
Already present and compatible: `sha2` 0.11, `getrandom` 0.4, `base64` 0.23, `subtle` 2.6.

- `hpke` 0.15.3 (MIT/Apache) needs exactly chacha20poly1305 0.11, hkdf 0.13, sha2 0.11, x25519-dalek 3.0, curve25519-dalek 5. The lockfile's curve25519-dalek 5.1.0 already has the fix for RUSTSEC-2026-0620. Do not name x25519-dalek ourselves.
- I found no advisory for `hpke` itself. It has had no paid audit; Cloudflare reviewed 0.8. Rejected: `hpke-rs`, which has several 2026 advisories.
- **Server follow-up in `crates/server/src/secrets.rs`:** `XNonce::from_slice` is deprecated and fails clippy. Use `XNonce::from(nonce)` when sealing and `XNonce::try_from(slice)` when opening. The sealed format is unchanged.

### `lafamilia-crypto` API
`#![forbid(unsafe_code)]`. No JSON, clock or network. Secret types have no `Debug` that prints them, and zeroize on drop.

```rust
pub struct PublicKey([u8; 64]);                       // X25519 ‖ Ed25519; Copy, Eq; to_text / from_text (b64url)
pub struct Identity;                                  // generate() / from_secret([u8;32]) / secret() / public()
pub struct VaultKey;                                  // Clone; generate()
pub struct RecoveryKey;                               // generate() / parse(&str) / to_text() -> Zeroizing<String>
pub struct EntryPlace<'a> { pub vault: &'a str, pub record: &'a str, pub slot: &'a str, pub epoch: u32 }
pub struct GrantPlace<'a> { pub vault: &'a str, pub epoch: u32, pub recipient: &'a str }
pub struct Roster { pub v: u32, pub vault: String, pub subject: String, pub epoch: u32, pub previous: String,
                    pub key_check: String, pub signer: String, pub members: Vec<RosterMember> }
pub struct RosterMember { pub person: String, pub key: String, pub manages: bool, pub given: bool }

pub fn seal_entry(key: &VaultKey, at: &EntryPlace, plain: &[u8]) -> Result<Vec<u8>, CryptoError>;
pub fn entry_epoch(sealed: &[u8]) -> Result<u32, CryptoError>;
pub fn open_entry(key: &VaultKey, at: &EntryPlace, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError>;
pub fn looks_like_entry(sealed: &[u8]) -> Option<u32>;   // server: version and length class; returns the epoch
pub fn seal_grant(key: &VaultKey, area: u8, at: &GrantPlace, to: &PublicKey) -> Result<Vec<u8>, CryptoError>;
pub fn open_grant(sealed: &[u8], at: &GrantPlace, me: &Identity) -> Result<(u8, VaultKey), CryptoError>;
pub fn key_check(key: &VaultKey, area: u8, vault: &str, epoch: u32) -> Result<String, CryptoError>;
pub fn roster_digest(text: &str) -> Result<String, CryptoError>;
pub fn read_chain<'a>(links: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Chain, CryptoError>;   // (roster text, signature) per epoch; verifies every link
impl Roster { pub fn sign(&self, by: &Identity) -> Result<(String, String), CryptoError>; pub fn parse(text: &str) -> Result<Roster, CryptoError>; }
pub fn seal_previous(new: &VaultKey, old: &VaultKey, vault: &str, new_epoch: u32) -> Result<Vec<u8>, CryptoError>;
pub fn open_previous(new: &VaultKey, vault: &str, new_epoch: u32, sealed: &[u8]) -> Result<VaultKey, CryptoError>;
pub fn seal_identity(r: &RecoveryKey, person: &str, id: &Identity) -> Result<Vec<u8>, CryptoError>;
pub fn open_identity(r: &RecoveryKey, person: &str, public: &PublicKey, sealed: &[u8]) -> Result<Identity, CryptoError>;
pub struct LinkOffer;                                 // new() / text() / id() / open(person, sealed)
pub struct LinkTarget;                                // parse(text) / id() / seal(person, payload)
pub fn verify_text(person: &str, key: &PublicKey) -> String;
pub fn read_verify_text(text: &str) -> Result<(String, PublicKey), CryptoError>;

pub enum CryptoError { Random, Format, Version, TooLarge, Open, RecoveryKey }
```
- `Open` covers every authentication failure and says nothing more.
- Call `getrandom::fill` and map its failure to `Random` before any `hpke` call; `hpke` panics if randomness fails.
- HPKE calls: `hpke::setup_sender::<ChaCha20Poly1305, HkdfSha256, X25519HkdfSha256>(&OpModeS::Base, …)` and `setup_receiver` with `OpModeR::Base`. Authenticity comes from the signed roster, not from the grant.

## 4. Server

### Migration (one new entry at the end of `MIGRATIONS`)
```sql
CREATE TABLE identity_keys (
  person_id TEXT PRIMARY KEY REFERENCES people(id) ON DELETE CASCADE,
  public_key TEXT NOT NULL, recovery_box TEXT NOT NULL, created_at INTEGER NOT NULL) STRICT;
CREATE TABLE key_links (
  id TEXT PRIMARY KEY, person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
  sealed TEXT NOT NULL, expires_at INTEGER NOT NULL) STRICT;
CREATE TABLE vaults (
  id TEXT PRIMARY KEY, person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL, next_seq INTEGER NOT NULL DEFAULT 1,
  bytes INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL) STRICT;
CREATE INDEX vaults_by_person ON vaults(person_id);
-- one signed roster per epoch, kept as the keeper signed it
CREATE TABLE vault_epochs (
  vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL, roster TEXT NOT NULL, signature TEXT NOT NULL, previous TEXT,
  PRIMARY KEY (vault_id, epoch)) STRICT;
-- who holds the newest key, with their sealed grant
CREATE TABLE vault_holders (
  vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
  manages INTEGER NOT NULL, sealed TEXT NOT NULL, PRIMARY KEY (vault_id, person_id)) STRICT;
-- field is '' for a deletion
CREATE TABLE vault_ops (
  vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, record TEXT NOT NULL, field TEXT NOT NULL, stamp TEXT NOT NULL,
  body TEXT NOT NULL, PRIMARY KEY (vault_id, seq), UNIQUE (vault_id, stamp, record)) STRICT;
CREATE INDEX vault_ops_by_record ON vault_ops(vault_id, record, field);
-- a later entry: the ids of vaults a keeper erased, and whose they were
-- (empty: erased before that was kept, refused for everybody)
CREATE TABLE erased_vaults (id TEXT NOT NULL, person_id TEXT NOT NULL, erased_at INTEGER NOT NULL, PRIMARY KEY (id, person_id)) STRICT;
```

### Permission helpers (`crates/server/src/vaults.rs`)
- `may_keep(conn, subject, person)`: if the subject has role `child` anywhere, true when `person` is `admin` or `adult` in a household where the subject is a child. Otherwise `person == subject`. Being instance admin gives nothing. It is asked only when a person's first vaults are made and when a keeper is added, never about vaults that already have keepers.
- `access(conn, vault, person) -> Option<bool>`: `None` without a place among the holders of the newest epoch, or when the holder is neither the subject nor shares a household with them. Otherwise `Some(manages)`, from the roster.
- Leave `family::access` as it is. `family::sync` checks first whether the id is a vault and, if so, calls `vaults::sync`. `live.rs` `hears` asks `family::access`, then `vaults::access`.
- `vaults_left_behind`: how many vaults have no keeper who holds the key and can reach it. A removal that raises the number is refused with 409 `vaults_left_behind`.

### Routes (`lafamilia_api::health_paths`)

| Route | Who | Does |
| --- | --- | --- |
| `GET /v1/keys` | anyone signed in | Own key and recovery box; public keys of people sharing a household |
| `POST /v1/keys` | self | Create; same key replaces the box only; another key needs `replaces` = current key and runs start-over; else 409 `keys_exist` |
| `POST /v1/keys/links` | self | Store for 600 s, at most 5 per person (429 `too_many_links`) |
| `GET`, `DELETE /v1/keys/links/{id}` | same person | 404 until present |
| `GET /v1/vaults` | anyone signed in | Vaults where the caller holds the newest key: every roster, and the caller's grant |
| `POST /v1/vaults` | the subject or an allowed guardian | Create a batch with first rosters, or a vault again with the chain its keeper holds; `known` must equal the subject's current number of vaults that some keeper reaches, else 409 `vaults_exist`; once the person has vaults only a keeper may make more; at most 12 per person. 409 `erased` for the id of a vault a keeper erased, refused only for the person whose vault it was; 409 `vault_id_taken` if another person's vault has the id. Answers 201 without a body |
| `POST /v1/vaults/{id}/epochs` | a keeper of the newest roster | The next epochs, the box of the previous key, and the grants of the last one, in one transaction. 409 `epoch`, 409 `key_changed`; 400 `invalid_roster`, `invalid_keeper`, `invalid_grant`, `invalid_recipient`, `too_many_epochs` |
| `DELETE /v1/vaults/{id}` | a keeper; an admin of a household of the subject, if no keeper reaches the vault any more | Erases vault and entries, and remembers its id and whose it was |
| `POST /v1/households/{id}/members` | household admin | `{name}`: a managed member with role `child`, no identity |

The server checks the chain (signatures, digests, that the signer kept the roster before), that the caller keeps the vault, that every keeper new in the newest roster may keep it (the roster before it is the newest one the server stored), that every given member has a grant and nobody else has, that recipients share a household with the subject and have keys, and that the keys in the rosters are their current ones. It cannot check that a grant opens. Unknown and not-allowed vaults both answer 404. Creating, advancing and deleting send `live.changed(vault)`. `purge_expired` also clears `key_links`.

### `vaults::sync`, in one transaction
1. No access: 404. Operations without write permission: 403.
2. Each op passes `check_op`, then: `record` is 32 lowercase hex; a `Set` has `field == format!("{:016x}", stamp.device)` and a string value that decodes and passes `looks_like_entry`, with epoch between 1 and the current one. Otherwise 400 `not_sealed`.
3. Accept but do not store an op if a row of the same record has `stamp >=` it and the same field or `''`.
4. Insert with `next_seq`. Then delete rows of the record with a smaller stamp and the same field (all fields, if the op is a deletion). Keep `bytes` up to date.
5. If `bytes` grew and exceeds 64 MiB: roll back, **507** `vault_full`. Not 413, which the client treats as "drop this edit".

An older epoch is accepted: after a restore, phones send entries of older epochs again. An edit that waited while the members changed is sealed again with the newest key before it is sent, whichever device's slot it is in (entries brought back from a lost vault wait in the slots of the phones that wrote them); a locked phone, which cannot do that, receives only until it is unlocked, and what does not open when unlocked waits too, with the vault shown as `Unreadable`: whether the server has it already cannot be told, and under an older key it may reach somebody taken out since.

### API types (`crates/api/src/health.rs`)
```rust
pub struct Keys { pub mine: Option<MyKeys>, pub members: Vec<MemberKey> }
pub struct MyKeys { pub public_key: String, pub recovery_box: String }
pub struct MemberKey { pub person_id: String, pub public_key: String }  // 86 characters: X25519 ‖ Ed25519
pub struct SetKeys { pub public_key: String, pub recovery_box: String, pub replaces: Option<String> }
pub struct KeyLink { pub id: String, pub sealed: String }
pub struct Vaults { pub vaults: Vec<Vault> }
pub struct Vault { pub id: String, pub person_id: String, pub epochs: Vec<VaultEpoch>, pub grant: Option<String> }
pub struct VaultEpoch { pub roster: String, pub signature: String, pub previous: Option<String> }  // previous: box of the key before
pub struct NewVaults { pub person_id: String, pub known: u32, pub vaults: Vec<NewVault> }
pub struct NewVault { pub id: String, pub epochs: Vec<VaultEpoch>, pub grants: Vec<NewGrant> }  // one roster for a new vault, the whole chain for one made again
pub struct NewGrant { pub person_id: String, pub sealed: String }
pub struct AdvanceVault { pub epoch: u32, pub epochs: Vec<VaultEpoch>, pub grants: Vec<NewGrant> }
pub struct NewManagedMember { pub name: String }
```
`Member` gains `#[serde(default)] managed: bool` (no row in `identities`).

## 5. Core

### Local database (`local.rs`)
- `edit_with(&self, space, record, now, make: impl FnOnce(Stamp, &Record) -> Result<Change, CoreError>)`: ticks the clock, hands over the stamp and the held outer record, merges, queues. **Not journalled**: `undo_to` does not cover vaults, so the app asks before deleting.
- `Local::edit` refuses any space that is a known vault (a `Mutex<HashSet<String>>` filled from `health_vaults` at open and on every refresh). This one gate keeps `set_field`, `create_task` and the rest from writing plaintext into a vault.
- `forget_space(space)` drops records, outbox and cursor. Use it when a vault leaves the listing, except an own vault with unsent edits.

### Sync
- `Core::sync` handles households as today, then vaults, but only if `health_keys` knows an own key.
- It fetches `/v1/keys` and `/v1/vaults`, judges and stores the listing, then calls `sync_space` for each vault that is trusted, has a grant and has no problem. A sealed vault always receives and sends deletions first when the server answers 507. It never needs unlocking; edits stamped ahead of the clock are re-stamped and re-sealed when the phone is unlocked.
- A vault's error does not stop the others; the first one is returned at the end.

### State and session API (`crates/core/src/health/`)
```rust
pub enum HealthState {
  NotSetUp,
  KeysElsewhere,                                   // keys exist, this phone has none: link or recover
  WaitingForLink { qr: String, seconds_left: u64 },
  KeysReplaced,                                    // this phone's key is not the server's any more
  Locked,
  Unlocked { recovery_confirmed: bool },
}
pub enum HealthArea { Fitness, Illness, Cycle, CycleForecast, Migraine }
pub enum KeyTrust { NoKeys, New, Unverified, Verified, Changed }
pub enum HealthProblem { Locked, NotSetUp, AlreadySetUp, NoKeys, WrongRecoveryKey, KeyChanged, KeyMismatch,
                       LinkExpired, NotAllowed, Unreadable, WentBack, Missing, Untrusted, MoreReaders }
// CoreError gains: Health { problem: HealthProblem }

impl Core {
  pub fn health_state(&self) -> Result<HealthState, CoreError>;
  pub async fn health_refresh(&self) -> Result<HealthState, CoreError>;   // server state; judges the listing; repairs and makes missing own vaults
  pub async fn health_set_up(&self) -> Result<String, CoreError>;         // the recovery key, once
  pub fn health_recovery_confirmed(&self) -> Result<(), CoreError>;
  pub async fn health_new_recovery_key(&self) -> Result<String, CoreError>;
  pub async fn health_recover(&self, recovery_key: String) -> Result<HealthState, CoreError>;
  pub async fn health_start_over(&self) -> Result<String, CoreError>;
  pub fn health_unlock(&self) -> Result<HealthState, CoreError>;
  pub fn health_lock(&self);
  pub fn health_begin_link(&self) -> Result<HealthState, CoreError>;
  pub async fn health_poll_link(&self) -> Result<HealthState, CoreError>;
  pub fn health_cancel_link(&self);
  pub async fn health_approve_link(&self, scanned: String) -> Result<(), CoreError>;
  pub fn health_verify_code(&self) -> Result<String, CoreError>;
  pub fn health_verify(&self, scanned: String) -> Result<String, CoreError>;       // the person's id
  pub fn health_accept_key(&self, person: String, key: String) -> Result<(), CoreError>;
  pub fn health_members(&self) -> Result<Vec<HealthMember>, CoreError>;            // person_id, name, trust
  pub fn health_vaults(&self) -> Result<Vec<HealthVault>, CoreError>;
  pub async fn health_share(&self, person: String, area: HealthArea, with: String) -> Result<(), CoreError>;
  pub async fn health_unshare(&self, person: String, area: HealthArea, with: String) -> Result<(), CoreError>;
  pub async fn health_set_up_child(&self, child: String, guardians: Vec<String>) -> Result<(), CoreError>;
  pub async fn health_delete_vault(&self, person: String, area: HealthArea) -> Result<(), CoreError>;
  /// Admins: vaults nobody reaches. A guardian: what the phone refuses (`erasable`).
  pub async fn health_erase_stranded(&self, person: String) -> Result<(), CoreError>;
  /// "Did Rosa set these up?": yes takes `keeper` for a keeper of the child's vaults and judges the refused ones again; no lets them be `erasable`. Only for a child the caller looks after, and a signer of a refused vault of that child whose key is believed here (`HealthVault.signer`); else `NotAllowed`.
  pub fn health_accept_keeper(&self, person: String, keeper: String) -> Result<(), CoreError>;
  pub fn health_decline_keeper(&self, person: String, keeper: String) -> Result<(), CoreError>;
  pub async fn add_managed_member(&self, household: String, name: String) -> Result<(), CoreError>;
}
```
`HealthVault { person_id, name, area, can_write, readers: Vec<VaultReader { person_id, name, known, trust, needs_reshare, manages }>, problem: Option<HealthProblem>, unreadable, rings, stranded, erasable, signer: Option<VaultSigner { person_id, name, compare_first }> }`. `erasable` marks a child's vault that this phone refuses while this person is a keeper of it by the server's list, and whose signer cannot be asked about or was said no to: the screen offers to erase it for everybody (`health_erase_stranded`), with the warning that other keepers' phones may read it, and the child can be set up anew afterwards. `signer` is who signed such a vault, with the name this phone pinned, when the person may be asked "did they set these up?" first (`health_accept_keeper`). `rings` says whether this phone rings for the medicine of an illness vault, or shows the running attack of a migraine vault in its notification and widget, so that the screen can say where it does not (see Medication reminders, and the migraine page, which says it for a child whose vault this phone took on the server's word). `readers` are the members of the newest trusted roster, without oneself. `HealthMember` carries the key shown, so that `health_accept_key(person, key)` accepts exactly what the person saw. `HealthState::Unlocked` has `readers_checked`, false after a recovery until `health_readers_checked()`. `MoreReaders` is the problem of a listed vault that has readers a lost one did not have.

**State from local facts:** no own key known is `NotSetUp`. Key known but no secret is `KeysElsewhere` or `WaitingForLink`. Secret's public key differs is `KeysReplaced`. Otherwise `Locked` or `Unlocked`.

**Session:** `Mutex<Option<Session>>` holds the identity, the keys per vault and epoch, and a cache `(vault, record) -> (outer latest stamp, inner Record)`, reused while the stamp matches. `health_lock` drops it. Views live only there.

**Biometrics are a screen lock, not cryptography.** The platform shows its prompt, then calls `health_unlock`. A platform-bound key would need a second secure store and is left out.

### Domain records
All live in the vault. Integers for units, days as `YYYY-MM-DD`, moments as milliseconds. Each kind gets `…Draft`/`…Info` types and `add_`, `save_`, `delete_` and list functions taking `person: String`, in the style of `tasks.rs`.

| Area | `kind` | Fields |
| --- | --- | --- |
| Fitness | `workout` | `sport` (`walk run cycle swim strength yoga ball hike other`), `at`, `minutes`, `metres`, `kcal`, `effort` 1–5, `note`, `source` |
| | `weight` | `at`, `grams`, `note`, `source` |
| | `sleep` | `from`, `to`, `quality` 1–5, `source` |
| | `steps` | `day`, `count`, `source` (largest count per day wins when read) |
| Illness | `episode` | `name`, `from`, `to`, `note` |
| | `symptom` | `episode`, `at`, `name`, `severity` 1–3, `note` |
| | `temperature` | `episode`, `at`, `centi` (3000–4500), `note` |
| | `medication` | `name`, `dose`, `times` [`HH:MM`], `repeat`, `from`, `to`, `paused`, `remind` [person ids], `note` |
| | `intake` | `medication`, `name`, `dose`, `day`, `time` (`""`: as needed), `at`, `by`, `state` (`taken`, `skipped`) |
| | `vaccination` | `name`, `day`, `batch`, `doctor`, `next` |
| | `visit` | `episode`, `at`, `doctor`, `reason`, `note` |
| Cycle | `cycle_day` | `day`, `flow` 0–4, `symptoms` [ids], `mood` 1–5, `centi`, `lh`, `pregnancy` (`positive`, `negative`), `note` |
| | `cycle_settings` | `enabled` |
| Forecast | `cycle_forecast` | `last_start`, `typical`, `shortest`, `longest`, `period_days` |
| Migraine | `migraine_settings` | `enabled`, `since`, `saved` |
| | `migraine_attack` | `start`, `end` (0: not said), `end_unknown`, `sign`, `saved`, `zone`, `joined` [ids], `type`, `pain`, `side`, `aura`, `nausea`, `light`, `sound`, `triggers` [ids], `note`, `said_<field>` (when each answer was said), `after` (the attack this one marked as of unknown end) |
| | `migraine_medicine` | `name`, `dose`, `counts` |
| | `migraine_dose` | `medicine` (or `""`), `name`, `dose`, `counts`, `at`, `zone`, `by`, `effect` |

- Two `cycle_day` records for one day (phones apart) are merged when read; for each field the answer given last wins. Each answer carries when it was given (`said_<field>`), and an edit writes only what was said: an answer that is copied along would get a new date and beat what another phone said meanwhile.
- `intake` is append-only. Two intakes for one dose are **both** shown, because a double dose matters.
- `AfterDone` is refused for medication. No `times` means "as needed".
- Import: `fitness_import(person, Vec<ImportedEntry>) -> u32` skips known `source` ids.

```rust
pub fn medication_day(&self, person: String, day: String) -> Result<Vec<DoseInfo>, CoreError>; // state Open | Taken | Skipped, by, at, key
pub fn answer_dose(&self, key: String, taken: bool) -> Result<(), CoreError>;                  // works while locked
pub fn take_as_needed(&self, person: String, medication: String) -> Result<(), CoreError>;
pub fn cycle_overview(&self, person: String, today: String) -> Result<CycleOverview, CoreError>; // for owner, full reader or forecast reader
```

### Cycle prediction (`crates/model/src/cycle.rs`, pure)
- **Period:** days with flow ≥ 2 (light) or more, joined across gaps of at most 2 days. Spotting does not start one.
- **Cycle length:** start to start; ignore lengths outside 15–60. Use the last 6; with fewer than 2, return `None` ("not enough yet").
- `typical` = median (the lower of two middles). `shortest = min(shortest seen, typical - 1)`, `longest = max(longest seen, typical + 1)`.
- **Next period:** `last_start + shortest … + longest`, most likely `+ typical`.
- **Fertile days, rough:** from `earliest - 19` to `latest - 13`.
- `irregular` if `longest - shortest > 9`. `late_days` counts days after the latest date; the range does not roll forward.
- Every answer carries `contraception_notice: true`, and the UI must show `health_cycle_notice`.

Worked example (use as a test): starts 2026-01-01, 01-29, 02-28, 03-27 give lengths 28, 30, 27. Next period 04-23 to 04-26, most likely 04-24. Fertile 04-04 to 04-13.

### Partner sharing
Two choices: **"Dates and forecast only"** shares the forecast vault, **"Everything"** shares the cycle vault. The forecast record is written when it is first shared and after each cycle edit that changes it, never while unshared. The forecast vault holds no symptoms, mood, tests or fertile days, and the partner's view does not compute fertile days.

### Medication reminders while locked
- `Core::reminders()` also returns doses when `person` is the signed-in person. It builds a **temporary** session from SecureStore, reads only illness vaults, and drops it. No plaintext schedule is ever stored.
- A dose rings for the people in `remind`, unless an intake for that day and time exists. A phone rings only for an illness vault that opens and that its person set up themself, or whose keepers' keys they checked by scanning their codes (`HealthVault.rings`). A guardian's phone therefore rings for a child's medicine once the keepers' keys are checked, or the person set the vaults up themself; one that took the vaults on the server's word at first contact does not ring, and the screen where the people to remind are chosen says so.
- New `AgendaKind::Medication`; `id` and `key` = `med|vault|medication|day|HH:MM`.
- `title` is **empty** unless the person turned "discreet" off (`HealthPrefs { discreet: true, ask_to_unlock: false }`, per phone). The app then shows a neutral text.
- The notification's "Taken" and "Skipped" call `answer_dose`.
- After a restart, reminders come once the phone has been unlocked, as today. If keys are missing, there are none and nothing fails.

### Migraine (`crates/core/src/health/migraine.rs`; the counting is `crates/model/src/migraine.rs`, pure)
The records are in the table above; the words they hold are the enums' (`pain`: `none mild moderate severe`, `side`: `left right both`, `aura` and the other answers: `yes no`, `effect`: `free better none`, `type`: `migraine` or `headache`). A field that is not said is not in the record, except `end`, where `0` is what takes an end back, and an answer that was taken back: it is there as `""` with its moment (`said_pain`), which is what makes it win over the older answer of another phone. The effect of a dose is taken back the same way (`migraine_effect` with `NotSaid`, for the answers given in the time the question is asked), so that the question is due again.

- **Records and days.** A record is an attack, so two phones that start one apart make two. A read joins them by time alone (`migraine::join`): a record joins if it starts before the attack's end or, while no end is said, within 12 hours after its last sign. The kind plays no part. Doses are never joined and belong to an attack by time (`migraine::owner`), not by a stored id.
- **Tidying up.** The next write puts the merged fields with its change into the record with the smallest id, only the fields that differ, with a `saved` above every record it replaces. Then it deletes the others; the kept record lists their ids in `joined`. Every function that takes an attack accepts those ids too, so an open quiet screen keeps working when another phone tidies up. A deleted record that comes back (a third phone edited it after the deletion, which seals the whole record again) is joined again by the same rule. Each answer carries the moment it was said (`said_pain`, `said_type`, …, one field each so that two phones that edit one record keep each other's), tidying up copies those unchanged, and the merge picks, for each field, the answer said last among the records that say it. A write of another field, or a deleted record that comes back, does not make an old answer new. A record that says nothing of the type does not overrule one that does. Not knowing the end holds only while nothing was used after somebody said so.
  Limits: when two phones write *the same field of the same record* while offline, the vault's own merge of that field (the later write) decides before this one, and a phone that tidies up writes the answers it knows into the kept record; the older answer can win there. And an attack that one phone ended and another used after the end, both holding the one record, is over: with two records the same acts let it go on.
- **While locked.** A running attack is a key `mig|vault|attack`. These work with the identity from SecureStore, as a medication reminder does, and offline:

```rust
pub fn migraine_now(&self, now_ms: i64) -> Result<MigraineNow, CoreError>;   // running attacks, one read for the widget and the notification
pub fn migraine_start(&self, person: String, at_ms: i64, zone: String, new_one: bool) -> Result<String, CoreError>; // a key
pub fn migraine_note(&self, key: String, draft: AttackDraft) -> Result<(), CoreError>;
pub fn migraine_take(&self, key: String, medicine: String, at_ms: i64, zone: String) -> Result<String, CoreError>;  // a dose id
pub fn migraine_untake(&self, key: String, dose: String) -> Result<(), CoreError>;
pub fn migraine_effect(&self, key: String, effect: Effect, now_ms: i64) -> Result<(), CoreError>; // one answer for all due doses
pub fn migraine_still(&self, key: String, now_ms: i64) -> Result<(), CoreError>;
pub fn migraine_end(&self, key: String, end_ms: i64) -> Result<(), CoreError>;
pub fn migraine_resume(&self, key: String) -> Result<(), CoreError>;   // within 24 h of the end, and no later attack
pub fn migraine_cancel(&self, key: String) -> Result<(), CoreError>;   // within 10 minutes of the start
```

  All are refused while the diary is off or for somebody who may only read it (`Invalid`, `NotAllowed`), and with the problems of a missing key as everywhere else. `migraine_start` returns the attack that is running or unsure instead of a second one; with `new_one` the old one is marked as one whose end is not known, and the new one must begin after its last sign. A time more than five minutes ahead of the clock is refused. Only these functions move an attack's last sign, and only of the last attack: a tap on an older one (a screen left open) answers it and moves nothing, since a sign past the start of the later attack would join the two. A start that lies inside an attack that is over is refused, unless that attack's end lies still ahead of the clock (a fast clock on another phone): then that attack goes on and its key is returned. Taking back a new attack (`migraine_cancel`) takes back the mark on the old one. A double tap on a dose of no named medicine is one dose within five seconds, since two medicines taken together cannot be told apart then.
- **Privacy on the phone.** With `ask_to_unlock` on and no open session, `migraine_now` returns no medicine and no dose with a name (`names_hidden`); the app offers "a medicine was taken" (`migraine_take` with no medicine) and the dose is named later. The core decides this, so no screen has to.
- **Turning on, the page, the paper.** These need the health screens open:

```rust
pub async fn migraine_turn_on(&self, person: String, today: String) -> Result<(), CoreError>;   // does all the button needs
pub fn migraine_turn_off(&self, person: String) -> Result<(), CoreError>;                       // keeps what is in it
pub fn migraine_people(&self) -> Result<Vec<MigrainePerson>, CoreError>;                       // for whom the page opens: oneself, then the others by name
pub fn migraine_overview(&self, person: String, now_ms: i64, zone: String) -> Result<MigraineOverview, CoreError>;
pub fn migraine_days(&self, person: String, from: String, to: String) -> Result<Vec<MigraineDay>, CoreError>;
pub fn migraine_doses(&self, person: String, from: String, to: String) -> Result<Vec<MigraineDoseInfo>, CoreError>; // all doses of the days, also outside any attack
pub fn save_migraine_attack(&self, person: String, draft: AttackDraft) -> Result<String, CoreError>;  // also entered afterwards
pub fn delete_migraine_attack(&self, person: String, id: String) -> Result<(), CoreError>;
pub fn migraine_medicines(&self, person: String) -> Result<Vec<MigraineMedicineInfo>, CoreError>;
pub fn save_migraine_medicine(&self, person: String, draft: MigraineMedicineDraft) -> Result<String, CoreError>;
pub fn delete_migraine_medicine(&self, person: String, id: String) -> Result<(), CoreError>;
pub fn save_migraine_dose(&self, person: String, draft: MigraineDoseDraft) -> Result<String, CoreError>;
pub fn delete_migraine_dose(&self, person: String, id: String) -> Result<(), CoreError>;
pub fn migraine_medicine_ideas(&self, person: String) -> Result<Vec<MedicineIdea>, CoreError>;
pub fn migraine_cycle_days(&self, person: String, from: String, to: String) -> Result<Option<Vec<CycleDayNumber>>, CoreError>;
pub fn migraine_report(&self, person: String, from: String, to: String, now_ms: i64, zone: String, notes: bool, cycle: bool) -> Result<MigraineReport, CoreError>;
```

  - `migraine_people` says, for each person, whether their migraine vault is `usable` (there and opens here), whether the caller `can_turn_on` the diary (it is theirs or a child's they look after, and it is off or its vault is still to be made; never for a reader), and for a child's vault still to be made the names of the other guardians who will keep it with the caller (`keepers`, the same rule as `migraine_turn_on`). Somebody whose vault has a problem is listed with that `problem`. The page asks this instead of guessing from an error.
  - `migraine_turn_on` reads the server again, makes the vault if it is missing, then writes the settings. For the person that is what the next refresh would do, with the difference that a vault which still is not there returns the problem of the vault that stops it (`HealthProblem`), never success. For a child it makes the Migraine area alone, with the keepers whom every vault of the child that opens lists as given the key, whose key this phone believes and who are still guardians of the child; the others are left out (a changed key or a changed role of one keeper must not stop the diary; a guardian left out is added later as today). A vault of the child with a problem, or a newer state that waits to open, stops it with that problem, as it stops any change of keepers: the roster here may still name somebody who was taken out. A child with no vault that opens is `NotSetUp`, and the diary does not set a child up; the guardian who is not told so by the server sets up with `health_set_up_child`, which lists the others. A vault of the person that the server lost (`Missing`) is looked for once more, and else returned as the problem, never success. If the other guardian was quicker (409 `vaults_exist`) it reads again and goes on. The day it was turned on goes into a record of its own, so that two phones that turn it on apart each keep theirs and the earliest is read.
  - Everything is refused with `Invalid` while the diary is off, for a start or an end more than five minutes ahead, for an attack that would run into another (the join would swallow it), and for an end before the start. `NotAllowed` is a reader or no vault. No function adds an error variant.
  - Figures are the migraine vault's alone, the same for whoever reads it (ADR 11). `migraine_report` tells an end somebody said is not known (`end_unknown`, a line's flag and a count) from one that was never said (`without_end`), so that the paper does not call an answer a gap. It takes `cycle` and gives a cycle day to the attacks only if the caller holds the cycle vault itself; it never makes one up from the forecast. Months before the day the diary was turned on appear only if they hold entries; the month that holds it says `since_day`.
  - Names stay out while the phone hides them: `migraine_now` leaves out the note of an attack too, which may name a medicine. `migraine_medicines` is empty while the diary is off. A medicine that is deleted writes what it said about counting into its old doses first, so that their days do not change, and they can still be edited with its id.
  - `MigraineNow.enabled` is false for a diary that is on but was taken on the server's word, without the keeper's key checked: it is left out of the widget and the notification (decision 20), and the page, which reads it, shows it. The page says why from `HealthVault.rings`, which is false for it.
  - `migraine_medicine_ideas` lists the medicines noted as needed in the illness diary of whoever holds both, and is `NotAllowed` for a reader.
- **Notifications** are for one's own attacks and those of children one looks after, and only for vaults the person accepted themself (`trust::accepted_by_self`); somebody who is shared the diary gets none.

## 6. Emergency card: not encrypted
- Record `emergency` in the household space: `person`, `blood`, `allergies`, `conditions`, `medication`, `contacts` [`name`,`phone`], `doctor`, `note`. One per person.
- **Why:** in an emergency it must open for any family member, including one who never set up health or whose key just changed. A card that fails to open is worse than one the admin can read.
- **Limits:** opt-in; never filled from the vault; the editor says "Everyone in the household and whoever runs the server can read this."
- **Lock screen:** a second opt-in on the person's own phone, as an ongoing notification with public visibility.
- **Alternative if the owner refuses:** a fifth area shared to every member with keys, plus a local copy for the lock screen. Members without keys would see nothing.

## 7. Threat model

| Against | Protected | Not protected |
| --- | --- | --- |
| Server admin, stolen database or backup | All entries, area names, keys, recovery key | Who has vaults, who shares, times, counts, sizes; the emergency card |
| Hostile server | Reading; forging entries or grants for people and vaults the phone already knows; restamping old content; adding readers or a vault of its own to a known person, also in the place of a vault the phone was told of at linking; rolling back an epoch (noticed, not undone); sending a lost vault's entries to a vault it lists in place of the one just made, or to readers the lost one did not have | Withholding or deleting data, also a removal that never reaches a phone; two guardians seeing different states; a key swapped at first contact until checked by QR; a first listing that is a backup, or a made-up vault, on a phone that has never seen that person |
| Household member, or household or server admin | Writing to or reading others' vaults (server refuses, and they have no key) | Guardians can delete a child's vault |
| Reader of a shared vault | Changing it through the server | Copying what they see; with a hostile server's help, forging entries, since they hold the key |
| Removed reader | New entries | What they already had; edits sealed offline before the change, if the server helps |
| Stolen access token | Content | Start-over or deletion destroys data |
| Someone holding the unlocked phone | With "ask to unlock": the screens | A rooted or compromised phone |
| Found recovery sheet | Useless without signing in as the person or the database | Both together open everything |
| Losing all phones and the sheet | – | The data is gone; set-up says so |

### Left out of version 1
- Ending one lost phone's access by itself: keys are per person. Signing it out stops new data only.
- Recovering one's own vault from a reader; handing over when a child becomes a teen. A role change takes nothing away and gives nothing.
- Telling a server restored from an old backup from the truth, on a phone that remembers nothing: the recovery screen asks the person to look through who may read.
- Guardians are equals: any keeper can take another out of the roster, and an admin can remove a member although the vaults stay (`leave_vaults`). Nobody is ranked above another.
- Two adults who each set a child up anew after a total loss: the second set is refused on the phone of the first (`Untrusted`, and its areas are held by the lost vaults). The person forgets whom they trusted (`health_forget_person`), which makes the second set trusted, and then lets go of the lost copy; it is never merged into a set that somebody else made. Bringing it back instead leaves two sets side by side.
- Undo for health entries; photos; family challenges; stock deduction for medicines.
- Re-encrypting old entries; hiding timing; post-quantum keys; biometrics bound to the key.

## 8. Tests

**Fixed vectors.** Inputs: identity secrets are 32×`11` (A), 32×`22` (B), 32×`33` (E, ephemeral), all clamped; vault keys 32×`44` (epoch 1), 32×`55` (epoch 2); nonce `00..17`; vault `00000000000000000000000000000001`; record `…0002`; slot `00000000000000ff`; person `ada`, recipient `bea`. The tests **open** these.
```text
pub A 7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13
pub B 0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20
pub E 7b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b14
entry, plaintext {"fields":{}} epoch 1: 1069 bytes, SHA-256
bad8e9b008ffbf6ce1ab085eb1ee5a3e51a7b190cb53a8b8f564126ddc05e113
(seal deterministically inside the test with the fixed nonce, compare the hash)
previous (epoch 2 wraps epoch 1)
01000102030405060708090a0b0c0d0e0f10111213141516170325fd52012a3807806f679302d87e6f6865b79e7b2479e93b74d0830c0fb1a896454b62854711eea00af50ac67f634e
grant (HPKE Base, ephemeral key E; epoch 1, subject ada, recipient bea=B, area 3)
017b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b1427da7367516957c0ec597a46b7ae047950a913a6030044408e6d64853cca721737a19866f83391eda9ffb9633dee9276ff
recovery key of bytes 00..0f
000G-40R4-0M30-E209-185G-R38E-1YTW-4545
recovery wrap key for ada
ce023bc4f7117b52e652a265a0eb0a5e67d1e23cd31725275b833c87990e0269
identity box (A, ada)
01000102030405060708090a0b0c0d0e0f10111213141516178e7dad51e7e327a4f0c772f6aa2e907729d1b945a14981520a6edf23717ec2e05caa334b8689e8e586b534c3019a03ef
link id of E
55edbaf57aae4ed6ec150e340b5113e7b85f9e5a564a724b24cf77409fd3733f
```
Also open the first ciphertext of RFC 9180 A.2.1 (Base) through the crate's own suite types. Grants and links use HPKE Base mode only: the sender is not authenticated by HPKE, a grant is believed because the signed roster names the key it opens and `key_check` matches.

**Properties** (proptest):
- Every envelope round-trips; any flipped bit, or any changed part of its place, fails.
- Sealed length depends only on the padding class.
- Recovery text survives case, spaces and `O`/`I`/`L`; one wrong character is refused.
- Random edits on three devices through slots end in the same record as plain `Record` merging.

**Proof that only ciphertext arrives** (`crates/core/tests/health.rs`): the test `Http` keeps all request bodies. Write marker words into every kind of record, sync, then search for them, and for `medication`, `cycle_day` and the raw secrets, in all bodies, in the server's `lafamilia.db` and `-wal`, and in the phone's `app.db` and `-wal`. No hit is allowed.

## 9. Implementer tasks

Tasks 1 and 2 can overlap once 1 has `looks_like_entry`; the rest run in order. Each ends with `make test`, scoped Conventional Commits. Suggested as sub-issues of #7, each blocked by the one before.

**Task 1: `feat(crypto)`: the crate**
- Files: `Cargo.toml`, `crates/crypto/{Cargo.toml,src/lib.rs,context.rs,entry.rs,grant.rs,recovery.rs,link.rs}`, `crates/server/src/secrets.rs`, README table.
- First: add the dependencies, build for the host and with `cargo ndk`, and check that `cargo tree -d` shows one chacha20poly1305.
- Accept: the vectors and properties above; a provider secret sealed by the *old* server code (capture one before the bump) still opens.

**Task 2: `feat(server)`: keys, vaults, managed members**
- Files: `crates/api/src/{lib.rs,health.rs}`, `crates/server/src/{db.rs,keys.rs,vaults.rs,family.rs,live.rs,store.rs,lib.rs}`, `crates/server/tests/health.rs`, ADR 8.
- Accept, over real HTTP:
- another adult, the household admin and the instance admin get 404 on read and write; a reader gets 403 on write
- a guardian writes a child's vault, a teen's not
- plaintext, a wrong slot, a bad length or a future epoch gives 400
- superseded slots vanish, a deletion removes all older slots, and a new device still reaches the same state
- resending changes nothing; 507 when full, while deleting still works
- a change of members is atomic, 409 on a stale epoch, and the removed person gets 404; a roster not signed by a keeper, a grant for somebody not named, or a key that is not the roster's is refused
- start-over deletes exactly what section 2 says
- links expire and are invisible to others; feeds and wishes refuse vault ids

**Task 3: `feat(core)`: keys, sharing, sealed records**
- Files: `crates/core/src/health/{mod.rs,keys.rs,vault.rs}`, `local.rs`, `family.rs`, `lib.rs`, `crates/core/tests/{common/mod.rs,health.rs}`.
- Internal helpers for task 4: `vault_of(person, area)`, `vault_records`, `vault_put`, `vault_create`, `vault_delete`.
- Accept, with several phones and a real server:
- set-up, link and recovery each open the same data; a wrong recovery key is refused
- two phones of one person edit one record offline and lose nothing
- share, read on the partner's phone, unshare: new entries stay closed
- a server that swaps a key gives `Changed`; one that lowers the epoch gives `WentBack` and is repaired by the keeper's phone; one that invents a vault or a chain gives `Untrusted`, and nothing is sealed under its key; an invented holder gets no key at a change
- set-up with the screen and the background sync asking all the while returns the recovery key; a lost answer to a change or a new recovery key ends well
- an involuntary sign-out keeps identity and pins, a voluntary one removes them
- ordinary functions cannot write into a vault; the ciphertext proof passes
- **Then the independent review**, done once; the fixes are in. A second look at `trust.rs`, `change_members` and the server's shared check is still due.

**Task 4: `feat(model)`, `feat(core)`: fitness, illness, cycle, reminders, card**
- Files: `crates/model/src/cycle.rs`, `crates/core/src/health/{fitness,illness,cycle}.rs`, `crates/core/src/emergency.rs`, `calendar.rs`, tests.
- Accept: the worked example; too few, irregular and late cycles; gaps and spotting; doses ring while locked and stop once answered; a discreet title is empty; both guardians' intakes show; a forecast reader's phone holds no key for the cycle vault; import twice adds nothing.

**Task 5: `feat(android)`: screens and Health Connect**
- Files: `ui/health/{Setup,Overview,Fitness,Illness,Cycle,Emergency,Sharing}.kt`, `platform/{Reminders,HealthConnect}.kt`, `ui/{Welcome,Shell}.kt` (new error), `i18n/*.toml`, `demo/family.json`, manifest, `libs.versions.toml` (`androidx.health.connect:connect-client` 1.1.0, `androidx.biometric:biometric` 1.4.0).
- Set-up appears only when someone first adds a health entry. The recovery screen offers print and "I wrote it down". Recovery, link and verify screens use `FLAG_SECURE`.
- Opening Health calls `health_unlock`, after the biometric prompt if `ask_to_unlock` is on. With it on, lock after 2 minutes in the background.
- Signing out warns when health is set up on this phone.
- Health Connect reads workouts, steps, weight and sleep after its own permission, and only passes them to `fitness_import`. Can be split off.
- Accept: `make android android-test`, `make shots`, and on two phones the milestone's "done when": a shared vault opens on the partner's device.

## 10. Draft ADR: `docs/adr/0008-health-vaults.md`

```markdown
# 8. Health records are sealed on the phone

Status: accepted

## Context

Fitness, illness and cycle records are nobody's business but the person's
and those they choose, not even the family member's who runs the server.
Yet they must sync, merge and be shared like everything else, and a lost
phone must not mean lost records. ADR 4 promised this; this record says how.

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
- A person has one X25519 key pair, made when they first use health. Vault
keys are wrapped to people with HPKE in its authenticated mode, so that
nobody but a known sender can hand out a key.
- Un-sharing makes a new key. Who gets it is read from the vault itself,
not from the server.
- A new phone shows a code with a one-time public key; a phone that has the
keys scans it and sends them sealed. Or the recovery key opens a copy
that lies sealed on the server.
- Keys of others are remembered at first sight, checked by scanning each
other's code, and a change is shown and stops sharing.
- A child's vaults belong to the guardians. A teen's are their own.
- A partner may be given the cycle's dates and forecast only. That is a
vault of its own, so the rest is closed to them, not just hidden.
- Reminders for medication open the vault for a moment in the background.
Asking for a fingerprint guards the screens, not the stored key.
- The emergency card is not sealed. It has to open for everybody in the
family at the worst moment. It is optional and says who can read it.

## Consequences

- Whoever runs the server sees who has vaults, who shares with whom, when
something was written and roughly how much. They can delete, not read.
- A key swapped at the very first contact goes unnoticed until two people
scan each other's codes.
- Somebody who is removed keeps what they have seen.
- Without any phone and without the recovery key the records are gone.
- One lost phone cannot be shut out by itself, since keys are per person.
- The server cannot search, remind or compute anything from these records;
the phones do.
```
