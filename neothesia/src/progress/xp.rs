//! XP and level rules.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XpLine {
    pub label: String,
    pub xp: u32,
}

fn line(label: &str, xp: u32) -> XpLine {
    XpLine {
        label: label.to_string(),
        xp,
    }
}

/// Soft anti-grind multiplier given plays of this song already made today.
pub fn grind_factor(plays_today_before: u32) -> f32 {
    match plays_today_before {
        0..=2 => 1.0,
        3..=5 => 0.5,
        _ => 0.25,
    }
}

pub struct RunXpInput {
    pub song_key: String,
    pub timed: bool,
    pub active_secs: f32,
    pub notes_hit: u32,
}

/// Lessons and drills are exempt from the anti-grind factor.
pub fn is_exempt_key(song_key: &str) -> bool {
    song_key.starts_with("lesson:") || song_key.starts_with("drill:")
}

/// Runs shorter than 30 s of active play are not a play.
pub fn counts_as_play(active_secs: f32) -> bool {
    active_secs >= 30.0
}

pub fn run_xp(run: &RunXpInput, plays_today_before: u32, first_run_today: bool) -> Vec<XpLine> {
    let factor = if is_exempt_key(&run.song_key) {
        1.0
    } else {
        grind_factor(plays_today_before)
    };
    let mode = if run.timed { 1.0 } else { 0.5 };
    let mut out = Vec::new();
    let mut time = (run.active_secs.max(0.0) / 10.0 * mode * factor).round() as u32;
    let notes = (run.notes_hit as f32 / 20.0 * factor).round() as u32;
    // A real play (it had hits, since it was reported) never earns nothing.
    if counts_as_play(run.active_secs) && time + notes == 0 {
        time = 1;
    }
    if time > 0 {
        out.push(line("Play time", time));
    }
    if notes > 0 {
        out.push(line("Notes hit", notes));
    }
    if first_run_today {
        out.push(line("First play of the day", 25));
    }
    out
}

pub fn lesson_xp(stars: u8, previous_best: u8, is_review: bool) -> Vec<XpLine> {
    let mut out = Vec::new();
    let new_stars = stars.saturating_sub(previous_best) as u32;
    if new_stars > 0 {
        out.push(line("New stars", new_stars * 20));
    }
    if is_review && stars >= 1 {
        out.push(line("Review", 10));
    }
    out
}

/// XP needed to go from `level` to `level + 1`.
pub fn level_cost(level: u32) -> u32 {
    (100 + 50 * level.max(1).saturating_sub(1)).min(1000)
}

/// (level, xp into level, cost of this level) for a lifetime XP total.
pub fn level_for(total_xp: u64) -> (u32, u32, u32) {
    let mut level = 1u32;
    let mut rest = total_xp;
    loop {
        let cost = level_cost(level);
        if rest < cost as u64 {
            return (level, rest as u32, cost);
        }
        rest -= cost as u64;
        level += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(key: &str, timed: bool, secs: f32, hits: u32) -> RunXpInput {
        RunXpInput {
            song_key: key.into(),
            timed,
            active_secs: secs,
            notes_hit: hits,
        }
    }
    fn total(lines: &[XpLine]) -> u32 {
        lines.iter().map(|l| l.xp).sum()
    }

    #[test]
    fn level_cost_curve() {
        assert_eq!(level_cost(1), 100);
        assert_eq!(level_cost(2), 150);
        assert_eq!(level_cost(18), 950);
        assert_eq!(level_cost(19), 1000);
        assert_eq!(level_cost(50), 1000);
    }

    #[test]
    fn level_for_boundaries() {
        assert_eq!(level_for(0), (1, 0, 100));
        assert_eq!(level_for(100), (2, 0, 150));
        assert_eq!(level_for(249), (2, 149, 150));
        assert_eq!(level_for(250), (3, 0, 200));
    }

    #[test]
    fn run_xp_timed_vs_learn() {
        let t = run_xp(&input("song", true, 60.0, 40), 0, false);
        assert_eq!((t[0].xp, t[1].xp), (6, 2));
        let u = run_xp(&input("song", false, 60.0, 40), 0, false);
        assert_eq!((u[0].xp, u[1].xp), (3, 2));
    }

    #[test]
    fn grind_floor_never_zero() {
        let mut last = u32::MAX;
        for plays in 0..10u32 {
            let xp = total(&run_xp(&input("song", true, 60.0, 40), plays, false));
            assert!(xp > 0, "play {} earned 0", plays + 1);
            assert!(xp <= last);
            last = xp;
        }
        assert_eq!(grind_factor(6), 0.25);
        assert_eq!(grind_factor(9), 0.25);
        assert_eq!(grind_factor(3), 0.5);
        // 7th play of a 240 s run: exactly 25 %.
        assert_eq!(total(&run_xp(&input("song", true, 240.0, 0), 6, false)), 6);
    }

    #[test]
    fn short_real_plays_earn_something() {
        // 7th play of a 35 s timed run, and Learn mode at 60 s on the 7th play.
        assert!(total(&run_xp(&input("song", true, 35.0, 0), 6, false)) > 0);
        assert!(total(&run_xp(&input("song", false, 60.0, 0), 6, false)) > 0);
        assert!(total(&run_xp(&input("song", false, 30.0, 3), 20, false)) > 0);
    }

    #[test]
    fn exempt_keys_full_xp() {
        assert!(is_exempt_key("lesson:a:b"));
        assert!(is_exempt_key("drill:x"));
        assert!(!is_exempt_key("song:x"));
        let full = total(&run_xp(&input("lesson:a:b", true, 60.0, 40), 20, false));
        assert_eq!(full, 8);
        assert_eq!(total(&run_xp(&input("drill:x", true, 60.0, 40), 20, false)), 8);
    }

    #[test]
    fn first_run_bonus_25() {
        let with = total(&run_xp(&input("song", true, 60.0, 0), 0, true));
        let without = total(&run_xp(&input("song", true, 60.0, 0), 0, false));
        assert_eq!(with - without, 25);
    }

    #[test]
    fn short_run_is_not_a_play() {
        assert!(!counts_as_play(29.9));
        assert!(counts_as_play(30.0));
    }

    #[test]
    fn lesson_xp_only_new_stars() {
        assert_eq!(total(&lesson_xp(3, 1, false)), 40);
        assert_eq!(total(&lesson_xp(2, 2, false)), 0);
        assert_eq!(total(&lesson_xp(1, 1, true)), 10);
        assert_eq!(total(&lesson_xp(0, 0, true)), 0);
    }
}
