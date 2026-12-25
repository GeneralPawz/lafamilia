# 11. No health area writes down what another area says

Status: accepted

## Context

The migraine diary sits beside the illness diary, which can hold the same
painkillers, and beside the cycle diary, whose days some people connect to
their attacks. Each area is a vault with its own readers (ADR 8): a partner,
a doctor or a guardian can be shared Migraine and nothing else. A figure that
reads across two areas would show different numbers to different people, and
a name copied from one area into another would tell every reader of the
second what only the readers of the first were meant to know.

## Decision

- **Every figure of an area comes from that area alone.** The days with
  painkillers, the headache days and the effect of a medicine are counted
  from the migraine vault, for the person and for whoever reads it, in the
  app and on paper. A medicine noted as needed in the illness diary is not
  counted unless it was also noted here.
- **A cycle day is computed when it is read and never written down.** The
  migraine vault holds no cycle day, no period date and no trigger called
  period: a tick is visible to everybody who reads the diary, and a cycle day
  must only be seen by somebody who holds the cycle vault themself. The one
  function that shows it (`migraine_cycle_days`) opens that vault, never the
  forecast, returns nothing for everybody else, and writes nothing. It shows
  a number and no window, no "near the period" and no label.
- **Taking over a medicine is a choice, made at that moment.** The illness
  diary's medicines are offered as suggestions to somebody who holds both
  diaries, with the sentence that everybody who reads Migraine will then see
  the name. Nothing is copied by itself.

## Consequences

- A person who uses both diaries sees fewer medicine days in Migraine than
  they took; the page says that only what stands in this diary is counted.
  The alternative, joining the two, would make the paper depend on who
  prints it.
- Somebody who is shared both Migraine and the whole cycle diary can see the
  cycle day beside an attack. The page therefore does not say "only you see
  this".
- A new area that wants to show something of another does it the same way:
  from the viewer's own keys, computed when read, not stored.
