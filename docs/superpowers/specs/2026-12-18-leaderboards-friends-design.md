# Leaderboards and friends (step 6b): design

## Why

Give players a reason to replay a song: someone to beat. Global and friends' rankings per song,
plus following friends and seeing what they play. Builds on step 6a (accounts = nickname + ed25519
key, signed requests, community server, server address built into the game).

## Goals

- Per-song leaderboards keyed by the song fingerprint (sha256 of the MIDI file bytes, same as 6a
  song ids): **Everyone** and **Following**.
- Follow / unfollow players (one-way, no approval). Players tab to find players; small player
  profile; a feed of what followed players recently beat.
- Score screen tells the player their rank after a ranked run.

## Non-goals

Mutual friendship or requests, messaging, comments, lesson/course leaderboards, seasons or weekly
boards, server-side replay verification, blocking users (follows reveal nothing private).

## Anti-goals

- No personal data: only nickname, scores, level and streaks are shown. Scores carry no song
  title or file name from the player's disk.
- Never slow play: submissions and lookups run on the community worker thread; offline play
  queues the best score and sends it later.
- No dishonest rank: unranked runs are never submitted, and the score screen says why a run was
  not ranked.

## Approach

Picked: extend the 6a server and the game's community module (same accounts, signing, worker
thread). Considered and dropped: a separate leaderboard service (duplicates auth and storage);
peer-to-peer score exchange among friends (no global board, trivially forged).

## Ranked runs

A run is submitted only when all hold:
- a library song (not a lesson rung, not Free Play), played to the end, timed (not Learn mode);
- speed ≥ 100 %, Wait mode off;
- the player played every playable part (no hand or track left to the computer);
- at least one note hit (same rule as progression);
- the player has a community account, the build has a server, and **Share my scores** is on
  (Settings → Community, default on).

Otherwise the score screen shows "Not ranked: <reason>" (slowed down / Wait mode / one hand only /
Learn mode).

## What is submitted

`POST /v1/scores` (signed): `{ song_id, score, accuracy, stars, max_streak, notes_hit,
notes_total, duration_secs, played_at }`. No title, no path.

Server rules:
- Keeps only the best score per (player key, song); a lower score is accepted and ignored
  (response says `improved: false` and returns the current rank).
- Plausibility (rejects with `invalid_score`): `notes_hit ≤ notes_total`, `notes_total ≥ 1`,
  `accuracy` within 0.01 of `notes_hit / notes_total`, `stars` within the game's star range,
  `max_streak ≤ notes_hit`, `score ≤ max_score(notes_total)` where `max_score` is the game's
  scoring formula at maximum quality and multiplier (defined once in `community-proto` and used by
  both), `duration_secs > 0`, `played_at` not in the future (± 300 s).
- 30 score submissions per key per hour.
- Banned keys cannot submit. Deleted accounts' scores vanish from boards and feeds.
- Accepted risk: a modified client can still submit plausible fake scores; moderation removes them.

## Leaderboards

`GET /v1/scores/{song_id}?scope=all|following` → `{ top: [Entry; ≤10], me: Option<Entry>,
total_players }`, `Entry { rank, nickname, score, accuracy, stars, played_at }`.
- Rank = 1 + number of players with a strictly higher score (ties share a rank; ties ordered by
  earlier `played_at`).
- `scope=following` (signed request) ranks the caller and the players they follow.
- `me` is the caller's entry when the request is signed and they have a score.

## Follows and players

- `POST /v1/follows/{nickname}` / `DELETE /v1/follows/{nickname}` (signed); `GET /v1/follows`
  (signed) → nicknames followed. Max 500 follows per player. Following yourself is refused.
  Follows are stored by key, so a nickname released after deletion is not followed by mistake;
  follows of a deleted account are dropped.
- `GET /v1/players?q=` → up to 20 nicknames matching (case-insensitive prefix first, then
  contains), excluding deleted and banned accounts.
- `GET /v1/players/{nickname}` → `{ nickname, level, current_streak, best_streak, followers,
  following, best: [≤5 { song_id, song_title: Option<String>, score, rank }] }`. `song_title` is
  set only for songs shared on the community library; the game shows its own title if it has the
  same song, else "A song not on Community".
- Stats: `PUT /v1/players/me/stats` (signed) `{ level, current_streak, best_streak }`, sent by the
  game when it changes, at most once every 5 minutes.

## Feed

`GET /v1/feed` (signed) → up to 50 newest "new best" events from followed players in the last 14
days: `{ nickname, song_id, song_title: Option<String>, score, rank_at_time, played_at }`.
`rank_at_time` is the Everyone rank right after that score was stored.

## Moderation

Admin CLI additions: `admin scores-remove <nickname> [--song <id>]` (deletes the scores; the
player can submit again), `admin scores <nickname>` (list). `admin ban` already stops new
submissions and now also hides that player's scores from boards and feeds while banned.

## Game

- **Song fingerprint:** sha256 of the song's file bytes, computed off the UI thread and cached
  in the song library DB by (path, file size, modified time).
- **Pending scores:** a local table holding the best unsent score per song; sent when the worker
  is idle and the server answers; a successful send removes it.
- **Song details page:** a Leaderboard panel with tabs Everyone / Following: top 10 rows (rank,
  nickname, score, accuracy, stars), then a separator and the player's own row if not in the top
  10; "No scores yet — be the first"; "Sign in to Community to see rankings" when there is no
  account (Everyone still loads); nothing when the build has no server.
- **Score screen:** after a ranked run: "New best! #12 of 340 · #2 among people you follow", or
  "Your best stays #12 of 340", or "Not ranked: <reason>", or "Ranking will be sent when the
  server is reachable".
- **Community page:** third tab **Players**: search box, results with Follow/Unfollow, click to
  open the player profile (level, streaks, followers/following, best songs with ranks).
- **Profile page:** "Following" (list, click to open the player) and "Recent from people you
  follow" (feed).
- **Settings → Community:** "Share my scores" toggle (default on). Turning it off stops
  submissions; it does not delete scores already on the server (an admin can).

## Settled after the builder check (my calls)

- **"Every part"** = the run's hand selection is Both. `notes_total` / `notes_hit` / `accuracy`
  come from the run record the coach already keeps (expected notes of interactive tracks only),
  not from the live score's song-wide note count.
- **Ranked condition in code terms:** the run is timed (`run_timed`, so no speed change, resume,
  Learn or Wait) and `speed ≥ 0.999`. Faster than 100 % ranks on the same board.
- **Played to the end** = the score-screen path only. Early exits and resumed runs are not ranked.
- **`max_score(n)` is a loose bound**: `50 × 8 × n` (Perfect points × top multiplier). Loose on
  purpose so a future scoring tweak never rejects honest runs.
- The fingerprint is the same sha256 as 6a song ids; it is a new cached column (with migration)
  in the song library DB.
- Level and streaks come from the progression engine's profile snapshot.
- The server address stays as built in 6a (built into the binary, `--community-local` for dev).

## Edge cases the builder must handle

- Song file changed on disk: new fingerprint → new board; the old best stays on the old board.
- Offline run then reconnect: only the best pending score per song is sent.
- Followed player deletes their account: they disappear from Following and the feed.
- Two players with the same score: same rank, earlier one listed first.
- Server reachable but song never played by anyone: empty board message.

## Left to the builder

Exact layout within the existing style, table schemas, pagination of player search, cache
lifetimes for boards (suggest refresh on page open), how the worker schedules pending sends.
