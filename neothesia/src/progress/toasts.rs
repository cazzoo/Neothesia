//! Toast queue and the celebration gate. Pure state; time is passed in.

use super::challenges::{Challenge, ChallengeKind};
use super::engine::Reward;
use super::streak::StreakNote;
use std::collections::VecDeque;

pub const TOAST_SECS: f64 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub text: String,
    pub started: f64,
}

/// Short sentence for a challenge ("Play 15 minutes").
pub fn challenge_title(c: &Challenge) -> String {
    let t = c.target;
    let plural = |n: u32, one: &str, many: &str| if n == 1 { one.to_string() } else { many.to_string() };
    match &c.kind {
        ChallengeKind::PlayMinutes => format!("Play {t} minutes"),
        ChallengeKind::FinishLessons => format!("Finish {t} {}", plural(t, "lesson", "lessons")),
        ChallengeKind::EarnStars => format!("Earn {t} new {}", plural(t, "star", "stars")),
        ChallengeKind::TodayPractice => "Finish Today's practice".to_string(),
        ChallengeKind::AccuracyAtFull => format!("Get {t}% at full speed on a song"),
        ChallengeKind::ImprovePassage => "Improve a tricky passage".to_string(),
        ChallengeKind::RevisitSong => "Play a song you haven't played in 7 days".to_string(),
        ChallengeKind::NoteStreak => format!("Reach a streak of {t} notes"),
        ChallengeKind::LessonWithTag(tag) => format!("Finish a lesson tagged {tag}"),
        ChallengeKind::WeekPracticeDays => format!("Practise on {t} days this week"),
        ChallengeKind::WeekStars => format!("Earn {t} stars this week"),
        ChallengeKind::WeekUnit => "Finish a unit this week".to_string(),
        ChallengeKind::WeekImprove => format!("Improve {t} {} this week", plural(t, "passage", "passages")),
    }
}

/// Toast copy for a reward; XP lines are shown on the score screen instead.
pub fn toast_text(r: &Reward) -> Option<String> {
    match r {
        Reward::Xp(_) => None,
        Reward::LevelUp(n) => Some(format!("Level {n}!")),
        Reward::Achievement(a) => Some(format!("Achievement: {}", a.name)),
        Reward::ChallengeDone(c) => Some(format!("Challenge complete: {}", challenge_title(c))),
        Reward::Streak(note) => Some(match note {
            StreakNote::Milestone(n) => format!("Streak: {n} days"),
            StreakNote::FreezeEarned => "Freeze earned".to_string(),
            StreakNote::FreezeUsed { .. } => "Freeze used \u{2014} streak safe".to_string(),
            StreakNote::Reset => "New streak starts today".to_string(),
        }),
    }
}

/// Level-ups and achievements earn the LUMI light show.
pub fn wants_celebration(rewards: &[Reward]) -> bool {
    rewards
        .iter()
        .any(|r| matches!(r, Reward::LevelUp(_) | Reward::Achievement(_)))
}

/// FIFO of toasts, one shown at a time for `TOAST_SECS`. Never blocks anything.
#[derive(Debug, Default)]
pub struct ToastQueue {
    queue: VecDeque<String>,
    current: Option<Toast>,
}

impl ToastQueue {
    pub fn push(&mut self, r: &Reward) {
        if let Some(text) = toast_text(r) {
            self.queue.push_back(text);
        }
    }

    pub fn push_all(&mut self, rewards: &[Reward]) {
        for r in rewards {
            self.push(r);
        }
    }

    /// Advance to `now` (seconds, any monotonic origin) and return the toast to show.
    pub fn update(&mut self, now: f64) -> Option<&Toast> {
        if self.current.as_ref().is_some_and(|t| now - t.started >= TOAST_SECS) {
            self.current = None;
        }
        if self.current.is_none()
            && let Some(text) = self.queue.pop_front()
        {
            self.current = Some(Toast { text, started: now });
        }
        self.current.as_ref()
    }
}

/// Holds a requested LUMI celebration until no song is playing.
#[derive(Debug, Default)]
pub struct CelebrationGate {
    pending: bool,
}

impl CelebrationGate {
    pub fn request(&mut self) {
        self.pending = true;
    }

    /// True once per request, and only while no song is playing.
    pub fn poll(&mut self, song_playing: bool) -> bool {
        if self.pending && !song_playing {
            self.pending = false;
            return true;
        }
        false
    }
}

