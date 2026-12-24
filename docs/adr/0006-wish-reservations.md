# 6. Wish reservations live outside the synced records

Status: accepted

## Context

A wishlist is for being given things, and the point of giving is the
surprise. Grandma opens the link, sees "Bike helmet", and says she will give
it, so that the aunt does not buy the same one. The list's owner must not be
able to find out. The family works the other way round: everybody on the
household's space, the owner included, has every record of it on their
phone, and sync (ADR 4) makes that so by design.

If a promise were a field of the wish (`reserved_by`), it would be on the
owner's phone after the next sync, in the local database, in a backup, in the
JSON that `records` returns. Hiding it in the app's screens would keep an
honest person from seeing it and nobody else: the rule "the owner's view never
reveals reservations" would live in Kotlin, in every version of every app
(see the rule that logic lives once, in Rust), and the secret would still be
on the device. A field-level permission in sync would be a second rule in the
middle of the one thing that is deliberately dumb: records merge, with no
idea what they mean.

## Decision

- Who has promised which wish is not a record. It lives on the server, in
  `wish_reservations`, one row per wish, and in no operation that sync sends.
  The phones ask for it through `GET` and `POST …/wishlists/{list}/
  reservations`.
- Those routes refuse the list's owner. The server decides who the owner is
  from the list's own record (`owner`), the one piece of the list it has to
  read, and it reads every stored operation on that field, not the merged
  value: whoever any operation has named as owner stays refused, so writing
  the field empty for a while gains nothing. An owner may still send a link
  to their own list to a grandmother: that is what the page is for. They
  could open it themselves and see what is taken, though not by whom, so the
  page and the app ask them not to. Everybody else in the household, guests included, may read and
  make promises; only who made a promise takes it back, and any of them may
  take back one that was made on the public page, whose browser may be gone.
- A promise is made by a member under their name, or on the public page
  under a name the visitor types. The visitor gets a cookie, scoped to that
  one link, whose digest is stored with the promise; only that browser gets
  an "undo" for it. The page says that a wish is taken, never by whom.
- A promise for a wish that is ticked off or deleted is dropped when the
  server next looks at the list. A wish that comes back is free.
- The page for people with no account is `/w/lfw_<token>`: random token,
  digest only in the database, shown once at creation, the same 404 for every
  link that does not work, bound to its creator's standing like a calendar
  feed (ADR 5). It shows one list and the owner's name, nothing else.
  Promising from it is limited to 30 tries an hour per source, and a form
  must come from the page itself (`Origin` / `Sec-Fetch-Site`).

## Consequences

- Promising needs the server, so offline it fails. That is
  acceptable: a gift is not promised in a tunnel, and the alternative is
  records that two phones can both promise on.
- Two people can still promise the same wish at the same moment. The
  database has one row per wish, so the second is told so.
- The server reads the list's records (`changes`) to check ownership and to
  draw the page, as the feeds do. It is the one place besides the phones that
  understands a wish.
- Whoever runs the server can read the promises. The surprise is kept from the
  owner, not from the administrator, which is the same trust the family
  already places in the server for everything else.
- The owner can still guess: a wish that vanishes from the page for others,
  or a gift that arrives. The design keeps the names and the fact, not the
  guesses.
