//! The vertical timeline on the left: seek, bar ticks and the loop region.
//!
//! Pure helpers (`y_to_time`, `time_to_y`, `pick_handle`) turn pointer positions into song
//! times; [`Timeline`] owns the drag state and draws.

use crate::gfx::{BODY, draw_circle, draw_rectangle, draw_rounded_rectangle, measure_text};
use crate::scene::ply_fonts::{draw_body, draw_body_centered};
use neothesia_core::design::colors;

use super::layout::Rect;
use super::logic::{self, LoopHandle, Modal, drag_loop_handle};
use super::widgets::{Pointer, token};
use super::{HudAction, HudView};

/// How close (px) a press must be to a loop handle to grab it.
const HANDLE_REACH: f32 = 14.0;
/// The thumb sticks out past the track ends, so the hit area does too.
const END_SLACK: f32 = 12.0;
/// Bar ticks closer than this (px) are thinned out.
const MIN_TICK_GAP: f32 = 7.0;

/// The song time at height `y` (the bottom of the track is the start); clamped to the song.
pub fn y_to_time(track: &Rect, song_len: f32, y: f32) -> f32 {
    if track.h <= 0.0 || song_len <= 0.0 {
        return 0.0;
    }
    ((track.bottom() - y) / track.h).clamp(0.0, 1.0) * song_len
}

/// The height of song time `t` on the track; clamped to the track.
pub fn time_to_y(track: &Rect, song_len: f32, t: f32) -> f32 {
    if song_len <= 0.0 {
        return track.bottom();
    }
    track.bottom() - (t / song_len).clamp(0.0, 1.0) * track.h
}

/// The loop handle a press at height `y` grabs: the nearer one, if within reach.
pub fn pick_handle(
    track: &Rect,
    song_len: f32,
    region: (f32, f32),
    y: f32,
) -> Option<LoopHandle> {
    let to_start = (y - time_to_y(track, song_len, region.0)).abs();
    let to_end = (y - time_to_y(track, song_len, region.1)).abs();
    let (handle, dist) = if to_end <= to_start {
        (LoopHandle::End, to_end)
    } else {
        (LoopHandle::Start, to_start)
    };
    (dist <= HANDLE_REACH).then_some(handle)
}

/// `m:ss`, never negative.
pub fn format_clock(secs: f32) -> String {
    let total = secs.max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Seek,
    Handle(LoopHandle),
}

#[derive(Default)]
pub struct Timeline {
    drag: Option<Drag>,
}

fn enabled(view: &HudView) -> bool {
    !view.locked && view.song_length > 0.0 && view.modal == Modal::None
}

fn hit_area(track: &Rect) -> Rect {
    Rect::new(track.x, track.y - END_SLACK, track.w, track.h + 2.0 * END_SLACK)
}

impl Timeline {
    /// The player is dragging the playhead (the song holds still).
    pub fn is_scrubbing(&self) -> bool {
        self.drag == Some(Drag::Seek)
    }

    /// Presses and drags on the track become seeks or loop-region changes.
    pub fn update(&mut self, track: &Rect, view: &HudView, p: &Pointer, actions: &mut Vec<HudAction>) {
        if !enabled(view) || !p.down {
            self.drag = None;
            return;
        }
        if p.just_pressed && hit_area(track).contains(p.x, p.y) {
            self.drag = Some(
                view.looper
                    .and_then(|r| pick_handle(track, view.song_length, r, p.y))
                    .map_or(Drag::Seek, Drag::Handle),
            );
        }
        let t = y_to_time(track, view.song_length, p.y);
        match (self.drag, view.looper) {
            (Some(Drag::Seek), _) => actions.push(HudAction::Seek(t)),
            (Some(Drag::Handle(h)), Some(region)) => {
                let next = drag_loop_handle(view.measures, h, t, region, view.song_length);
                if next != region {
                    actions.push(HudAction::SetLoop(next.0, next.1));
                }
            }
            _ => {}
        }
    }

    /// Whether the pointer is over the track (for the lock tooltip and hover time).
    pub fn hovered(track: &Rect, p: &Pointer) -> bool {
        hit_area(track).contains(p.x, p.y)
    }

