# What La Familia protects, and what it does not

For whoever runs a server for their family, and for whoever reviews the code.
The reasons behind each choice are in [`docs/adr/`](adr/).

## Who can see what

| | Household records (tasks, calendar, lists, recipes, home, inventory, documents, photos) | Personal space | Health |
| --- | --- | --- | --- |
| The person | yes | yes | yes |
| Household members | yes, guests read only | no | only what was shared, area by area |
| Whoever runs the server | **yes** | **yes** | no: sealed on the phone |
| Somebody on the network | no: https only | no | no |
| Somebody who steals a backup | **yes, unless it was encrypted** | the same | no |

The first bold cell is the one to be clear about. Everything except health
lies readable in the server's database, since the server checks edits, writes
calendar files and shows wishlists. So do the emergency cards that people
switched on (ADR 12). Run the server yourself or let somebody
run it whom you would also hand your family calendar to.

## Threats and what stands against them

| Threat | What helps |
| --- | --- |
| Guessed or stolen passwords | There are none here. People sign in at your identity provider, with whatever second factor it asks for. |
| Another app on the phone starts a sign-in | The server asks "Sign in on this phone?" every time (ADR 3). |
| A stolen token | Access tokens last 15 minutes. A refresh token works once; using it twice ends the sign-in. The database holds digests only, the phone keeps tokens under a Keystore key. |
| A lost phone | Whoever unlocks it sees what the person sees. An administrator ends its sign-ins with `lafamilia-server sign-out`. |
| Plain http by mistake | The app refuses it, except to its own device in development builds. |
| A calendar or wishlist link that gets around | It opens one calendar or one list, read only. It can be ended at any time, and ends by itself when its maker leaves. The owner of a wishlist can open their own link and see what is taken, not by whom; the page asks them not to look. |
| Guessing such links | 256 random bits, one answer for every link that does not work. |
| Pages of the server misused by other sites | No scripts, a strict content policy, no framing, forms accepted from the page itself only. |
| Swamping the server with sign-ins | A limit per source (20), per IPv6 /48 (60) and one overall; when the table is full, the network with the most waiting sign-ins loses its oldest one, so nobody else is shut out. |
| Swamping the server through a calendar link | A feed cuts titles and places at 200 characters and notes at 1000, holds 20,000 entries and 8 MB at most (the earliest days win), is made for two links at a time (sixteen wait, the rest get 503 with `Retry-After`), and is served again from memory for a minute while nothing in the space changed. |
| One space growing without end | The stored operations of a space may add up to 256 MB (`space_quota_mb`); over it a request that sets something gets `507 space_full`, deletions still pass. One sync answer carries at most 4 MB of operations. |
| Another user of the server's machine reads the data | The data folder is 0700 and the database 0600 (also `-wal` and `-shm`), whatever the umask; an older folder of the server's user is tightened at the next start. |
| A restored backup brings back an ended sign-in | A restore ends every sign-in and unused invitation; everybody signs in again (`--keep-sign-ins` for a move to another machine). |
| A harmful file as a photo | Only JPEG, PNG and WebP by their content, at most 8 MB, never served as anything a browser would run. |
| A member who should not be one any more | An admin removes them; their phone deletes what the household shares at its next contact. Health vaults they keep stay on their phone, since they are theirs and may be the only copy. What they saw or copied before, nobody can take back. |
| The push service of a closed app (optional, UnifiedPush) | It learns that a phone of the household was woken, and when: that something changed, never what or why. Every message is the same four bytes, encrypted for the phone. The service is the person's own choice (ntfy at home, or a public one). The server only calls `https` push addresses on the open internet, or hosts named in `push_hosts` (ADR 10). |

## Known limits

- **Whoever holds a wishlist link can promise every wish** on it under a
  made-up name, at most 30 tries an hour per source. Any member of the
  household but the list's owner can take such a promise back.

- **The server's owner is trusted** with everything but health, and can
  delete anything, health included.
- **An emergency card is readable** by everybody in the household and by the
  server's owner, once somebody switched it on; the page says so. The server
  keeps no earlier values and erases the card when it is switched off or its
  person leaves, but backups made before hold it, and a changed app of
  another member could write one, as it could any household record. On the
  lock screen, a choice of its own, whoever holds the phone reads it.
