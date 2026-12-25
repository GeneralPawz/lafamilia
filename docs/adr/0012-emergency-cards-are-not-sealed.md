# 12. Emergency cards are not sealed

Status: accepted

## Context

Everything about health is sealed, so that whoever runs the server sees only
ciphertext (ADR 8). An emergency card (blood group, allergies, conditions,
medication, whom to call) has to open for any member of the family at the
worst moment: also for one who never set up health, whose key just changed,
or who has no network. A card that fails to open is worse than one that the
administrator can read.

## Decision

- **A card is an ordinary record of the household**, one per person, with an
  id made from the person's, so that two phones cannot make two.
- **It is off until somebody switches it on** by writing it. The page where
  they do says that everybody in the household and whoever runs the server
  can read it. Nothing is taken over from the health vaults.
- **A card is its person's own.** The grown-ups of the household keep the
  cards of children and of members without a phone. The apps' core enforces
  this; the server does not know who may write which record, as for every
  other record of the household.
- **The server keeps only what a card says now.** For other records it keeps
  every operation. Of a card, an earlier value goes when a later one
  arrives, and all of it goes when the card is switched off or its person
  leaves the household. Records whose id starts with `emergency-` are
  treated so, take only the fields of a card, and only for somebody who is in
  the household. A wish list cannot have such an id, because who may see its
  promises depends on its history.
- **The lock screen is a second choice**, made on the person's own phone and
  for their own card only.

## Consequences

- The card is the one exception to "the administrator sees only ciphertext".
- Backups made while a card was on still hold it, and so does a phone that
  has not synchronised since.
- Changes that lose against a later one are answered as taken and not
  stored; the merge of the rest is the same.
