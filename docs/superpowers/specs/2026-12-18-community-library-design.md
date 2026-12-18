# Community library (step 6a): design

## Why

Players should keep coming back because there is always something new to play. 6a lets them
share songs and courses and download what others shared. Step 6b (leaderboards, friends) builds
on the accounts and song identity defined here.

## Goals

- A separate Rust server program: accounts, a shared song and course catalogue, uploads,
  downloads, reports, admin hiding.
- In the game: a **Community** page in the shared header with **Songs** and **Courses** tabs,
  search, sort (newest / most downloaded), Download. Share buttons on songs and courses.
- Downloaded items appear in Library / Courses with a "community" badge.
- The game works exactly as today when no server is configured or the server is unreachable.

## Non-goals (6a)

Leaderboards, friends, comments, ratings, avatars, editing someone else's item, in-game
moderation UI, web front-end, federation between servers.

## Anti-goals

- **No personal data.** No email, real name, phone, IP logging beyond what the HTTP stack keeps
  in memory, no analytics. Accounts are a nickname plus a key.
- A server failure never blocks or slows play: every network call runs off the UI thread with a
  timeout.
- No silent uploads: nothing leaves the machine unless the player presses Share.

## Approach

Picked: **one self-hostable Rust server + a thin client module in the game**. Considered and
dropped:

- *Static file host (Git repo / S3 bucket) with an index file*: no accounts, no reports, no
  download counts, and 6b needs a real server anyway.
- *Peer-to-peer sharing*: no moderation, hard on mobile/NAT, nothing for 6b to build on.

## Identity

- On first visit to Community the game asks for a nickname (3–20 chars, letters, digits, `_`,
  `-`; unique, case-insensitive) and creates an **ed25519 key pair**. The public key is
  registered with the nickname; the private key stays in the game's config dir
  (`community_key`, file mode 0600 where the OS supports it).
- The **recovery code** is the 32-byte private seed shown as base32 in groups (e.g.
  `ABCD-EFGH-…`). Settings → Community has *Show recovery code* and *Restore from code*;
  restoring re-derives the public key and the server returns the matching nickname.
- Requests that change anything are signed: headers `X-Key` (public key), `X-Time` (unix secs),
  `X-Sig` = signature over `method \n path \n time \n sha256(body)`. Server rejects |time skew|
  > 300 s and replays of the same signature within that window.
- Reads (browse, search, download) need no account.

## Item identity

- **Song id** = lowercase hex SHA-256 of the MIDI file bytes as uploaded. The same file is the
  same song for everyone (6b leaderboards key on this). Uploading an existing hash returns the
  existing item instead of a duplicate.
- **Course id** = the course's own `id` field namespaced by uploader: `<nickname>/<course id>`.
  Re-sharing a course you own replaces it (new version number); others cannot overwrite it.

## Server

- Crate `community-server` (new workspace member, binary), plus crate `community-proto` with the
  request/response types shared by server and game (serde, no I/O).
- axum + tokio, rusqlite (bundled) for metadata, files stored on disk under
  `<data dir>/files/<sha256>`. One config file (TOML) or env vars: bind address, data dir,
  admin public keys, limits.
- Ships a Dockerfile and a README section; runs fine as a plain binary too.
- HTTP JSON API, versioned under `/v1`:
  - `POST /v1/accounts` {nickname} signed → account; `GET /v1/accounts/by-key/{pubkey}`
  - `GET /v1/songs?q=&sort=new|popular&page=` → list; `GET /v1/songs/{id}` → metadata;
    `GET /v1/songs/{id}/file` → MIDI (counts a download, at most once per key/IP-hash per day —
    the IP hash is salted and rotated daily, never stored raw)
  - `POST /v1/songs` signed, multipart (MIDI + title, artist, difficulty 1–5, tags) → item
  - same three for `/v1/courses` (file is the RON course)
  - `POST /v1/reports` signed {kind, id, reason ∈ copyright|broken|offensive|other, note ≤ 280}
  - `DELETE /v1/songs/{id}`, `/v1/courses/{id}` signed: owner removes their own item
- Admin is a CLI subcommand on the same binary (`community-server admin hide|unhide|ban|reports`)
  working directly on the database; no admin HTTP surface. Hidden items vanish from lists and
  downloads. A banned key cannot upload or report.
- Validation on upload: MIDI ≤ 2 MB and must parse with the game's `midi-file` crate; course ≤
  256 KB and must pass the game's course validation (move that validation where both can use it,
  or into `community-proto`); title/artist ≤ 80 chars; ≤ 8 tags of ≤ 24 chars.
- Limits (configurable): 20 uploads per key per day, 60 signed requests per key per minute,
  account creation 5 per IP-hash per day.
- Public instance by default design (reports, limits, hiding); a private instance is the same
  program with a different address.

## Game

- New module `neothesia/src/community/`: HTTP client (blocking `ureq` on a worker thread, results
  polled each frame through a channel), key storage, download into folders, local "community"
  marks.
