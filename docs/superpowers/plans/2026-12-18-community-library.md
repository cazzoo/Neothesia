# Community Library (step 6a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A self-hostable Rust community server plus a game-side Community page to share, browse and download songs and courses, with signed nickname accounts and copyright takedowns.

**Architecture:** Three new crates: `course-model` (course model and validation moved out of the game so the server can validate), `community-proto` (API types, signing, ids, recovery codes; no I/O), `community-server` (axum + SQLite + files dir, admin CLI). The game gets `neothesia/src/community/` (blocking `ureq` client on a worker thread, key store, local item table, downloads) and two UI surfaces (Community page, Settings → Community).

**Tech Stack:** Rust 2024; axum 0.8, tokio, rusqlite 0.30 (bundled, same as game), ed25519-dalek 2, sha2, data-encoding (base32), clap 4, toml, ureq 3 (game), tower (server tests).

**Spec:** `docs/superpowers/specs/2026-12-18-community-library-design.md`

## Global Constraints

- No personal data anywhere: no email, no names, no raw IP stored or logged. IP only as `sha256(daily_salt ‖ ip)`, salt random per UTC day, in memory only.
- Never block the game UI: every network call off the UI thread, 10 s timeout.
- Nothing is uploaded unless the player presses Share **and** ticks "I have the right to share this".
- Nickname: 3–20 chars `[A-Za-z0-9_-]`, unique case-insensitively, stored lower-cased.
- Song id = lowercase hex sha256 of the MIDI bytes. Course server id = `<nickname>/<course id>`.
- Signature headers `X-Key` (hex public key), `X-Time` (unix secs), `X-Sig` (hex) over `METHOD\nPATH\nTIME\nhex(sha256(body))`; empty body → sha256 of "". Reject |skew| > 300 s and a signature reused within 300 s.
- Limits (config defaults): MIDI ≤ 2 MB, course ≤ 256 KB, title/artist ≤ 80 chars, ≤ 8 tags ≤ 24 chars, 20 uploads/key/day, 60 signed requests/key/min, 5 accounts/IP-hash/day, 3 copyright takedowns → upload block.
- Page size 20. API under `/v1`. JSON errors `{ "code": ApiErrorCode, "message": String }`.
- `cargo test --workspace` green; neothesia clippy warnings must not rise above the count measured before Task 1 (record it in the Task 1 report).
- Commits end with the session's Co-Authored-By / Claude-Session lines; no model names in code or commits.

## Review Focus

1. **Server unreachable or slow:** the Community page shows "Can't reach the server" with Retry, and the rest of the game is unaffected. Task 6 tests the client against a closed port and gets `ClientError::Unreachable` within the timeout.
2. **A course whose lessons use local song files is shared:** no local path reaches the server. Task 7 asserts the uploaded RON has no `SongFile` and contains `CommunitySong` ids. The server also rejects `SongFile` (Task 4).
3. **A struck song is re-uploaded, alone or inside a course:** it's refused with `struck`. Covered by Task 4 tests.
4. **A downloaded course has the same ids as one of the player's own courses:** both load, and their progress stays separate. Task 6 rewrites the ids, and a test loads both.
5. **The computer's clock is wrong, or a request is replayed:** a clear `clock_skew` or `replay` error. Task 3 tests both. Task 8 maps `clock_skew` to "Check your computer's clock".

---

### Task 1: Extract `course-model` crate

**Files:**
- Create: `course-model/Cargo.toml`, `course-model/src/lib.rs`; move `neothesia/src/course/{model,notation,generate,smf}.rs` → `course-model/src/`
- Modify: workspace `Cargo.toml` (member + `course-model = { path = ... }`), `neothesia/Cargo.toml`, `neothesia/src/course/mod.rs`, `neothesia/src/course/loader.rs`

**Interfaces:**
- Produces:
  - `course_model::{model, notation, generate, smf}`, with the same public items as before.
  - New variant `NoteSource::CommunitySong { id: String, start_bar: u32, end_bar: u32 }`. Its field types match `SongFile`'s bar fields.
  - `course_model::parse_course(text: &str) -> Result<Course, String>`, moved from the loader together with `check_notes`. It skips the note check for both `SongFile` and `CommunitySong`.
  - `generate::lesson_notes_with(lesson: &Lesson, resolve: &dyn Fn(&str) -> Option<PathBuf>) -> Result<Vec<LessonNote>, String>`. `CommunitySong` resolves `id` to a path, then behaves like `SongFile`. If unresolved, it returns `Err("song <id> is not downloaded")`.
  - `lesson_notes(lesson)` becomes `lesson_notes_with(lesson, &|_| None)`.
  - `neothesia::course` re-exports the moved modules (`pub use course_model::{model, notation, generate, smf};`) so other imports don't change.

