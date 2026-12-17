# Render engine: stay on macroquad or move?

Status: recommendation only. Nothing has been migrated. The decision is yours.

## Short answer

**Stay on macroquad(-ply) for now.** It is not what makes the app slow. On every
screen the app spends at most about 1 ms of CPU per frame building and submitting
its drawing, out of the 16.7 ms a 60 Hz frame allows. The measurable waste was in
our own code (an empty library re-queried every frame, logging) and has been fixed.
Migrating would mean rewriting about 18,000 lines of screen code for no speed gain.
Do two small things now, and revisit a move only if one of the triggers listed at
the end happens.

## What was measured

How: the new frame readout (`F3` in the app, or `SONICTHESIA_FRAME_LOG=<seconds>`
to stderr). It splits each frame into our `update`, our `render` (building
macroquad's draw batches) and the rest (`next_frame`: GPU submit, swap, vsync).

Where: a cloud Linux container on a virtual X display (Xvfb) with **software**
OpenGL (llvmpipe). There was no GPU, no vsync, no MIDI keyboard, no LUMI and no
audio device. Total frame times are therefore inflated by software rasterisation,
and nothing was capped at 60 FPS. Our own CPU time (`update + render`) does
carry over to a real machine. 121 test songs were in the library.

Release build, after the fixes (before → after, CPU = update + render per frame):

| Page | CPU before | CPU after | Frame total before → after (FPS) |
|---|---|---|---|
| Library (121 songs) | 0.94 ms | 0.96 ms | 5.3 → 4.9 ms (189 → 204) |
| Library, **empty** | 0.53 ms + SQLite query and ~325 log lines **per second** | 0.41 ms, no queries, no logs | 2.8 → 5.0 ms* |
| Song page | 0.66 ms | 0.55 ms | 5.8 → 4.4 ms (173 → 225) |
| Playing (600 notes, Play mode) | 0.32 ms | 0.33 ms | 3.4 → 3.2 ms (298 → 314) |
| Free Play | 0.39 ms | 0.37 ms | 3.8 → 3.4 ms (265 → 295) |
| Courses | 0.09 ms | 0.20 ms (now has the header) | 1.4 → 2.2 ms (712 → 464) |
| Today's practice | 0.10 ms | 0.19 ms (now has the header) | 1.8 → 2.2 ms (571 → 458) |
| Profile | 0.64 ms | 0.83 ms (now has the header) | 3.1 → 4.1 ms (326 → 246) |
| Settings | 0.35 ms | 0.27 ms | 3.3 → 2.5 ms (302 → 406) |

\* The empty-library run used a fresh config directory. Its total is dominated by
software rendering and isn't comparable to the row above.

Other checks:

- **Debug build** (`cargo run` without `--release`): worst CPU per frame was 3.2 ms
  (Library, Profile). Still well within budget.
- **Long run:** 12 minutes of a looping song. Memory stayed at 215 MB and CPU per
  frame stayed flat (about 0.35 ms). No leak, no drift.
- **Navigation stress:** 240 page switches (40 rounds through every tab). Memory
  went from 191 to 192 MB and the thread count stayed at 17. No leak.
- **Page-switch hitch** (one slow frame when a page opens): 10 to 25 ms on most
  pages, 44 ms for the first visit to Profile. These are one-off costs (loading
  courses, reading the database, first-time glyph rasterisation), not per frame.
- **Vsync:** miniquad asks for a swap interval of 1 on macOS, Windows and Linux
  (X11 and Wayland) by default. On real hardware the app is capped at the display
  rate and doesn't spin a core.

Conclusion: macroquad's batched drawing is cheap. The whole UI has about 250
rectangle call sites and 250 text call sites, and the busiest screens build a
frame in under 1 ms. The renderer isn't the bottleneck. Moving
to wgpu or anything else wouldn't make the app faster in a way you could feel.

### If it still feels slow on your machine

The things this environment couldn't reproduce are the LUMI/MIDI hardware path,
the audio synth, and the macOS GPU at Retina resolution with 4x MSAA. Run:

```bash
SONICTHESIA_FRAME_LOG=5 cargo run --release
```

and press `F3` in the app. Then compare:

- **`update` high:** the MIDI, LUMI or progression work in our loop.
- **`render` high:** our screen code.
- **Both low but FPS low:** the GPU or driver. On a weak GPU, try `sample_count: 1`
  in `create_conf`.

## What staying costs

1. **A temporary fork.** `macroquad-ply` describes itself as a "Temporary fork of
   macroquad with fixes for ply-engine. Do not depend on this directly." Upstream
   fixes won't reach us automatically. *Mitigation:* pin the exact version (already
   locked in `Cargo.lock`), and check once whether upstream `macroquad` 0.4.x now
   carries the fixes. `ply-engine` itself is used in only one file, the waterfall,
   so dropping it is cheap if the fork stalls.
