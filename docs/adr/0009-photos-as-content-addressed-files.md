# 9. Photos are content-addressed files next to the database

Status: accepted

## Context

Recipes, notes, inventory things, task completions (as proof) and documents
can carry pictures. A picture is large next to a record (the apps scale it
down to a few hundred kilobytes, and the server takes at most 8 MB), it never
changes once taken, and a household has a few thousand of them at the most.

## Decision

- A photo is an immutable blob, named by the lowercase hex SHA-256 of its
  bytes, and belongs to one space. Only JPEG, PNG and WebP are photos, and
  they are recognised by their first bytes, never by what a client says.
- A record mentions a photo by its name in a field `photo` (one name, or
  empty) or `photos` (a list). The photo is not part of the record's
  operations: the operations stay small, and a phone fetches a picture only
  when it shows it.
- The server keeps the bytes as files, `<data>/blobs/<space>/<aa>/<hash>`,
  written to a temporary file, flushed and renamed, so a reader sees all of
  a photo or none. A row in the database (space, hash, size, type, who,
  when) is what the household's quota adds up (`blob_quota_mb`, 2048 by
  default; a full household gets `507 quota`) and what the clean-up walks.
  The files are readable by the server's user only.
- `PUT /v1/spaces/{space}/blobs/{hash}` streams the body to disk and refuses
  it as soon as it is over 8 MB, has the wrong first bytes or does not hash
  to its name. Storing what is there is a no-op. Members who may edit
  store; guests read. `GET` and `HEAD` answer members, with the image's own
  type, `Content-Disposition: inline`, `X-Content-Type-Options: nosniff`, a
  year-long private immutable cache and the hash as ETag, and with no
  header that would let a browser run it.
- A photo that no live record of its space mentions for 30 days is deleted
  by the hourly clean-up; one that is mentioned again before that stays. The
  30 days start with the first clean-up that finds it unmentioned, so a
  photo uploaded before the operation that mentions it is not at risk.
  Removing a household or a space removes its photos.
- A phone stores a photo under its app folder by hash and queues the
  upload. `sync` uploads the queue before the operations that may mention
  the photos, so nobody sees a record whose photo is missing; the queue
  survives restarts, and a photo the server refuses for good is given up and
  counted as rejected. A phone keeps at most 500 MB of photos it has
  uploaded or fetched, dropping the least recently used; what is not
  uploaded yet is never dropped. Leaving a space or signing out deletes the
  phone's copies.

## Why not in SQLite

The database holds records that every sync reads and writes, and one
connection serves all queries. Megabytes of bytes in it would make every
backup, every vacuum and every page cache pay for pictures that are read
one at a time. Files are streamed from and to the disk without being held
in memory by the query thread, can be inspected, copied and restored with
ordinary tools, and a content-addressed name makes the copy of a file
checkable on its own.

## Why not end-to-end encrypted

Health data is encrypted on the phone because the server and its
administrator must not see it (ADR 4). A recipe's picture, the shelf with
the flour, a proof of a tidied room or a scan of a document is no health
record, and the server already holds the records that name and describe it.
Encrypting photos would not hide what they belong to, but would cost the
server the ability to check what it stores, to give a guest or a second
phone a picture without key exchange, and to collect what is no longer
used. A health record that carries a picture belongs in its vault, sealed
with the vault's key, and never in a space's blobs.

## Consequences

- The data folder is no longer the database alone: a backup takes the
  folder, and a restore of the database without the files leaves rows with
  no file (a photo that answers 404 until its phone uploads it again).
- Two spaces that hold the same picture hold two copies; nothing is shared
  across spaces, so nothing one household does can reveal that another
  holds a picture.
- A phone that is offline for long may have a photo deleted under it only
  if no record has mentioned it for 30 days; a record it still shows
  mentions it.
