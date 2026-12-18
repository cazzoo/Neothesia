# Play view — working controls, feedback and polish (design)

## Intent
The play screen is where learners spend most of their time (MIDI keyboard, microphone or on-screen keys). Every control on it must work, look like the Sonic Obsidian mock (`design/play-mode/`, `design/DESIGN_SYSTEM.md`) and feel responsive. Requested: "review the controls and components of the play view, make it fully working — design, position, effects, nice UI, best-in-class UX". Approved as proposed; the designer chose **fade the controls when idle** during play.

## What is wrong today
- The MIDI log on the right is hard-coded sample text and is not drawn. The old top bar and bottom progress bar are dead code.
- Volume has no control. The gear leaves the song (in a lesson it quits the lesson).
- Speed steps to 0 % and has no ceiling. Esc leaves instantly.
- Pause and seek do not release the notes the game is playing, so they keep sounding.
- Screen flash and shake are triggered but never drawn. The "last note" card never animates or fades.
- No lead-in countdown, no Paused state, no cue for which notes wait mode is waiting for.
- Buttons have no hover/pressed states and are about 20 px on a 1080p canvas. Each button's hit area is computed separately from where it is drawn.
- Shortcuts: Space, Esc, Up/Down only.

## Approaches
1. **Patch in place** in the 3,400-line scene file. Rejected: draw and click code are separate copies of the same coordinates, which is how mismatches arise; the file is already too large to reason about.
2. **Extract the play HUD into its own module with a small widget layer** (each control laid out once; the same rectangle draws and hit-tests). **Chosen.**
3. **Native egui widgets.** Rejected: every screen draws through the immediate-mode layer on the letterboxed 1920×1080 canvas; native widgets would break that coordinate model and the look of the other screens.

## Goals

### Layout (keeps the mock's skeleton)
Score card top-left; title and control pill top-centre; close top-right; vertical timeline on the left; keyboard at the bottom. Same palette, glass panels and left/right accent edges as the design system. Restrained, not arcade: effects never compete with the waterfall.

### Control pill
- Speed: `−  75 %  +`, 5 % steps, clamped 25–200 %.
- Large play/pause. Wait and Loop toggles with visible on/off state. Volume (icon opening a slider popover; also mute). Settings (opens a popover, below).
- Icons are drawn as shapes (no font glyphs). Every control has hover, pressed and keyboard-shortcut tooltip; hit targets at least 40 px.
- In a lesson rung, speed, Wait and Loop are shown greyed with a lock tooltip instead of silently doing nothing.

### Settings popover
Opens in place; the song pauses while it is open. Holds the play-relevant options that already exist in `Config` (at least fall speed and note labels; builder confirms which setters exist) and an "All settings…" link that keeps today's resume-from-Settings flow. In a lesson the link is absent.

### HUD fade
While playing, after 3 s with no mouse movement, the title, control pill, close button and timeline fade to about 30 % opacity (about 600 ms out, 250 ms in). They return to full on mouse move, pause, popover open, or while dragging. The score card, waterfall and keyboard never fade. Paused, countdown and popovers are always full opacity.

### Pause card, countdown, wait cue
- Esc or Space pauses and shows a card over a dimmed waterfall: **Resume / Restart / Leave**. Esc on the card resumes. Leaving needs an explicit click (Leave behaves as today's Back, including the early-exit progress report and lesson exit). Restart begins a fresh run with the same speed and mode.
- During the lead-in a large 3-2-1 counts down.
- In wait mode a pulsing "Waiting for C4 · E4" chip sits above the keyboard.

### Timeline
Hover time tooltip, bar ticks, draggable loop handles. Turning Loop on selects the current bar plus the next three, snapped to bar lines and clamped to the song; handles snap to bars; minimum one bar.

### Feedback
- Hit labels (Perfect / Good / Okay / Miss) pop up at the key line, float up and fade, replacing the static card.
- The streak count pulses on increase. Milestone flashes are drawn; shake is a few pixels.
- The fake MIDI log is removed.

### Shortcuts
Space pause, Esc pause card, ←/→ back/forward one bar, ↑/↓ speed (5 %), L loop, W wait, M mute. Disabled ones in lessons follow the lock rules above.

### Fixes
Release the game's held notes on pause and seek; clamp speed; clamp and de-drift gain steps; delete the dead top bar, progress bar and MIDI log code.

## Non-goals
New game modes, scoring changes, waterfall or keyboard rendering changes, other screens, new sounds.

## Anti-goals
Anything that makes the screen busier while notes fall; any control that changes a run's scoring without marking the run as disturbed (existing rule: speed, loop, seek and wait changes mark it); effects that hide upcoming notes.

## Constraints
- Draws through `crate::gfx` on the virtual 1920×1080 canvas; no new rendering dependency.
- Only glyphs the fonts have (the repository's glyph test reads every string literal).
- Lesson rung behaviour (locked speed/mode, `lesson_exit`) and the run-recording rules must not change.

## How it is built (designer's calls, not decisions the user made)
- New module under `neothesia/src/scene/` holding the HUD (widgets, layout, fade, popovers); `PlyPlayingScene` keeps playback, scoring and MIDI logic and calls into it.
- Pure logic (speed clamp, loop-to-bars snapping, fade curve, shortcut mapping, countdown digit) is unit tested; visuals are checked by running the app against the mock.

## Left to the builder
Exact sizes, easing curves, tooltip copy, icon shapes, the gain range (use the existing gain setting's limits), and which extra settings go in the popover.