- Setting **Community server address**, default empty → Community page shows "No community
  server set" with a field to enter one. No address is built in until a public instance exists.
- **Community page** (shared header, new `Route::Community`): tab Songs / Courses, search box,
  sort, paged list (title, artist or author, difficulty, downloads, uploader nickname), Download
  / Downloaded state, Report. Errors show inline ("Can't reach the server"), never a modal.
- Downloads go to `<config dir>/neothesia/community/songs/` (added to the library's scanned
  folders automatically) and `<config dir>/neothesia/courses/` (the existing user courses dir,
  file named `<nickname>__<course id>.ron`). A small local table records item id → file so the
  list shows Downloaded and the Library/Courses show the badge.
- **Share**: on a song's details page and on a course card. Opens a short form (title, artist,
  difficulty, tags) prefilled from the song; first share triggers the nickname step. Shows the
  result or the server's error text.
- Settings → Community: server address, nickname (read-only), show recovery code, restore from
  code, "forget this account on this computer".

## Courses that use song files (builder check)

A course lesson may use `NoteSource::SongFile { path, .. }`, a path on the uploader's disk. On
Share:

- Every referenced MIDI is uploaded as a song too (the Share form lists them: "This course uses
  2 songs; they will be shared too"). Songs already on the server are not re-sent.
- The uploaded RON replaces each `path` with a new source `NoteSource::CommunitySong { id,
  start_bar, end_bar }` (`id` = song sha256). No local path ever leaves the machine; the server
  rejects any course still containing `SongFile`.
- On download the game also downloads the referenced songs into the community songs folder, and
  the course loader resolves `CommunitySong` ids through the local item table.

*Decision (mine): this keeps song-based courses shareable and leaks no paths.*

## Shared code (builder check)

The course model (`model.rs`, notation parsing, validation) moves out of the `neothesia` binary
into a new library crate `course-model` that the game and the server both depend on. `neothesia`
re-exports it so existing imports keep working. MIDI validation on the server uses the existing
`midi-file` crate. `community-proto` holds only the API request/response types.

## Versions, ids, accounts (builder check)

- A downloaded course's internal `id` is rewritten to `community.<nickname>.<course id>`
  (nickname lower-cased), so it never collides with a local course and has its own progress.
- The list shows **Update** when the server's version is newer than the local one; updating
  replaces the file and keeps progress (same id). No automatic updates.
- "Forget this account on this computer" removes only the local key. Settings also has **Delete
  my account**: signed `DELETE /v1/accounts/me` removes the account and hides its items; the
  nickname becomes free again after 30 days.
- Nicknames are compared case-insensitively and stored lower-cased in ids and paths.
- Requests with no body (DELETE, signed GET) sign the SHA-256 of the empty string.

## Copyright and takedowns (user decision)

- **Share requires a checkbox**: "I have the right to share this" (unchecked by default; Share
  stays disabled until ticked). The server refuses uploads without `rights_confirmed: true` and
  stores the confirmation time with the item.
- **Takedown keeps the record.** Admin `community-server admin takedown <kind> <id> --reason
  copyright|offensive|other [--note ..]`: the item disappears from lists and downloads and its
  file is deleted from disk, but the item row stays (id/hash, title, uploader, upload and rights
  times, takedown reason, note, date). `admin hide/unhide` stays for reversible hiding.
- **Struck files cannot come back.** Uploading a song whose sha256 matches a taken-down song is
  refused with "This song was removed after a report and can't be shared again". A course is
  refused if it references a struck song. Same check for an identical course file (sha256 of the
  RON as uploaded).
- **Repeat uploaders** (my call, mirrors common legal practice): a key with 3 copyright takedowns
  is blocked from uploading automatically; admin can lift it (`admin unban`).
- **Contact for rights holders**: server config `takedown_contact` (text the operator chooses,
  e.g. an address); the game shows it at the bottom of the Community page with "Report a rights
  problem". Empty = not shown.
- `admin reports` lists open reports; `admin takedown` closes the reports for that item.

## Edge cases the builder must handle

- Server down / slow: 10 s timeout, page stays usable, retry button.
- Nickname taken: inline message, keep what was typed.
- Server returns an item the game cannot parse (bad MIDI/course): skip it, mark "broken", do not
  crash, offer Report.
- Two downloads of the same song under different names: one file (keyed by hash).
- Clock badly wrong: signed request fails with a clear "check your computer's clock" message.
- Uploading a song already on the server: show "Already shared by <nickname>" with a link to it.

## Left to the builder

Exact page layout within the existing visual style, pagination size, crate versions, database
schema details, how the worker thread is pooled, test doubles for the HTTP layer.

## Server address (user decision, 2026-12-18)

The address is not a setting. `--community-local` uses `http://localhost:8080` (development);
otherwise the address built in at compile time from `SONICTHESIA_COMMUNITY_URL`; a build without
it shows "Community isn't available in this build". Settings → Community shows only the account
(and a line when the local server is used).
