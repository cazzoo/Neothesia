# Step 4 — Courses and weakness coaching (design)

## Intent
The game's primary goal is helping people learn piano. Step 4 gives learners a guided path (courses with ramping lessons) and makes every song they play feed back into that path: the game notices where they struggle, names the technique, and offers a drill on their own passage plus lessons that train it. Fun/progression systems (XP, achievements, challenges) are step 5 and build on the results recorded here.

## Users
Beginners from zero (can't read music, never played) through early intermediate. The first course starts at "find middle C". Works with any input: LUMI (lights show the next keys), MIDI keyboards, microphone (single notes; chord lessons are flagged "needs a keyboard" when the active input is the microphone only).

## Approach chosen
**A — local, rule-based analysis.** Every run records per-note outcomes on the player's computer; notes are tagged with techniques computed from the score; weaknesses are tags/sections with error rates clearly above the player's own baseline. Rejected: **B** remote AI analysis (needs the step-6 server, has running costs; fits the later paid tier and can read the same recorded runs), **C** weak sections only (can't suggest courses). UI stays on macroquad-ply: every screen is built on it and course screens fit existing patterns.

Built in two milestones under this design: **4a** course engine, content and Today's practice; **4b** run recording, weakness analysis, drills and tailored suggestions.

## 4a — Courses

### Structure
- **Course** → ordered **units** → ordered **lessons** (≈5 per unit). A lesson is 30–90 s of playing.
- Each lesson has: id, title, one-line instruction ("Right hand, thumb on middle C"), **note source**, hands (`Right | Left | Both`), technique tags, and a **goal** (accuracy % at a target speed).
- **Stars**: 1 = goal met; 2 = goal met at target speed with ≥ 90 % accuracy; 3 = ≥ 97 % at target speed. Lesson goal defaults: 80 % accuracy at target speed. A lesson needs 1 star to unlock the next one. Unit/course completion = all lessons ≥ 1 star.
- Old unused `learning/` module (paths with checkbox stages) and its unused tables are replaced.

### Ramp inside a lesson (the "ladder")
A lesson is a sequence of **rungs** played back-to-back with a short "Next: …" card between them:
1. **Hands**: if the lesson is `Both`, rungs go right hand → left hand → both (skippable once the hand has been passed before in this lesson).
2. **Timing**: first rung in Learn mode (waits for the player, the existing wait mode); next rungs timed.
3. **Tempo**: timed rungs start at 60 % of target speed and add 10 % after each pass (pass = goal accuracy), up to target.
A failed rung repeats. After **3 consecutive failures** on a rung, the card offers: *Slow down* (−10 %), *One hand at a time*, *Learn mode*, or *Keep trying*. Nothing locks; the player may also skip to the next lesson (it just stays without stars).

### Content: "Piano from zero" (bundled)
About 8 units × 5 lessons, all generated or public-domain, no copyrighted material:
1. Middle C & finger numbers (single notes, RH then LH)
2. Five-finger C position (stepwise patterns)
3. Rhythm basics (whole/half/quarter, rests)
4. Left hand & hands together (simple accompaniment)
5. C major scale (thumb under/finger over)
6. Basic chords (C, F, G triads; I–IV–V)
7. G position (new position, F♯)
8. First songs (public-domain melodies, e.g. Ode to Joy, Twinkle Twinkle, Frère Jacques, Minuet in G (Petzold), Au clair de la lune)

Note sources: **Generated** (pattern generators: scale, five-finger pattern, chord progression, rhythm pattern — deterministic from parameters), **Melody** (a short note list written in the course file for public-domain tunes), **SongFile** (a MIDI file path; used by drills in 4b and community courses later).

### Course files
Courses are data files (RON or TOML, builder's choice) bundled in `assets/courses/`, loaded at start; a user course folder is also scanned so steps 6/7 can share/create courses. Each lesson carries its technique tags (same tag set as 4b). Bad files are skipped with a logged error and do not break the Courses screen.

### Screens (macroquad-ply, existing styles)
- **Main menu**: new **Courses** entry and a **Today's practice** button.
- **Courses screen**: course list → unit path (vertical list of units, each a row of lesson tiles showing stars/lock). Selecting a lesson shows its instruction, goal and best stars, with **Start**.
- **Lesson player**: the existing playing scene driven by the ladder (mode/speed/hands per rung), plus a rung indicator ("Rung 3/6 · 70 % speed · Right hand") and the between-rung card. LUMI lights work as in songs.
- **Lesson result**: stars, accuracy, what's next; buttons Next lesson / Retry / Back to course.

### Today's practice
One button builds a ~10-minute session of 3 parts, shown as a short list before starting:
1. **Warm-up** (~2 min): an already-passed lesson tagged with the player's weakest technique (4b); before 4b data exists, the most recently passed lesson.
2. **Review** (~3 min): a passed lesson that is **due** — spaced review: a lesson is due after 1, 3, 7, 14, 30 days since its last good run (≥ 2 stars resets the interval forward, < 1 star resets to 1 day).
3. **New** (~5 min): the next locked/unstarred lesson of the current course.
Missing parts are skipped (e.g. no review due).

### Progress storage
SQLite (existing song library DB): lesson best stars, best accuracy, last played, review interval/due date, attempts. Schema added through the existing migration pattern.

## 4b — Weakness coaching

### Run recording
Every run of a song or lesson records, per expected note: time in song, pitch, hand, outcome (`Hit(timing_error_ms)`, `Miss`, plus counts of wrong notes near it), playback speed, mode. Stored per run in SQLite; keep the last **20 runs per song** (older pruned). Learn-mode runs are recorded but excluded from timing analysis (wait mode has no timing).

### Technique tags (computed from the score, per note)
- `left_hand`, `right_hand`, `hands_together` (both hands sounding within 50 ms)
- `chord` (≥ 3 simultaneous notes in one hand), `black_keys`
- `leap` (interval > 7 semitones from the previous note in the same hand), `big_leap` (> 12)
- `fast_run` (≥ 6 notes/s in one hand, sustained ≥ 4 notes)
- `syncopation` (onset off the beat grid of the tempo map: not on an 8th-note subdivision)
- `repeated_notes` (same pitch ≥ 3 times in a row, ≥ 4 notes/s)
Hand assignment: the song's track/channel mapping when it has two piano parts (higher average pitch = right); otherwise split at middle C (≥ 60 right). Course content tags hands explicitly.

### Finding weaknesses
- **Weak sections**: per bar (from the MIDI tempo/time-signature map; 4/4 at 120 BPM if absent), error rate over the last **5 timed runs**; error = miss or |timing error| > the "Okay" window. A weak section = 1–4 consecutive bars with error rate ≥ 1.5× the song's overall error rate and ≥ 25 %. At most 3 weak sections reported, worst first.
- **Weak techniques**: per tag, error rate across the player's last **10 timed runs (all songs)**; a tag is weak when it has ≥ 30 observed notes and its error rate ≥ 1.5× the player's overall rate. At most 2 reported.
- Before 3 timed runs of a song, no section advice is shown (not enough evidence).

### What the player sees
On the score screen after a song, a **Coach** panel:
- "Bars 12–16 are tricky — mostly left-hand leaps." → **Practice this passage**: a drill lesson built from the song (SongFile source, the bar range, both hands), run through the same ladder (hands split if the weak notes are mostly one hand, Learn mode first, 60 % → 100 % speed).
- "Left-hand leaps seem hard." → **Suggested lessons**: up to 3 course lessons tagged with that technique (passed ones first as refreshers if any, else next unlocked ones).
- Weak techniques also feed Today's practice warm-up.
A small **Progress** view on the song's page shows error rate per run for the last weak section (improving or not).

## Non-goals
- Fingering detection, posture, pedalling, dynamics.
- Remote/AI analysis (later paid feature), social sharing of courses (step 6), course editor (step 7), XP/achievements (step 5).
- Sight-reading / sheet-music display.

## Anti-goals
- Locking players out or shaming them; advice must be encouraging and optional.
- Advice that can't be explained by the recorded data.
- Any per-frame cost during play beyond recording note outcomes (analysis runs after the song).
- Copyrighted material in bundled courses.

## Constraints
- Rust workspace; macroquad-ply; SQLite via rusqlite with the existing migration pattern.
- Pure logic (ladder, stars, spaced review, generators, tagging, weakness maths, course file parsing) unit-tested; UI compile-checked (no display in the build container).
- `cargo test --workspace` green; `neothesia` clippy warnings must not rise above the current count (282).

## Left to the builder
- Course file format (RON or TOML) and exact schema field names.
- Exact pattern-generator parameters for each lesson and the exact public-domain melodies (must be public domain; transcribed from memory/standard tunes, no copied arrangements).
- Screen layouts within existing component styles; between-rung card wording.
- How the playing scene is driven by the ladder (new scene vs mode on the existing one), as long as existing song play is unchanged.

## Builder-check answers (designer's calls; user may override)
1. **One-hand rungs**: only that hand's notes are expected and scored; the other hand's notes are played by the game (accompaniment, as in songs today) and drawn dimmed. Player notes outside the active hand's expected notes are ignored (not penalised). Works the same for MIDI, LUMI and microphone.
2. **Rung/lesson accuracy** = notes hit within the timing window ÷ expected notes (of the active hand). Wrong/extra notes do not lower it (beginner-friendly) but are recorded for 4b. A Learn-mode rung passes when completed (wait mode guarantees every note is eventually played). Lesson stars are separate from the existing song stars (`scoring/stars.rs` stays for songs); the 4b "error" definition (miss or outside the Okay window) is exactly the complement of this "hit".
3. **Tempo**: every lesson stores an absolute **target BPM**; "100 %" means that BPM. Unit 1 targets ~60 BPM, rising to ~90–100 BPM by unit 8. SongFile drills use the song's own tempo as 100 %.
4. **Unlocking and skipping**: the next lesson unlocks when the current one earns ≥ 1 star **or** the player chooses **Skip** (the skipped lesson stays unstarred). Course/unit "complete" badges need ≥ 1 star on every lesson, but nothing beyond the badge depends on completion. With the microphone as the only enabled input, chord lessons show "Chords need a keyboard — skip or play anyway"; skipping is one click.
5. **Review schedule**: intervals 1 → 3 → 7 → 14 → 30 days (30 repeats). A review run with ≥ 2 stars advances one step; exactly 1 star keeps the step; 0 stars returns to 1 day. Days are local calendar days.
6. **Drills**: hand split uses the rule in "Technique tags" (track mapping, else middle-C split). Drills earn no stars and are not saved as lessons; their runs are recorded like any song run (feeding the Progress view and weakness stats).