/// Draw a toast near the top of the screen, fading in and out.
pub fn draw(toast: &Toast, now: f64) {
    use crate::scene::ply_fonts;
    use crate::virtual_resolution::vw;
    use crate::gfx::prelude::*;
    use neothesia_core::design::colors;

    let age = (now - toast.started).max(0.0);
    let alpha = if age < 0.3 {
        (age / 0.3) as f32
    } else if age > TOAST_SECS - 0.5 {
        ((TOAST_SECS - age) / 0.5).max(0.0) as f32
    } else {
        1.0
    };
    let dims = measure_text(&toast.text, ply_fonts::body_font(), 18, 1.0);
    let (w, h) = (dims.width + 48.0, 44.0);
    let (x, y) = ((vw() - w) / 2.0, 24.0);
    let (r, g, b) = colors::to_normalized(colors::SURFACE_CONTAINER_HIGHEST);
    draw_rectangle(x, y, w, h, Color::new(r, g, b, 0.95 * alpha));
    let (r, g, b) = colors::to_normalized(colors::PRIMARY);
    draw_rectangle(x, y, 3.0, h, Color::new(r, g, b, alpha));
    let (r, g, b) = colors::to_normalized(colors::ON_SURFACE);
    ply_fonts::draw_body(&toast.text, x + 24.0, y + 28.0, 18.0, Color::new(r, g, b, alpha));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::achievements::all_achievements;
    use crate::progress::xp::XpLine;

    fn challenge() -> Challenge {
        Challenge {
            id: "x".into(),
            kind: ChallengeKind::PlayMinutes,
            target: 15,
            progress: 15,
            reward: 50,
            day: 0,
            weekly: false,
            done: true,
            swapped: false,
        }
    }

    #[test]
    fn toast_texts() {
        let first = &all_achievements()[0];
        assert_eq!(toast_text(&Reward::Xp(XpLine { label: "x".into(), xp: 5 })), None);
        assert_eq!(toast_text(&Reward::LevelUp(7)).unwrap(), "Level 7!");
        assert_eq!(toast_text(&Reward::Achievement(first)).unwrap(), format!("Achievement: {}", first.name));
        assert_eq!(
            toast_text(&Reward::ChallengeDone(challenge())).unwrap(),
            "Challenge complete: Play 15 minutes"
        );
        assert_eq!(toast_text(&Reward::Streak(StreakNote::Milestone(7))).unwrap(), "Streak: 7 days");
        assert_eq!(toast_text(&Reward::Streak(StreakNote::FreezeEarned)).unwrap(), "Freeze earned");
        assert_eq!(
            toast_text(&Reward::Streak(StreakNote::FreezeUsed { day: 1 })).unwrap(),
            "Freeze used \u{2014} streak safe"
        );
        assert_eq!(toast_text(&Reward::Streak(StreakNote::Reset)).unwrap(), "New streak starts today");
    }

    #[test]
    fn toast_queue_fifo_3s() {
        let mut q = ToastQueue::default();
        assert!(q.update(0.0).is_none());
        q.push(&Reward::Xp(XpLine { label: "x".into(), xp: 1 })); // no toast
        q.push(&Reward::LevelUp(2));
        q.push(&Reward::LevelUp(3));
        assert_eq!(q.update(10.0).unwrap().text, "Level 2!");
        assert_eq!(q.update(12.9).unwrap().text, "Level 2!");
        assert_eq!(q.update(13.0).unwrap().text, "Level 3!");
        assert_eq!(q.update(15.9).unwrap().text, "Level 3!");
        assert!(q.update(16.0).is_none());
    }

    #[test]
    fn celebration_deferred_during_song() {
        let mut g = CelebrationGate::default();
        assert!(!g.poll(false), "nothing requested");
        // An achievement unlocks mid-song: the toast is queued at once, the light show waits.
        let rewards = vec![Reward::Achievement(&all_achievements()[0])];
        let mut q = ToastQueue::default();
        q.push_all(&rewards);
        assert!(wants_celebration(&rewards));
        g.request();
        assert!(q.update(0.0).is_some(), "toast is not held back by the song");
        assert!(!g.poll(true));
        assert!(!g.poll(true));
        assert!(g.poll(false), "fires once the song has ended");
        assert!(!g.poll(false), "only once");
        assert!(!wants_celebration(&[Reward::Streak(StreakNote::FreezeEarned)]));
    }
}
