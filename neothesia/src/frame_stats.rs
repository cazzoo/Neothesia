//! Frame-time measurement: an on-screen readout (F3, off by default) and an optional
//! periodic log line (`SONICTHESIA_FRAME_LOG=<seconds>`) for measuring without a screen.

use std::collections::VecDeque;
use std::time::Duration;

/// Frames kept for the rolling numbers (about two seconds at 60 FPS).
const WINDOW: usize = 120;

/// One frame: total time since the previous frame, and the CPU time of our update and render.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frame {
    pub total: Duration,
    pub update: Duration,
    pub render: Duration,
    /// Whole-frame CPU time: the above plus egui's layout, tessellation and painting.
    pub cpu: Duration,
}

/// Rolling summary of the last frames, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Summary {
    pub fps: f32,
    pub avg_ms: f32,
    pub p95_ms: f32,
    pub max_ms: f32,
    pub update_ms: f32,
    pub render_ms: f32,
    pub cpu_ms: f32,
}

#[derive(Default)]
pub struct FrameStats {
    frames: VecDeque<Frame>,
    pub visible: bool,
}

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.0
}

impl FrameStats {
    pub fn push(&mut self, frame: Frame) {
        if self.frames.len() == WINDOW {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    pub fn summary(&self) -> Summary {
        let n = self.frames.len();
        if n == 0 {
            return Summary::default();
        }
        let mut totals: Vec<f32> = self.frames.iter().map(|f| ms(f.total)).collect();
        let sum: f32 = totals.iter().sum();
        let update: f32 = self.frames.iter().map(|f| ms(f.update)).sum();
        let render: f32 = self.frames.iter().map(|f| ms(f.render)).sum();
        let cpu: f32 = self.frames.iter().map(|f| ms(f.cpu)).sum();
        totals.sort_by(f32::total_cmp);
        let p95 = totals[((n as f32 * 0.95).ceil() as usize).clamp(1, n) - 1];
        let avg = sum / n as f32;
        Summary {
            fps: if avg > 0.0 { 1000.0 / avg } else { 0.0 },
            avg_ms: avg,
            p95_ms: p95,
            max_ms: totals[n - 1],
            update_ms: update / n as f32,
            render_ms: render / n as f32,
            cpu_ms: cpu / n as f32,
        }
    }

    pub fn label(&self) -> String {
        let s = self.summary();
        format!(
            "{:.0} FPS  frame {:.1} ms (p95 {:.1}, max {:.1})  update {:.2} ms  render {:.2} ms  cpu {:.2} ms",
            s.fps, s.avg_ms, s.p95_ms, s.max_ms, s.update_ms, s.render_ms, s.cpu_ms
        )
    }

    /// Draw the readout in the top-left corner when visible (screen coordinates).
    pub fn draw(&self) {
        use crate::gfx::prelude::*;
        if !self.visible {
            return;
        }
        let text = self.label();
        let w = measure_text(&text, None, 16, 1.0).width;
        draw_rectangle(0.0, 0.0, w + 12.0, 22.0, Color::new(0.0, 0.0, 0.0, 0.75));
        draw_text(&text, 6.0, 16.0, 16.0, YELLOW);
    }
}

/// Seconds between frame-time log lines, from `SONICTHESIA_FRAME_LOG` (unset: never).
pub fn log_interval_from_env() -> Option<f64> {
    parse_interval(std::env::var("SONICTHESIA_FRAME_LOG").ok().as_deref())
}

fn parse_interval(value: Option<&str>) -> Option<f64> {
    value?.trim().parse::<f64>().ok().filter(|s| *s > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(total_ms: u64) -> Frame {
        Frame {
            total: Duration::from_millis(total_ms),
            update: Duration::from_millis(1),
            render: Duration::from_millis(2),
            cpu: Duration::from_millis(4),
        }
    }

    #[test]
    fn empty_summary_is_zero() {
        assert_eq!(FrameStats::default().summary(), Summary::default());
    }

    #[test]
    fn summary_numbers() {
        let mut s = FrameStats::default();
        for _ in 0..19 {
            s.push(frame(10));
        }
        s.push(frame(50));
        let sum = s.summary();
        assert!((sum.avg_ms - 12.0).abs() < 0.01);
        assert!((sum.fps - 1000.0 / 12.0).abs() < 0.1);
        assert!((sum.max_ms - 50.0).abs() < 0.01);
        assert!((sum.p95_ms - 10.0).abs() < 0.01, "one slow frame in 20 is above p95");
        assert!((sum.update_ms - 1.0).abs() < 0.01);
        assert!((sum.render_ms - 2.0).abs() < 0.01);
    }

    #[test]
    fn window_drops_old_frames() {
        let mut s = FrameStats::default();
        for _ in 0..WINDOW {
            s.push(frame(100));
        }
        for _ in 0..WINDOW {
            s.push(frame(10));
        }
        assert!((s.summary().max_ms - 10.0).abs() < 0.01);
    }

    #[test]
    fn interval_parsing() {
        assert_eq!(parse_interval(None), None);
        assert_eq!(parse_interval(Some("5")), Some(5.0));
        assert_eq!(parse_interval(Some("0")), None);
        assert_eq!(parse_interval(Some("abc")), None);
    }
}

/// Resident memory of this process in MB (Linux only; elsewhere `None`).
pub fn rss_mb() -> Option<f32> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: f32 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096.0 / 1_048_576.0)
}
