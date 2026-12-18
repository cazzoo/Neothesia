# Step 5 — Progression: XP, streaks, challenges, achievements (design)

## Intent
Encourage players to come back and play more — "game challenges, achievement system to encourage user to play more and more" — while the game's primary goal stays helping people learn. Rewards follow real practice and improvement (data recorded in step 4), not only scores. Approved as proposed by the designer.

## Approach
One local progression engine fed by events the game already produces (run finished, lesson finished, weak section improved, settings/device use). Pure rules + SQLite state; UI surfaces on the menu, a toast layer, the score screen and a new Profile screen. The unused `achievements/` and `challenges/` modules and their tables are replaced (they reward scores only and nothing uses them). Rejected: reusing those modules (wrong incentives, would need rewriting anyway); server-side progression (needs step 6; leaderboards/friends come there).

## Goals

### Events (input to the engine)
`RunFinished { song_key, timed, speed, active_seconds, notes_played, notes_hit, accuracy, max_streak, perfect: bool }` (from the recorder; only runs with real player input — auto-play/demo never emits), `LessonFinished { course_id, lesson_id, stars, previous_best, is_review, unit_completed, course_completed }`, `TodayPracticeFinished`, `SectionImproved { song_key, before_rate, after_rate }` (when a section's error rate over the last 3 timed runs is ≤ half of its rate when first flagged), `Used(Feature)` with Feature ∈ {Lumi, Microphone, ImportedBank, Freeplay}, `SongPlayedFirstTime { song_key }`.

### XP and levels
- Playing: 1 XP per 10 s of active playing (time with the song running and the player's notes expected), × 1.0 timed / 0.5 Learn mode.
- Notes: +1 XP per 20 notes hit.
- Lesson: 20 XP per new star earned (only stars above previous best), +10 for a review run with ≥ 1 star.
- Today's practice finished: +50. Section improved: +100 (once per section). Challenges/achievements: their reward.
- Anti-grind (soft): per song key per local day, plays 1–3 earn 100 %, 4–6 earn 50 %, 7+ earn 25 % of play/notes XP. Lessons and drills are exempt. Real playing always earns XP — progress never stops.
- Level curve: XP to go from level n to n+1 = min(100 + 50·(n−1), 1000) (level 1→2 = 100, 2→3 = 150, …, capped at 1000 from level 19). The cap keeps levels arriving at a steady pace for long-time players (about one level per 2–3 days of regular 20-minute practice) instead of slowing to a crawl. No level cap.
- Daily first play: +25 XP for the first real run of each local day (a small, always-available reward for coming back).
- The main menu shows the level bar with "N XP to level L+1"; the score screen shows XP earned this run and the bar filling.

### Daily streak
- A day "counts" (local calendar day) when the player has ≥ 5 minutes of active playing that day, or finishes Today's practice.
- Streak = consecutive counted days ending today or yesterday (today not yet counted doesn't break it).
- Streak freezes: earned 1 per 7 consecutive counted days, held max 2; a single missed day is covered automatically by a freeze (consumed) instead of breaking the streak. Two+ missed days in a row with only one freeze → streak resets.
- Longest streak is kept.

### Challenges
- 3 daily challenges (generated at first launch of the local day) and 1 weekly (Monday 00:00 local).
- Daily pool (each with target scaled by level band 1–5 / 6–15 / 16+): play N minutes (10/15/20); finish N lessons (1/2/3); earn N new stars (2/3/4); finish Today's practice; get ≥ X % at 100 % speed on any song (85/90/95); improve a tricky passage (practice drill with ≥ 80 %); play a song you haven't played in 7 days; reach a streak of N notes (30/60/100).
- Selection: no duplicate kinds in one day; if the player has a weak tag, one challenge targets it ("finish a lesson tagged <tag>"); if no courses are started, prefer song challenges and vice versa.
- One **swap** per day: replaces one daily challenge with another from the pool.
- Rewards: daily 50/75/100 XP (easy/medium/hard as listed by position), weekly 300 XP. Weekly pool: practise on 5 days this week; earn 10 stars; finish a unit; improve 2 passages.
- Expired challenges just disappear (no penalty).

### Achievements (~30, 5 groups, some hidden)
- **Learning**: first lesson; first 3-star lesson; finish unit 1; finish 3 units; finish a course; 10 reviews done.
- **Habit**: streak 3 / 7 / 30 / 100 days; first Today's practice; practised on 5 days in one week; use a streak freeze (hidden).
- **Skill**: first perfect run (100 % hits, timed, ≥ 50 notes); 50-note streak; 100-note streak; ≥ 95 % at 100 % speed on a song with ≥ 200 notes; 3 stars on a chord-tagged lesson.
- **Growth**: improve a tricky passage; improve 5 passages; a weak technique no longer weak (hidden); reach level 5 / 10 / 25.
- **Explorer**: 10 different songs; 50 different songs; play with a LUMI; play with the microphone; import a piano bank; play Freeplay for 10 minutes total (hidden); play at night between 00:00–04:00 local (hidden, fun).
- Each has XP reward 50–300 (builder assigns by difficulty band: easy 50, medium 100, hard 200, epic 300).
- Progress shown for countable ones ("7/10 songs").

### Celebrations
- Toast (top of screen, 3 s, non-blocking, queued) for: achievement unlocked, challenge completed, level up, streak milestone, freeze earned/used.
- Level-up and achievement unlock on a connected LUMI: a short light show (≤ 1.5 s rainbow sweep using the existing LED path), only when not mid-song; queued until the song ends.
- Score screen shows XP earned this run (with a breakdown line) and challenge progress changes.

### Profile screen (new, from main menu)
Level + bar; current/longest streak and freezes held; 12-week practice calendar (grid of days, shade = minutes, counted days marked); today's challenges with progress and the Swap button; achievements grid by group (locked ones greyed; hidden ones show "???" until unlocked); totals: minutes played, notes hit, lessons finished, songs played.

## Non-goals
Leaderboards, friends, sharing (step 6); cosmetic unlocks/shop; notifications outside the app; cloud sync.

## Anti-goals
- Punishing breaks (no lost XP, no shaming copy); streak resets are stated neutrally ("New streak starts today").
- Rewarding auto-play, idle time, or farming one easy song.
- Blocking gameplay with modals; celebrations never pause a song.

## Constraints
- Local only, SQLite (song library DB, existing migration pattern), local calendar days (reuse `course::schedule::local_day`).
- Engine logic pure and unit-tested with an injected clock; UI compile-checked (no display in the build container).
- Must not change scoring or lesson behaviour; it only listens.
- `cargo test --workspace` green; `neothesia` clippy warnings must not rise above the current count (275).

## Left to the builder
Exact achievement ids/names/copy, toast visuals, calendar colours, which existing scenes emit `Used(Feature)` and where, exact challenge copy.

## User feedback
XP must never fully stall: players should always feel progress across the course, because the system exists to reward them and make them want to play again and again. Hence the soft anti-grind floor (25 %), the level-cost cap (1000) and the daily first-play bonus.

## Builder-check answers (designer's calls; user may override)
1. **Event sources**: every run the step-4 recorder saves (songs, lesson rungs, drills) emits `RunFinished`, so lesson and drill time counts toward streak minutes, play XP and "play N minutes"; `LessonFinished` star XP comes on top (intended, not double-counting). Runs quit early emit `RunFinished` for what was played if ≥ 30 s active. `Used(Lumi)` / `Used(Microphone)` are emitted at run end when that device was enabled and produced input during the run; `Used(ImportedBank)` on a successful import; `Used(Freeplay)` when leaving Freeplay (carrying its active seconds). `TodayPracticeFinished` from the practice scene when its last part ends.
2. **Mode/speed per run**: from `RunRecord` (`timed`, `speed` at start). Disturbed runs are already saved untimed (step 4) → they earn the Learn-mode rate and never count as "at 100 % speed" or perfect.
3. **Accounting**: a new ledger table (`xp_events`: day, kind, key, xp, ts) plus a small `progress_state` row (level xp, streak, freezes, longest, last evaluated day). Anti-grind counts plays by song key (incl. `drill:` keys; lessons exempt) per local day; a run under 30 s active is not a play and earns only its time/notes XP.
4. **Challenge generation**: lazily, whenever the engine is first touched on a new local day (menu, score screen, profile); passing midnight while open regenerates at the next touch. If the clock goes backwards, never regenerate for a day earlier than the latest generated day — keep the current set.
5. **Drills and weak tags exist** (step 4 "Practice this passage", `coach::analysis::weak_tags`); used as-is.
6. **"Weak technique no longer weak"**: persist the weak-tag set after each analysis; unlock when a tag present in an earlier snapshot is absent now and has ≥ 30 observed notes since that snapshot.
7. **Streak days are evaluated in order** from the last evaluated day to today. A freeze-covered day neither counts toward the 7-day freeze-earn counter nor resets it. Two or more consecutive missed days with too few freezes → streak resets ("New streak starts today").
8. **Existing players**: XP, level, streak and challenges start from zero. On first launch after the update, achievements whose conditions are provable from existing data (lesson stars, songs played, runs) are unlocked silently — no toasts, no XP — so nobody has to redo milestones they already reached.