- [ ] Step 1: Record the baseline, `cargo clippy -p neothesia 2>&1 | grep -c '^warning'`. Then move the files. The moved unit tests move with them.
- [ ] Step 2: Add the failing tests in `course-model`:
  - `community_song_resolves_through_resolver`: write a temporary MIDI, resolve `"abc"` to it, and get the same notes as `SongFile` with the same bars.
  - `community_song_unresolved_is_error`
  - `parse_course_accepts_community_song_without_file`
- [ ] Step 3: Implement. In the game's `course/loader.rs`, keep `load_courses` and the path helpers, and call `course_model::parse_course`.
- [ ] Step 4: Run `cargo test --workspace`. Expect it green.
- [ ] Step 5: Commit with "refactor: course model in its own crate; CommunitySong source".

### Task 2: `community-proto` crate

**Files:** Create `community-proto/{Cargo.toml,src/lib.rs,src/api.rs,src/auth.rs,src/ids.rs}`; add to the workspace.

**Interfaces (Produces):**
- `ids.rs`
  - `song_id(bytes: &[u8]) -> String` returns sha256 as lowercase hex.
  - `validate_nickname(s: &str) -> Result<String /*lower-cased*/, ApiErrorCode>`
  - `course_server_id(nick: &str, course_id: &str) -> String`
  - `local_course_prefix(nick: &str, course_id: &str) -> String` returns `community.<nick>.<course id>`.
- `auth.rs`
  - `Identity` wraps `ed25519_dalek::SigningKey`. It has:
    - `Identity::generate()`
    - `Identity::from_recovery_code(&str) -> Result<Identity, String>`
    - `recovery_code(&self) -> String`: base32 with no padding, grouped by 4 with `-`, case-insensitive on input
    - `public_hex(&self) -> String`
    - `sign_request(&self, method, path, time: i64, body: &[u8]) -> SignedHeaders { key, time, sig }`
  - `verify_request(key_hex, time, sig_hex, method, path, body) -> Result<(), ApiErrorCode>`
  - `canonical(method, path, time, body) -> String`
- `api.rs` holds the serde types:
  - `ApiErrorCode` enum, serialised in snake_case. Its variants are:
    - `NicknameTaken`, `NicknameInvalid`
    - `BadSignature`, `ClockSkew`, `Replay`
    - `RateLimited`, `Banned`, `UploadBlocked`
    - `Struck`, `AlreadyShared`, `RightsRequired`
    - `InvalidFile`, `TooLarge`
    - `NotFound`, `NotOwner`, `Unknown`
  - `ApiError { code, message, existing: Option<ItemSummary> }`. `existing` is set for `AlreadyShared`.
  - `ItemKind { Song, Course }`
  - `ItemSummary { kind, id, title, subtitle /*artist or course description*/, difficulty: u8, tags: Vec<String>, uploader: String, downloads: u64, uploaded_at: i64, version: u32 }`
  - `ListQuery { q: Option<String>, sort: Sort /*New|Popular*/, page: u32 }`
  - `ListPage { items: Vec<ItemSummary>, page: u32, has_more: bool }`
  - `CreateAccount { nickname }` and `Account { nickname, public_key }`
  - `ShareMeta { title, subtitle, difficulty, tags, rights_confirmed: bool }`. It is sent as the multipart `meta` part, as JSON. The file goes in the `file` part.
  - `Report { kind, id, reason: ReportReason /*Copyright|Broken|Offensive|Other*/, note: Option<String> }`
  - `ServerInfo { takedown_contact: Option<String> }` is returned by `GET /v1/info`.
- Tests:
  - `recovery_code_round_trips`, including lower-case and hyphen-free input.
  - `signature_verifies_and_rejects_tampered_body`
  - `empty_body_signs_sha_of_empty`
  - `nickname_rules`: `"ab"` is invalid, `"Ab_c-1"` gives `"ab_c-1"`, `"a b c"` is invalid, and 21 chars is invalid.
  - `song_id_is_hex_sha256`, using a known vector for `b"abc"`.
- Commit: "feat: community protocol types, ids and request signing".

### Task 3: Server foundation: storage, config, auth, limits

**Files:** Create `community-server/{Cargo.toml,src/main.rs,src/lib.rs,src/config.rs,src/db.rs,src/auth.rs,src/limits.rs,src/error.rs,src/routes/accounts.rs}`

