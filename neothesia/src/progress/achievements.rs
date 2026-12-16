//! Achievement definitions and unlock rules. Pure: driven by a `Stats` counter bag.

use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AchGroup {
    Learning,
    Habit,
    Skill,
    Growth,
    Explorer,
}

impl AchGroup {
    pub const ALL: [AchGroup; 5] = [
        AchGroup::Learning,
        AchGroup::Habit,
        AchGroup::Skill,
        AchGroup::Growth,
        AchGroup::Explorer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AchGroup::Learning => "Learning",
            AchGroup::Habit => "Habit",
            AchGroup::Skill => "Skill",
            AchGroup::Growth => "Growth",
            AchGroup::Explorer => "Explorer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementDef {
    pub id: &'static str,
    pub group: AchGroup,
    pub name: &'static str,
    pub description: &'static str,
    pub hidden: bool,
    pub xp: u32,
    /// Shown as "n/goal" when set (countable achievements).
    pub goal: Option<u32>,
    /// Counter in `Stats` that must reach `need`.
    pub stat: &'static str,
    pub need: u32,
}

/// Named counters the rules need (lessons_finished, songs_played, level, ...). Counters only
/// ever grow, except `set` for values that are maxima.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    counters: BTreeMap<String, u32>,
}

impl Stats {
    pub fn get(&self, name: &str) -> u32 {
        self.counters.get(name).copied().unwrap_or(0)
    }

    pub fn add(&mut self, name: &str, n: u32) {
        let v = self.counters.entry(name.to_string()).or_insert(0);
        *v = v.saturating_add(n);
    }

    /// Keep the maximum seen.
    pub fn raise(&mut self, name: &str, value: u32) {
        let v = self.counters.entry(name.to_string()).or_insert(0);
        *v = (*v).max(value);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &u32)> {
        self.counters.iter()
    }
}

#[allow(clippy::too_many_arguments)]
const fn d(
    id: &'static str,
    group: AchGroup,
    name: &'static str,
    description: &'static str,
    hidden: bool,
    xp: u32,
    countable: bool,
    stat: &'static str,
    need: u32,
) -> AchievementDef {
    AchievementDef {
        id,
        group,
        name,
        description,
        hidden,
        xp,
        goal: if countable { Some(need) } else { None },
        stat,
        need,
    }
}

use AchGroup::*;

