# 5. Calendars are shared by secret read-only links

Status: accepted

## Context

The family's events and birthdays live in the app, but people also keep
other calendars: the one on a laptop, a work calendar, the one the school
shows. They want the family's dates there, and nobody wants to sign in to a
second place to see them. The usual answers are an `.ics` link and CalDAV.

Repeating events are the hard part. Every calendar program has its own idea
of `RRULE`, of time zones (`VTIMEZONE` is where most of them disagree) and of
what an edited single occurrence is (`RECURRENCE-ID`, `EXDATE`). What the
family's app means by "every second Tuesday at 18:00 Berlin time, except on
the 14th" must come out the same in all of them, and it must come out the
same as it does on the phone.

## Decision

- A feed is a link, `https://<server>/v1/feeds/lff_<token>.ics`, to one
  space's calendar as a read-only file. The token is 32 random bytes; the
  server keeps its SHA-256 digest only, and the link is shown once, in the
  answer that makes the feed. A lost link is replaced by a new feed.
- Anything that repeats is written out as single entries, from 31 days ago to
  400 days ahead, one `UID` per occurrence (the record's id, the series day,
  `@lafamilia`). The file has no `RRULE`, no `EXDATE`, no `VTIMEZONE`:
  all-day entries are dates, timed entries are UTC instants. The rules for
  repeating, skipping and zones are `lafamilia-model`'s, the same code the
  phones use, so the file shows what the app shows.
- A feed may be limited to what concerns one member (everybody's birthdays
  stay), and may include tasks. A person has at most 20 feeds per space.
- Whoever has the link reads the calendar, so the link is only as good as its
  creator's standing. Guests and children cannot make feeds, and a feed stops
  working when its creator leaves the household or becomes a guest or a
  child. Members end their own feeds, a household's admin any of them.
- Every link that does not work (unknown, ended, creator gone) gets the same
  404, without a cache. A working link answers `private, max-age=900` and
  `Referrer-Policy: no-referrer`. The server never logs a request's address.

## Consequences

- Calendar apps poll, so a change shows after their refresh interval (we ask
  for an hour; many ignore it). Nothing is pushed.
- The calendar apps cannot change anything. A date is changed in the app.
- A link that leaks shows the calendar until somebody ends the feed. That is
  the price of needing no sign-in, and why feeds are listed, named, counted
  and ended in the app.
- Occurrences beyond 400 days ahead are not in the file. A calendar that
  looks further ahead looks at the app.
- Expanding means a long daily series is a few hundred entries. That is the
  smaller evil against what `RRULE` brings.

## Why not CalDAV now

CalDAV would let other programs write, and it syncs by the protocol instead
of by polling. It would also need what this file avoids: a second place that
decides what an edit means. A CalDAV client sends whole `VEVENT`s with their
own `RRULE`, `VTIMEZONE` and `EXDATE`; to accept them the server would have
to translate each into the family's records and back without loss, and
"without loss" does not exist between two different models of repeating
things. Every calendar program is also a slightly different client, with
authentication (per-app passwords, since there are no local passwords here,
see ADR 3) that the apps and the sign-in flow do not otherwise need.

Read-only links give the people who asked what they asked for, with a
smaller surface. CalDAV can be added later as another way to read the same
records, with the feed file as its first test of what the model can say; this
decision does not stand in its way.