**Interfaces (Produces):**
- `Config { bind: SocketAddr, data_dir: PathBuf, admin_keys: Vec<String>, takedown_contact: Option<String>, limits: Limits }`
  - Loaded from the TOML file given with `--config` (default `community.toml`).
  - `COMMUNITY_BIND`, `COMMUNITY_DATA_DIR` and `COMMUNITY_TAKEDOWN_CONTACT` override it.
  - `Limits` holds the Global Constraints values as defaults.
- `pub fn app(state: AppState) -> axum::Router`. `AppState` holds `Arc<Mutex<Connection>>`, the config, and the replay and rate caches. `pub async fn serve(config)`.
- Tables in `db.rs`, schema v1, with idempotent creation:
  - `accounts(public_key PK, nickname UNIQUE, created_at, deleted_at NULL, banned INT, upload_blocked INT)`
  - `items(kind, id, PK(kind,id), title, subtitle, difficulty, tags_json, uploader_key, file_sha, version, downloads, uploaded_at, rights_confirmed_at, hidden INT, taken_down_at NULL, takedown_reason NULL, takedown_note NULL)`
  - `course_songs(course_id, song_id)`
  - `reports(id PK, kind, item_id, reason, note, reporter_key, created_at, closed_at NULL)`
  - `download_marks(kind, item_id, who, day, PK all)`
  - `struck(file_sha PK, kind, taken_down_at)`
  - Files live at `<data_dir>/files/<sha>`.
- The auth extractor `Signed { key: String, body: Bytes }` checks the signature, skew and replay, and the key isn't banned for writes. Per-key and per-IP-hash windows live in `limits.rs`.
- `POST /v1/accounts` is signed. It creates or returns the account for the key. A deleted account's nickname is reserved for 30 days.
- `GET /v1/accounts/by-key/{key}`
- `DELETE /v1/accounts/me` is signed. It sets `deleted_at` and hides the account's items.
- `GET /v1/info`
- Tests use `tower::ServiceExt::oneshot` on `app()` with a temporary data dir. Write them first:
  - `create_account_then_lookup`
  - `nickname_taken_case_insensitive`
  - `stale_time_is_clock_skew`
  - `replayed_signature_rejected`
  - `deleted_nickname_reserved_30_days`, using an injectable clock `AppState.now: Arc<dyn Fn() -> i64>`
  - `account_creation_rate_limited_per_ip`
- Commit: "feat: community server foundation (accounts, signing, limits)".

### Task 4: Server items: share, list, download, delete, reports

**Files:** `community-server/src/routes/{items.rs,reports.rs}`, `src/validate.rs`

**Interfaces:**
- Consumes `course_model::parse_course`, `midi_file` (MIDI parse check), and `community_proto::*`.
- Produces the endpoints:
  - `GET /v1/{songs|courses}?q&sort&page`
    - Not hidden, not taken down, uploader not deleted.
    - `q` is a case-insensitive LIKE over title, subtitle, tags and uploader.
    - `new` sorts by `uploaded_at` desc; `popular` sorts by downloads desc, then `uploaded_at` desc.
  - `GET /v1/{kind}/{id}`. Course ids hold a `/`, so the path is `/v1/courses/{nick}/{course}`.
  - `GET .../file`: +1 download at most once per (item, who, day). `who` is the `X-Key` header if present, else the IP hash.
  - `POST /v1/{kind}` is signed multipart. It checks in this order:
    1. banned or upload-blocked
    2. `rights_confirmed`, else `RightsRequired`
    3. size
    4. parse: MIDI via midi-file. A course goes through `parse_course`; any `SongFile` gives `InvalidFile`; every `CommunitySong` id must exist and not be taken down, else `NotFound` or `Struck`.
    5. sha in `struck`, which gives `Struck`
    6. a song with the same sha already present gives `AlreadyShared` with `existing`
    7. for a course, an id owned by another key gives `NotOwner`; one owned by you gives replace and `version += 1`
    8. the daily upload limit
  - `DELETE /v1/{kind}/{id}` is signed, for the owner only.
  - `POST /v1/reports` is signed.
- Tests:
  - `share_song_requires_rights`
  - `same_midi_twice_returns_already_shared`
  - `list_search_and_sort`
  - `download_counted_once_per_day`
  - `course_with_song_file_rejected`
  - `course_referencing_struck_song_rejected`
  - `struck_song_reupload_refused`, which inserts into `struck` directly
  - `reshare_course_bumps_version`
  - `other_user_cannot_overwrite_course`
  - `owner_delete_hides`
  - `report_saved`