- **Metadata of health records** is visible to the server: who has them, who
  shares with whom, when something was written and roughly how much.
- **First contact:** the first time a phone sees another person's health key
  it takes the server's word for it. Comparing codes in person settles that.
- **A server that rolls back** is noticed only by a phone that remembers the
  newer state. A phone that has just been recovered cannot know, and asks
  the person to check who may read. A server can also withhold or delete
  health data and show it a stale state. It cannot read entries. A phone that
  knows the people involved does not accept a vault that nobody it knows
  signed, nor a roster that a keeper of the one before did not sign. Nobody
  the household does not list is remembered at first contact, and somebody
  the server shows under another id or name is a changed key, also when a
  vault of theirs is what shows them: they are not believed until the person
  says that they know them. A phone that has never seen them takes the
  server's word (first contact, above). A server can keep a removal
  from reaching a phone or show two guardians different states, and a
  guardian whom a phone still lists as a keeper, because the removal has not
  reached it, can sign with the server's help until the phone has made a new
  key without them. A listing that does not open, whether it is locked or
  garbled or withholds a grant, never replaces the keys a phone has, and
  neither does one that gives fewer keys than the phone holds (a wrong box of
  the previous key); a vault whose newer state a phone cannot open only
  receives, and no roster is signed on the older one. What waits under an
  older key and does not open when it is sealed anew is not sent. A phone
  that was linked to another one knows which vaults that one kept and for
  what: a vault that the server hides from it is shown as missing, and one
  that somebody else signed does not take its area.
- **Who looks after a child's vaults** is decided when they are set up or a
  guardian is added. Changing a member's role later takes nothing away and
  gives nothing.
- **Backups are not encrypted** by the server. They contain its key. Encrypt
  them before they leave the machine ([how](self-hosting.md)).
- **Roles are about managing, not secrecy.** Apart from guests, every member
  reads and changes all shared records, children included.
- **Guardians are equals.** Any keeper of a vault can take another out of
  it. A former reader, who holds the old keys, can forge entries for the
  epochs they could read if the server helps.
  That goes for an area that was erased, too: whoever still looks after the
  child in another area may make it anew, also somebody who had been taken
  out of the erased one. They are listed among its readers then. Who is to
  see nothing of a child any more is taken out of every area.
- **A recovery sheet that was replaced** still opens an older box that
  somebody kept, such as a backup of the server, and with it everything
  written since. Only starting over closes that. A guardian who starts over
  loses the right to keep a child's vaults, and another guardian adds her
  again under her new key; she gets the vaults back, also on a new phone.
- **The server remembers the ids of vaults that were erased**, and whose
  they were, so that nobody puts one back with an old chain; it does not
  remember what was in them. Only a vault of the same person is refused, so
  that a member who made a vault under the id of one the server had lost
  cannot keep its owner from bringing hers back. A backup from before the
  erasure does not know it, and a vault erased since is not remembered by a
  server restored from it. An answer "erased" never makes a phone delete its
  copy: the person does that.
- **A person who is removed from the household** while they keep a child's
  vault can be named by an admin (`leave_vaults`): the vaults stay, and an
  admin of the child's household may erase those that no keeper reaches.
  They do not stand in the way of setting the child up, and an admin
  erases them with `health_erase_stranded`.
- **A guardian whose phone refuses a child's vaults** (everybody who signed
  them started over, or the phone remembers other keepers) is still a keeper
  by the server's list, and the server counts the vaults. She may erase them
  for everybody (`health_erase_stranded`, on her command, only for a child
  she looks after, and the server decides), so that the child can be set up
  anew. Another guardian's phone may have read those vaults: what they held is
  gone for all of them. Before that, where the vaults were signed by a
  guardian whose key the phone believes, it asks the person, with the name,
  whether they set the vaults up (next point); only a "no", or a signer who
  cannot be asked about, leaves the erasing.