static ALL: [AchievementDef; 31] = [
    d("first_lesson", Learning, "First Steps", "Finish your first lesson", false, 50, false, "lessons_finished", 1),
    d("first_three_star", Learning, "Triple Shine", "Earn 3 stars on a lesson", false, 50, false, "three_star_lessons", 1),
    d("unit_1", Learning, "Unit Complete", "Finish a unit", false, 100, false, "units_done", 1),
    d("units_3", Learning, "On a Roll", "Finish 3 units", false, 200, true, "units_done", 3),
    d("first_course", Learning, "Graduate", "Finish a whole course", false, 300, false, "courses_done", 1),
    d("reviews_10", Learning, "Keeping It Fresh", "Complete 10 reviews", false, 100, true, "reviews", 10),
    d("streak_3", Habit, "Getting Started", "Reach a 3-day streak", false, 50, false, "best_streak", 3),
    d("streak_7", Habit, "One Week", "Reach a 7-day streak", false, 100, false, "best_streak", 7),
    d("streak_30", Habit, "Dedicated", "Reach a 30-day streak", false, 200, false, "best_streak", 30),
    d("streak_100", Habit, "Unstoppable", "Reach a 100-day streak", false, 300, false, "best_streak", 100),
    d("first_practice", Habit, "Daily Routine", "Finish Today's practice", false, 50, false, "practice_done", 1),
    d("week_5_days", Habit, "Busy Week", "Practise on 5 days in one week", false, 100, true, "best_week_days", 5),
    d("freeze_used", Habit, "Safety Net", "Use a streak freeze", true, 50, false, "freeze_used", 1),
    d("first_perfect", Skill, "Flawless", "A perfect run: every note hit, timed, at least 50 notes", false, 200, false, "perfect_runs", 1),
    d("note_streak_50", Skill, "In the Zone", "Hit 50 notes in a row", false, 100, false, "best_note_streak", 50),
    d("note_streak_100", Skill, "On Fire", "Hit 100 notes in a row", false, 200, false, "best_note_streak", 100),
    d("fullspeed_95", Skill, "Full Speed", "95% at full speed on a song with 200+ notes", false, 200, false, "full_speed_95", 1),
    d("chord_star", Skill, "Chord Master", "Earn 3 stars on a chord lesson", false, 100, false, "chord_three_star", 1),
    d("first_improve", Growth, "Getting Better", "Improve a tricky passage", false, 100, false, "passages_improved", 1),
    d("improve_5", Growth, "Passage Polisher", "Improve 5 tricky passages", false, 200, true, "passages_improved", 5),
    d("tag_cleared", Growth, "Weakness Defeated", "A weak technique is no longer weak", true, 200, false, "weak_tags_cleared", 1),
    d("level_5", Growth, "Level 5", "Reach level 5", false, 50, false, "level", 5),
    d("level_10", Growth, "Level 10", "Reach level 10", false, 100, false, "level", 10),
    d("level_25", Growth, "Level 25", "Reach level 25", false, 300, false, "level", 25),
    d("songs_10", Explorer, "Song Sampler", "Play 10 different songs", false, 100, true, "songs_played", 10),
    d("songs_50", Explorer, "Repertoire", "Play 50 different songs", false, 200, true, "songs_played", 50),
    d("use_lumi", Explorer, "Lit Up", "Play with a LUMI", false, 50, false, "used_lumi", 1),
    d("use_mic", Explorer, "Acoustic", "Play with the microphone", false, 50, false, "used_microphone", 1),
    d("import_bank", Explorer, "Sound Collector", "Import a piano sound bank", false, 50, false, "used_importedbank", 1),
    d("freeplay_10", Explorer, "Free Spirit", "Play Freeplay for 10 minutes in total", true, 100, false, "freeplay_secs", 600),
    d("night_owl", Explorer, "Night Owl", "Play between midnight and 4 am", true, 50, false, "night_play", 1),
];

pub fn all_achievements() -> &'static [AchievementDef] {
    &ALL
}

fn met(def: &AchievementDef, stats: &Stats) -> bool {
    stats.get(def.stat) >= def.need
}

/// Achievements whose condition holds and that are not unlocked yet.
pub fn newly_unlocked(stats: &Stats, unlocked: &HashSet<&str>) -> Vec<&'static AchievementDef> {
    ALL.iter()
        .filter(|a| !unlocked.contains(a.id) && met(a, stats))
        .collect()
}

/// (done, goal) for countable achievements, clamped to the goal.
pub fn progress_of(def: &AchievementDef, stats: &Stats) -> Option<(u32, u32)> {
    def.goal.map(|g| (stats.get(def.stat).min(g), g))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn achievements_list_shape() {
        let all = all_achievements();
        assert!((28..=34).contains(&all.len()));
        let ids: HashSet<_> = all.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), all.len());
        for g in AchGroup::ALL {
            assert!(all.iter().any(|a| a.group == g), "{g:?}");
        }
        assert!(all.iter().filter(|a| a.hidden).count() >= 3);
        assert!(all.iter().all(|a| [50, 100, 200, 300].contains(&a.xp)));
    }

    #[test]
    fn unlock_once() {
        let mut stats = Stats::default();
        let mut have: HashSet<&str> = HashSet::new();
        assert!(newly_unlocked(&stats, &have).is_empty());
        stats.add("lessons_finished", 1);
        let n = newly_unlocked(&stats, &have);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].id, "first_lesson");
        have.insert(n[0].id);
        assert!(newly_unlocked(&stats, &have).is_empty());
    }

    #[test]
    fn countable_progress() {
        let mut stats = Stats::default();
        stats.add("songs_played", 7);
        let def = all_achievements().iter().find(|a| a.id == "songs_10").unwrap();
        assert_eq!(progress_of(def, &stats), Some((7, 10)));
        stats.add("songs_played", 9);
        assert_eq!(progress_of(def, &stats), Some((10, 10)));
        let hidden = all_achievements().iter().find(|a| a.id == "night_owl").unwrap();
        assert_eq!(progress_of(hidden, &stats), None);
    }
}
