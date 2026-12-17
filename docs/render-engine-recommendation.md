# Render engine: egui

Status: **done.** The app runs on egui (eframe 0.38). macroquad, macroquad-ply,
miniquad and ply-engine are no longer dependencies.

An earlier version of this note recommended staying on macroquad, because
macroquad was not what made the app slow. The move was made anyway, for these
reasons:

- macroquad-ply describes itself as a temporary fork that should not be depended
  on directly.
- egui has the font handling the app was missing. Characters that Inter and
  Space Grotesk lack (★, ✓, ♪, 👤, 🎹 …) now fall back to egui's symbol and emoji
  fonts instead of drawing as boxes.
- eframe can render with OpenGL or wgpu (Vulkan, Metal, DX12), so a future move
  off OpenGL on macOS is a setting, not a rewrite.

## How it is built

The ~18,000 lines of screen code were written against an immediate "draw a
rectangle, draw some text, was the mouse pressed" API. Rather than rewrite every
screen, `neothesia/src/gfx/` provides that API on top of egui:

| Piece | What it does |
|---|---|
| `gfx/mod.rs` | Per-frame state and the shapes: rectangles, outlines, circles, lines, triangles. Shapes go into one egui layer in call order. The virtual 1920×1080 canvas is scaled and letterboxed into the window (`Transform`). |
| `gfx/text.rs` | Fonts and text. Space Grotesk and Inter are built into the binary, each followed by egui's fallback fonts. Text is drawn at a baseline, like before, and laid out at the on-screen pixel size, so it stays sharp at any window size. |
| `gfx/input.rs` | Keys, mouse buttons, pointer and wheel, read from egui once per frame. |
| `gfx/color.rs` | The `Color` type the screens use. |
| `app.rs` | The eframe app: runs update and render each frame, the F3 / frame-log readout, and ends LUMI API mode when the window closes. |

Screens import `crate::gfx::prelude::*` instead of `macroquad::prelude::*`;
the screen code itself did not change.

A unit test (`every_character_in_the_ui_has_a_glyph`) reads every string literal
in `neothesia/src/` and fails if any character in it has no glyph in the
headline or body font. New symbols in the UI cannot bring the boxes back
unnoticed.

### Renderer

OpenGL (glow) by default, the same API macroquad used, so the app runs wherever
it ran before. To try wgpu:

```bash
SONICTHESIA_RENDERER=wgpu cargo run --release
```

Vsync is on.

## What was measured

Where: a cloud Linux container on a virtual X display (Xvfb) with software
OpenGL (llvmpipe), no GPU and no vsync. Same 121-song library, release builds,
same pages. Measured as CPU time of the app's main thread per frame. llvmpipe's
rasteriser threads are excluded, because a real GPU does that work.

| Page | macroquad | egui |
|---|---|---|
| Library | 1.3 ms | 1.1 ms |
| Song page | 0.9 ms | 1.2 ms |
| Playing (Etude, falling notes) | 0.6 ms | 1.1 ms |

Both are far inside the 16.7 ms a 60 Hz frame allows. The egui figure includes
egui's own layout, tessellation and GPU submission. The `cpu` field of the F3
readout and the frame log reports the same number. Memory is about the same
(123 MB resident on the Library).

On this software renderer, egui's anti-aliased edges cost more rasteriser time
than macroquad's MSAA. On real hardware that cost goes to the GPU.

All pages were checked by screenshot against the macroquad build. These were
covered: Library (and scrolling), song page, playing, score, Courses, a course,
lesson details, a lesson rung, Today's practice, Free Play, Profile and Settings.
Layout matches, and the former boxes now show their symbols.

### Known issues carried over (not caused by the move)

- When the Library is scrolled, the song cards draw over the "Current progress"
  and "Quick start" panels. The macroquad build does the same.
- In a lesson rung, the rung title overlaps the song title in the top bar.

Both are easy to fix now: egui supports clipping to a rectangle.

### Testing note

Under Xvfb without a window manager, the window does not get keyboard focus on
its own. Desktop window managers focus it as usual.

## Next steps (optional)

- Move the simple pages (Settings, Profile, Courses) to real egui widgets
  (scroll areas, buttons, text input) one page at a time. The `gfx` layer and
  egui widgets can be mixed on the same frame.
- If the Playing screen ever needs more headroom, turn off egui feathering for
  axis-aligned rectangles (the falling notes and keys) or draw them as one mesh.