- **A keeper the person took on their word.** A phone that sees a child's
  vaults for the first time may believe one area that a guardian signed
  alone, take the child's keepers to be that guardian, and refuse the
  others, which another guardian signed: nobody is hostile, and it still
  leaves only the erasing. So the person decides, on that phone only
  (`health_accept_keeper`, never by itself, only for a child they look after
  and a signer whose key is pinned here and who is a guardian of the child).
  What it gives: the phone counts that guardian's signature for the child's
  vaults from now on, until `health_forget_person`. What an attacker gets
  from it, taking the worst one: Rosa, whom Ben took out of every area as a
  guardian, is still an adult of the household and works with the server.
  She cannot sign a roster of the true vaults (she is no keeper there, and
  neither the server nor a phone takes one), nor have herself added, and she
  gets no key of any epoch she was taken out of; what she read before, she
  still holds, as any removed reader. What Ben wrote into the true vaults
  stays there, and is not copied into a vault of hers: of two vaults of one
  area the first stays the vault, nothing is copied and nothing replaced.
  What she does get: with the server she can have a vault of Tom's that she
  signed listed to that phone, and it is taken in. Where the phone holds no
  vault of that area and the server shows it none but hers (the true one
  hidden, lost or erased), it becomes the vault of the area, and what that
  phone writes there afterwards is sealed under a key she holds. Where the
  phone holds a vault of the area, or two refused vaults claim it, the
  person is not asked at all (a yes could only make second vaults), so hers
  cannot win an area against a true one by being listed first. That is the
  price of a yes, bounded by the child, by that phone, and by what that
  phone had not taken in before; it is why the screen asks with her name,
  and why a changed key, a new person or somebody who is no guardian is
  never asked about. Saying no, or letting the row be, leaves
  everything as it was. A yes can be taken back only by
  `health_forget_person`, which makes the child's vaults a first contact
  again.
- **A phone that erased a vault on purpose** deletes it again when it brings
  a newer vault back after the server was restored from before the erase. Only
  what it erased itself, on the person's command; the server decides.
- **A phone rings for a child's medicine only** once the keepers' keys have
  been checked by scanning codes, or when the person set the vaults up
  themself; a vault taken on the server's word does not ring.
- **Names are compared** without invisible characters and with the case
  folded, but not by full Unicode normalisation: a name written with other
  look-alike letters can be a new person. While somebody pinned has left the
  household, every new person is shown as a changed key until accepted.
- **Signing out asks** before it deletes a health key, and so does every
  other end of a sign-in that would. The phone's own store holds what each
  vault is for (the area), which the server never learns. It can still
  guess that a vault is the migraine diary where that vault was made later
  than the others, as for somebody who used health before that area existed
  and for a child whose guardian pressed "turn on" (see "What still leaks"
  in health-vaults.md).
- **Restoring the server from a backup** with `lafamilia-server restore`, at
  the same address or another, is noticed by the phones (a new generation),
  which send again what they hold of health vaults, whoever wrote it, and
  what they wrote in the household; what other people wrote there and no
  phone holds any more is lost. A data folder put back by hand, without the
  command, has no new generation and is not noticed. A server that shows an
  old state to a phone that never saw a newer one cannot be told from the
  truth. A person brings lost health vaults back on command, area by area;
  one that another phone made anew meanwhile is not made twice, its entries
  are copied over, but only into a vault that somebody who keeps the lost one
  signed, that nobody reads who could not read the lost one (what was written
  since must not reach a former reader), and never into one shown as a second
  vault of its area. Only into the vault just made, when an id was taken.
  After a restore a phone that repairs second takes the listed chain over
  with its own entries if the newest roster is its person's own.
- **A server whose clock was ahead** can make one record wait until that
  time has passed on the phone; other records go on.
- **At most 500 epochs** per vault: a vault that would pass this must be made anew.
- **One stolen phone** cannot be shut out of health alone: the key belongs to
  the person, not to the device. Start over with a new key if a phone was
  stolen unlocked.
- **Restoring a server that has health records** is repaired by the phones
  on the person's command (`health_restore_vaults`): a randomised hostile
  server (`crates/core/tests/health_adversary.rs`) finds no way left in which
  a removed reader comes back or a person is stuck, in 600 games of its own
  choosing; that is a test, not a proof. A phone may still ask the person to
  share or un-share an area by hand where the repair cannot tell who may read.
- The project has not been audited by an outside party.

## Reporting a problem

Please do not open a public issue for something that endangers other
families. Use *Security → Report a vulnerability* on GitHub.