- Commit: "feat: community server sharing, browsing and downloads".

### Task 5: Server admin CLI, takedowns, packaging

**Files:** `community-server/src/admin.rs`, `src/main.rs` (clap subcommands `serve` (default) and `admin …`), `community-server/Dockerfile`, `community-server/README.md`, `community-server/community.example.toml`

**Interfaces (Produces):**
- `admin reports`: list the open reports.
- `admin hide|unhide <kind> <id>`
- `admin takedown <kind> <id> --reason copyright|offensive|other [--note]`. It:
  - sets the `taken_down_*` fields;
  - deletes the file from disk unless another live item uses the same sha;
  - inserts into `struck`;
  - closes that item's reports;
  - when the reason is copyright and the uploader now has 3 or more copyright takedowns, sets `upload_blocked`.
- `admin ban|unban <nickname>`. `unban` also clears `upload_blocked`.
- Each command is a `pub fn` on `&Connection` so tests call it without a subprocess.
- Tests:
  - `takedown_keeps_record_and_removes_file`
  - `takedown_blocks_reupload`
  - `third_copyright_takedown_blocks_uploads`
  - `unban_lifts_block`
- The Dockerfile is multi-stage on a Rust slim image, with `/data` as a volume. The README covers running, config, and the admin commands.
- Commit: "feat: community admin commands, takedowns, packaging".

### Task 6: Game client, key store, downloads

**Files:** Create `neothesia/src/community/{mod.rs,client.rs,keystore.rs,local.rs,download.rs}`. Modify `neothesia-core/src/config/model.rs` (`community_server: Option<String>`, getter and setter), `neothesia/src/context.rs` (`community: CommunityState`, and the community songs dir added to the scanned folders), and `neothesia/src/scene/courses/mod.rs` (resolver).

**Interfaces (Produces):**
- `keystore.rs`:
  - `key_path() -> Option<PathBuf>` returns `<config dir>/neothesia/community_key`.
  - `load() -> Option<Identity>` and `save(&Identity) -> io::Result<()>`. Use mode 0600 on unix.
  - `forget() -> io::Result<()>`
- `client.rs`:
  - `Client::new(base: String, identity: Option<Identity>)`. Blocking ureq calls with a 10 s timeout. Its methods:
    - `info()`
    - `create_account(nick)`
    - `account_for_key()`
    - `delete_account()`
    - `list(kind, &ListQuery)`
    - `download(kind, id) -> Vec<u8>`
    - `share(kind, file: Vec<u8>, &ShareMeta)`
    - `report(&Report)`
  - It returns `ClientError { Unreachable, Api(ApiError), BadResponse(String) }`.
- `mod.rs`:
  - `CommunityState` runs a worker thread with `Request` and `Response` enums over mpsc channels. It has:
    - `submit(Request)`
    - `poll() -> Vec<Response>`, called each frame by the scenes
    - `busy() -> bool`
  - The UI thread never calls the client directly.
- `local.rs`:
  - A table `community_items(kind, server_id, version, file_name, PK(kind, server_id))` in the song-library DB, added through the existing migration mechanism as the next schema version.
  - `mark_downloaded`, `version_of`, `is_community_file(path) -> bool`, `song_path(id) -> Option<PathBuf>`
- `download.rs`:
  - `community_songs_dir() -> Option<PathBuf>` returns `<config dir>/neothesia/community/songs`.
  - `install_song(bytes) -> PathBuf` writes `<sha>.mid`, so a second download reuses the file.
  - `install_course(nick, ron_text) -> Result<PathBuf, String>`:
    1. parse;
    2. prefix the course, unit and lesson ids with `local_course_prefix`;
    3. write `<config dir>/neothesia/courses/<nick>__<course id>.ron`, re-serialised with `ron::ser::to_string_pretty`.
  - Downloading a course first downloads any of its `CommunitySong` ids that are missing.
- Course loading passes a resolver backed by `local::song_path` to `lesson_notes_with`, wherever the game builds lesson notes.
- Tests: an in-process server via a `community-server` dev-dependency on `127.0.0.1:0`, with a tokio runtime on a background thread.
  - `client_round_trip_share_list_download`
  - `unreachable_server_is_error_fast`: a closed port fails in under 11 s.
  - `downloaded_course_ids_do_not_clash`: a local course and a downloaded one with the same ids both load.
  - `reinstall_same_song_is_one_file`
  - `keystore_round_trip`, in a temporary dir. Add `key_path_in(dir)` for tests.
