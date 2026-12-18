# Community server

Self-hostable server for sharing songs (MIDI) and courses with the Neothesia community page.
It stores metadata in SQLite and files on disk. No email, names or raw IP addresses are stored
or logged; the IP is only used as a salted hash, with a salt that is random per day and kept in
memory.

## Run

From the repository root:

```sh
cargo run --release -p community-server -- --config community.toml serve
```

or with Docker (build from the repository root):

```sh
docker build -f community-server/Dockerfile -t community-server .
docker run -p 8080:8080 -v community-data:/data community-server
```

Put it behind a reverse proxy that terminates TLS, and set `real_ip_header` so account and
download limits see the player and not the proxy. Set it only when a proxy you control is in front:
with `x-forwarded-for` the server uses the rightmost entry, the one your proxy appended (proxies
add the peer address to whatever the client sent, so earlier entries are client-chosen). With two
chained proxies, use a header the last proxy overwrites, such as `x-real-ip`. Without a proxy,
leave it unset: otherwise any client can choose its own address.

## Configuration

A TOML file (`--config`, default `community.toml`; a missing file means defaults). See
`community.example.toml`. These environment variables override it:

- `COMMUNITY_BIND` address to listen on, for example `0.0.0.0:8080`
- `COMMUNITY_DATA_DIR` where `community.db` and `files/` live
- `COMMUNITY_TAKEDOWN_CONTACT` text shown to rights holders (`GET /v1/info`)

`[limits]` holds the size and rate limits (MIDI 2 MB, course 256 KB, 20 uploads per key per day,
60 signed requests per key per minute, 5 accounts per address per day, 3 copyright takedowns
block uploads, 20 reports per account per day). Only a created account counts against the
per-address account limit, so mistyped or taken nicknames do not use it up. Reports (and uploads)
need an existing, non-banned account. The download counter counts each address once per day. The
upload and account counters and the replay cache are in memory and reset on restart. A generated
lesson may expand to at most 4000 notes.

## Admin commands

They work on the same data dir as the server and can run while it is up
(in Docker: `docker exec <container> community-server admin ...`).

```sh
community-server admin reports                      # open reports
community-server admin hide song <id>               # reversible
community-server admin unhide song <id>
community-server admin takedown song <id> --reason copyright --note "claim 123"
community-server admin takedown course alice/scales --reason offensive
community-server admin ban <nickname>
community-server admin unban <nickname>            # also lifts an upload block
```

`takedown` keeps the record (id, hash, title, uploader, times, reason, note) but deletes the file
and closes the item's reports. The file's hash is struck, so the same file is refused when
uploaded again, alone or inside a course. A third copyright takedown for one uploader blocks
their uploads.

## API

Everything is under `/v1`. Writes are signed (headers `X-Key`, `X-Time`, `X-Sig`; see the
`community-proto` crate). Errors are `{ "code": ..., "message": ... }`.

## Pointing the game at a server

The game has no address setting.

- Development: start this server, then run the game with `--community-local`
  (`cargo run --release -- --community-local`); it uses `http://localhost:8080`.
- Release: build the game with the address built in:
  `SONICTHESIA_COMMUNITY_URL=https://community.example.org cargo build --release`.
  A build without it has no community features.
