# Roles in a household

A person has one role in each household they belong to. The server reads the
role on every request, so a change counts at once: the next sync, the next
link a calendar app fetches. (The phone shows the new role after it refreshes
its households.) What each role may do, as the server enforces it
(`crates/server/src/family.rs`, `feeds.rs`, `wishes.rs`):

| | admin | adult | teen | child | guest |
|---|---|---|---|---|---|
| Read the household's shared space | yes | yes | yes | yes | yes |
| Write the shared space | yes | yes | yes | yes | no |
| Use their own personal space | yes | yes | yes | yes | yes |
| Make calendar links and wishlist links (not the links of a wishlist they own) | yes | yes | yes | no | no |
| End their own links | yes | yes | yes | no | no |
| See and end everybody's links | yes | no | no | no | no |
| Rename the household | yes | no | no | no | no |
| Invite (make an invitation) | yes | no | no | no | no |
| See and withdraw open invitations | yes | no | no | no | no |
| Change a member's role | yes | no | no | no | no |
| Remove another member | yes | no | no | no | no |
| Leave | yes* | yes | yes | yes | yes |

\* The last admin cannot demote or remove themself, or leave, while other
members are there (`409 last_admin`): promote somebody first. When the very
last member leaves, the household and its spaces are deleted.

Founding a household is not a role: only the server's administrator does it
(`instance_admin`, see `/v1/me`).

A link made by somebody who is no longer allowed to make one (a changed role,
or gone from the household) stops working; it works again only if they are
allowed again. Removing a member deletes the links they made in the household
for good.

An invitation counts only while the member who made it is an admin of the
household. If they are demoted, their open invitations are no longer listed
and the codes are refused like unknown ones.

## Leaving and being removed

- The member's personal space of that household is deleted. What they wrote
  into the shared space stays.
- Their calendar links, wishlist links and unused invitations for this
  household are deleted.
- Their devices hear a `household` event (ADR 0007); the next sync finds the
  space gone. The core then drops what it holds of the household's spaces:
  records, unsent edits and cursors. An answer that could not be fetched
  (offline) removes nothing.

## What this cannot do

Taking the data off a phone is the app's doing, on a phone that is online. It
cannot reach a copy that was made before: a calendar app that already fetched
a feed, a backup of the phone, a screenshot, a note somebody wrote down, or a
phone that stays offline (it keeps what it has until it next reaches the
server). Removing a member stops what they can still ask the server for; it
does not make them forget.