- Commit: "feat: game community client, key store and downloads".

### Task 7: Share flow (logic)

**Files:** Create `neothesia/src/community/share.rs`

**Interfaces (Produces):**
- `prepare_song_share(path: &Path) -> Result<(Vec<u8>, ShareMeta), String>`. It prefills the title from the file stem and leaves `rights_confirmed` false.
- `prepare_course_share(course: &Course, source_text: &str) -> Result<CourseShare, String>`.
  - `CourseShare { songs: Vec<(PathBuf, String /*id*/)>, ron: String }`
  - Each `SongFile` path is read and hashed, then the source is replaced by `CommunitySong`.
  - The output RON never contains a filesystem path.
- `run_share(client, CourseShare | song, meta) -> Result<ItemSummary, ClientError>`. It uploads the referenced songs first and treats `AlreadyShared` as success. It's called on the worker thread as `Request::Share…`.
- Tests:
  - `course_share_rewrites_song_files`: the output contains no `SongFile` and no temporary-dir substring.
  - `song_share_prefills_title`
  - `share_without_rights_is_refused_by_server` (in-process server)
- Commit: "feat: share songs and courses to the community".

### Task 8: Community UI, header, settings, badges

**Files:** Create `neothesia/src/scene/community/{mod.rs,list.rs,share_form.rs,nickname_form.rs}`, `neothesia/src/settings/pages/community.rs`. Modify:
- `ui/components/header.rs`: `NavItem::Community`, placed after Courses
- `common.rs`: `NeothesiaEvent::ShowCommunity`
- `nav.rs`: `Route::Community`, `RouteKey::Community`
- `app.rs`: the open/dispatch path for Community, the way Profile is done
- `settings/navigation.rs`: `SettingsTab::Community`, icon "🌐"
- song details page and course cards: a Share button
- the library song card and course list: a "community" badge where `local::is_community_file` or the `community.` id prefix applies

**Behaviour:**
- **No server address:** the page shows "No community server set" with an address field and a Save button.
- **Page contents:**
  - tabs for Songs and Courses;
  - a search box that searches on Enter;
  - a sort toggle between Newest and Most downloaded;
  - a list of 20 items with Prev and Next;
  - each row shows title, subtitle, difficulty stars, downloads, the uploader, and Download / Downloaded / Update / Report;
  - a footer with "Report a rights problem: <takedown_contact>" when one is set.
- **Errors:** they show inline as a line in the page, never in a modal:

  | Error | Text |
  |---|---|
  | `Unreachable` | "Can't reach the server" with a Retry button |
  | `ClockSkew` | "Check your computer's clock" |
  | `Struck` | "This song was removed after a report and can't be shared again" |
  | `AlreadyShared` | "Already shared by <nickname>" |
  | `RightsRequired` | the checkbox text |
  | `NicknameTaken` | "That nickname is taken" (keeps the typed text) |
  | `UploadBlocked` | "Sharing is blocked for this account" |

- **Share form:**
  - fields for title, artist or description, difficulty 1–5, and tags (comma-separated);
  - for a course, the line "This course uses N songs; they will be shared too";
  - the checkbox "I have the right to share this", unchecked by default; the Share button is disabled until it's ticked.
- **First account step:** opening the Share form or Report without an account first shows the nickname form. On success it shows the recovery code once, with "Save this code to restore your account on another computer".
- **Settings → Community:**
  - the server address;
  - the nickname, read-only;
  - Show recovery code;
  - Restore from code, a field that calls `account_for_key`;
  - Forget this account on this computer;
  - Delete my account, with a confirm click.
- **Tests:**
  - `header_offers_community`
  - `route_community_key`
  - `error_messages_cover_all_codes`: a mapping function `user_message(&ClientError) -> String`, unit-tested for every `ApiErrorCode`
  - `share_button_disabled_until_rights_ticked`, on the form state struct, not the rendering
- Commit: "feat: Community page, sharing UI and settings".

## Execution notes

| Tasks | Implementer model | Why |
|---|---|---|
| 1, 2, 5 | Sonnet (Haiku is fine for 1) | Mostly mechanical: the files move and the interfaces are fixed. |
| 3, 4, 6, 7, 8 | Sonnet | They carry real logic and wiring. |

Batch the work into three groups:
1. Tasks 1 and 2, in parallel. They're independent.
2. Tasks 3, 4 and 5, in order. They're all server work.
3. Tasks 6, 7 and 8, in order. They're all game work.

Then do one review and one fix round.