2. **Hand-placed layout.** Every screen positions things with absolute numbers in
   a 1920×1080 virtual space. Consistency problems such as the navigation and
   header issues fixed in this branch come from this: each screen re-implements
   margins, titles, buttons and scrolling. *Mitigation:* the shared helpers (the
   `Header`, the `courses::ui` helpers) are the start of a small house layout kit.
   Keep moving screens onto them.
3. **Text.** macroquad draws text from a single TTF with no fallback. Symbols
   outside the font show as boxes: the header avatar "👤", and the "Level" icons
   and Start button glyph on the song page. *Mitigation:* use a font that has
   those glyphs, or draw icons as shapes.
4. **No layout engine, IME, accessibility or system integration.** That's fine for
   a piano game. It becomes a cost only if you add search fields with text input,
   localisation into complex scripts, or screen-reader support.
5. **OpenGL on macOS.** It still works but Apple deprecated it. miniquad has a
   Metal backend (`apple_gfx_api`). Worth trying if macOS rendering ever
   misbehaves.

None of these is urgent. Items 1 and 3 are an afternoon each.

## If you do move: options for this app

This app has about 15 screens of 2D UI, a waterfall of up to a few thousand
rectangles, and a piano keyboard. It targets desktop macOS, Windows and Linux.
MIDI, audio, LUMI and all the game logic are already independent of the renderer:
`coach`, `course`, `progress`, `lumi_driver`, `output_manager`, `song_library` and
`sound` total about 13,000 lines that would move as they are. The screens and
renderers that draw with macroquad are about 18,000 lines across 45 files, and
those would be rewritten.

| Option | Fit | Effort | Risk |
|---|---|---|---|
| **Stay on macroquad** and add a small layout kit | Good. Fast enough, simple, cross-platform. | Small and incremental. | The fork's upkeep. |
| **egui (eframe on wgpu)** | Best "move" fit. Real layout, scrolling, text with fallback fonts, theming. The waterfall and keyboard draw through `Painter` meshes or a wgpu callback. Immediate-mode, like today's code, so screens port one-to-one in structure. | Large: rewrite the 18,000 lines of screen code. The logic is reused. Several weeks of focused work. | Low to medium. Mature and widely used. The Sonic Obsidian look needs custom styling. |
| **iced (wgpu)** | Good for app screens: retained and message-driven. The waterfall needs a custom `shader` or `canvas` widget. | Larger than egui, because every screen is restructured into messages and state. | Medium. The API changes between releases. |
| **wgpu + vello (+ a UI layer)** | Excellent 2D quality and performance, but vello is only a renderer. The UI layer on top (xilem/masonry) is still young. | Largest: you'd build widgets yourself. | High. |
| **Bevy** | Overkill. An ECS game engine whose UI is still maturing. It would fight this app's screen-centred, form-heavy design. | Large. | Medium to high. Frequent breaking releases. |

An incremental path exists: `egui-macroquad` runs egui inside a macroquad window,
so screens could move one at a time. It targets upstream macroquad, so whether it
works with the `macroquad-ply` fork would need a spike of about a day first.

## Recommendation

1. **Don't migrate for performance.** The numbers above show the renderer isn't
   the problem.
2. **Now (small):** pin or verify the `macroquad-ply` fork, and fix glyph coverage
   (an icon font, or shapes for "👤" and the song page's icons).
3. **Keep consolidating the UI** on shared components (header, page frame,
   buttons, cards, scroll area). That's where the real cost of the current setup
   lies, and it pays off whichever engine you end up with.
4. **Revisit a move to egui (eframe on wgpu)** if one of these happens: you need
   text input or IME (search, naming playlists), accessibility, or many more
   screens; the macroquad-ply fork stops being maintained; or the measurements on
   your own machine show `render` or GPU time as the bottleneck. If you do, spike
   `egui-macroquad` first, so the move can happen one screen at a time.