    pub fn render(&self, track: &Rect, view: &HudView, p: &Pointer, fade: f32) {
        let song_len = view.song_length;
        if song_len <= 0.0 {
            return;
        }
        let on = enabled(view);
        // A locked or popover-covered timeline reads as inactive.
        let a = if view.locked { fade * 0.5 } else { fade };
        let cx = track.center().0;
        let (top, bottom) = (track.y, track.bottom());

        draw_rounded_rectangle(cx - 2.0, top, 4.0, track.h, 2.0, token(colors::SURFACE_CONTAINER_HIGHEST, a));

        // Bar ticks, thinned so a long song does not turn the track into a comb.
        let mut last_y = f32::INFINITY;
        for m in view.measures {
            let y = time_to_y(track, song_len, m.as_secs_f32());
            if (last_y - y).abs() >= MIN_TICK_GAP && y > top + 1.0 && y < bottom - 1.0 {
                draw_rectangle(cx + 5.0, y - 0.5, 5.0, 1.0, token(colors::OUTLINE_VARIANT, 0.7 * a));
                last_y = y;
            }
        }

        // The elapsed fill and the thumb.
        let now_y = time_to_y(track, song_len, view.playback_time.max(0.0));
        draw_rounded_rectangle(cx - 2.0, now_y, 4.0, bottom - now_y, 2.0, token(colors::PRIMARY, a));

        // The loop region and its handles.
        if let Some((start, end)) = view.looper {
            let (sy, ey) = (time_to_y(track, song_len, start), time_to_y(track, song_len, end));
            draw_rectangle(cx - 6.0, ey, 12.0, sy - ey, token(colors::SECONDARY, 0.18 * a));
            let grabbed = match self.drag {
                Some(Drag::Handle(h)) => Some(h),
                _ if on => pick_handle(track, song_len, (start, end), p.y).filter(|_| Self::hovered(track, p)),
                _ => None,
            };
            for (handle, y) in [(LoopHandle::Start, sy), (LoopHandle::End, ey)] {
                let r = if grabbed == Some(handle) { 7.0 } else { 5.0 };
                draw_rounded_rectangle(cx - 12.0, y - 2.0, 24.0, 4.0, 2.0, token(colors::SECONDARY, a));
                draw_circle(cx, y, r, token(colors::SECONDARY, a));
            }
        }

        draw_circle(cx, now_y, 13.0, token(colors::PRIMARY, 0.3 * a));
        draw_circle(cx, now_y, 8.0, token(colors::PRIMARY, a));

        // Labels sit clear of the thumb: remaining above the track, elapsed below it.
        let remaining = (song_len - view.playback_time).max(0.0);
        draw_body_centered(&format_clock(remaining), cx, top - 18.0, 12.0, token(colors::ON_SURFACE_VARIANT, a));
        draw_body_centered(&format_clock(view.playback_time), cx, bottom + 28.0, 12.0, token(colors::PRIMARY, a));

        // Hover: the time under the pointer, or why the timeline does nothing.
        let tip_alpha = logic::tooltip_alpha(fade);
        if tip_alpha > 0.0 && Self::hovered(track, p) && self.drag.is_none() {
            let text = if view.locked {
                "Locked in lessons".to_string()
            } else if on {
                format_clock(y_to_time(track, song_len, p.y))
            } else {
                return;
            };
            let w = measure_text(&text, Some(&BODY), 14, 1.0).width + 24.0;
            let y = (p.y - 15.0).clamp(top - 10.0, bottom - 20.0);
            draw_rounded_rectangle(cx + 24.0, y, w, 30.0, 6.0, token((251, 248, 255), 0.96 * tip_alpha));
            draw_body(&text, cx + 36.0, y + 20.0, 14.0, token((49, 47, 54), tip_alpha));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::play_hud::layout::Rect;
    use crate::scene::play_hud::logic::LoopHandle;

    fn track() -> Rect {
        Rect::new(40.0, 300.0, 40.0, 500.0)
    }

    #[test]
    fn format_clock_pads_seconds() {
        assert_eq!(format_clock(0.0), "0:00");
        assert_eq!(format_clock(65.9), "1:05");
        assert_eq!(format_clock(-3.0), "0:00");
    }

    #[test]
    fn y_to_time_round_trips() {
        let t = track();
        for y in [320.0, 400.0, 555.5, 799.0] {
            let back = time_to_y(&t, 120.0, y_to_time(&t, 120.0, y));
            assert!((back - y).abs() < 0.01, "{y} came back as {back}");
        }
        // Bottom is the start, top is the end; outside the track clamps.
        assert_eq!(y_to_time(&t, 120.0, 900.0), 0.0);
        assert_eq!(y_to_time(&t, 120.0, 100.0), 120.0);
        assert_eq!(time_to_y(&t, 0.0, 5.0), t.bottom());
    }

    #[test]
    fn handle_hit_prefers_nearest_handle() {
        let t = track();
        let region = (30.0, 90.0);
        let start_y = time_to_y(&t, 120.0, 30.0);
        let end_y = time_to_y(&t, 120.0, 90.0);
        assert_eq!(pick_handle(&t, 120.0, region, end_y - 3.0), Some(LoopHandle::End));
        assert_eq!(pick_handle(&t, 120.0, region, start_y + 4.0), Some(LoopHandle::Start));
        assert_eq!(pick_handle(&t, 120.0, region, (start_y + end_y) / 2.0), None);
        // A region squeezed to nothing: the press goes to the closer handle.
        let tight = (60.0, 60.5);
        let y = time_to_y(&t, 120.0, 60.5) - 1.0;
        assert_eq!(pick_handle(&t, 120.0, tight, y), Some(LoopHandle::End));
    }
}
