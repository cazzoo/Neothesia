//! Page history behind the header's back button and Escape.
//!
//! Every top-level page (Library, a song, Courses, Today's practice, Profile, Settings,
//! Free Play) can describe itself as a [`Route`]. When the player moves on, the page they
//! leave is pushed; Back pops it, or goes to the Library when nothing is left. Screens a
//! player passes through (playing, score, lesson cards, mic calibration) are not pages:
//! they push nothing, so leaving them returns to the page the run started from.

use crate::song::Song;

/// A page that Back can return to.
#[derive(Debug, Clone)]
pub enum Route {
    Library,
    /// Song details (mode choice, Start session).
    Song(Box<Song>),
    /// Course list, or one course's lesson path when `course` is set.
    Courses { course: Option<String> },
    Practice,
    Community,
    Profile,
    Settings,
    FreePlay(Option<Box<Song>>),
}

/// What makes two routes the same page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteKey {
    Library,
    Song(String),
    Courses(Option<String>),
    Practice,
    Community,
    Profile,
    Settings,
    FreePlay,
}

/// Identity of a song page: its file path, else its name.
pub fn song_key(song: &Song) -> String {
    song.path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| song.file.name.clone())
}

impl Route {
    pub fn key(&self) -> RouteKey {
        match self {
            Route::Library => RouteKey::Library,
            Route::Song(s) => RouteKey::Song(song_key(s)),
            Route::Courses { course } => RouteKey::Courses(course.clone()),
            Route::Practice => RouteKey::Practice,
            Route::Community => RouteKey::Community,
            Route::Profile => RouteKey::Profile,
            Route::Settings => RouteKey::Settings,
            Route::FreePlay(_) => RouteKey::FreePlay,
        }
    }
}

/// Something with a page identity; lets [`History`] be tested without songs.
pub trait Page {
    type Key: PartialEq;
    fn page_key(&self) -> Self::Key;
}

impl Page for Route {
    type Key = RouteKey;
    fn page_key(&self) -> RouteKey {
        self.key()
    }
}

/// Pages left behind, most recent last. Bounded: the oldest entries are dropped.
pub struct History<P: Page> {
    stack: Vec<P>,
    cap: usize,
}

impl<P: Page> Default for History<P> {
    fn default() -> Self {
        Self::with_capacity(32)
    }
}

impl<P: Page> History<P> {
    pub fn with_capacity(cap: usize) -> Self {
        Self { stack: Vec::new(), cap: cap.max(1) }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// The player leaves `from` for the page `to` (`None`: a screen that is not a page,
    /// such as playing a song). `from` is remembered unless it is no page, the same page as
    /// `to`, or already the most recent entry.
    pub fn leave(&mut self, from: Option<P>, to: Option<&P::Key>) {
        let Some(from) = from else { return };
        let key = from.page_key();
        if to == Some(&key) || self.stack.last().is_some_and(|top| top.page_key() == key) {
            return;
        }
        if self.stack.len() == self.cap {
            self.stack.remove(0);
        }
        self.stack.push(from);
    }

    /// The page Back leads to from `current`: the most recent entry that is not `current`
    /// itself. `None` means the history is empty (the caller shows the Library).
    pub fn back(&mut self, current: Option<&P::Key>) -> Option<P> {
        while let Some(p) = self.stack.pop() {
            if current != Some(&p.page_key()) {
                return Some(p);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct P(&'static str);

    impl Page for P {
        type Key = &'static str;
        fn page_key(&self) -> &'static str {
            self.0
        }
    }

    fn back(h: &mut History<P>, current: &'static str) -> Option<&'static str> {
        h.back(Some(&current)).map(|p| p.0)
    }

    #[test]
    fn route_community_key() {
        assert_eq!(Route::Community.key(), RouteKey::Community);
        assert_ne!(Route::Community.key(), Route::Profile.key());
    }

    #[test]
    fn back_returns_previous_pages_then_nothing() {
        let mut h = History::default();
        h.leave(Some(P("library")), Some(&"song"));
        h.leave(Some(P("song")), Some(&"courses"));
        assert_eq!(back(&mut h, "courses"), Some("song"));
        assert_eq!(back(&mut h, "song"), Some("library"));
        assert_eq!(back(&mut h, "library"), None, "empty history: caller shows Library");
    }

    #[test]
    fn screens_that_are_not_pages_are_skipped() {
        // Song page -> playing -> score: Back from the score is the song page.
        let mut h = History::default();
        h.leave(Some(P("library")), Some(&"song"));
        h.leave(Some(P("song")), None); // start session
        h.leave(None, None); // playing -> score
        h.leave(None, None); // score -> play again
        assert_eq!(h.back(None).map(|p| p.0), Some("song"));
    }

    #[test]
    fn same_page_is_not_pushed() {
        let mut h = History::default();
        h.leave(Some(P("library")), Some(&"library")); // active tab clicked
        assert_eq!(h.len(), 0);
        h.leave(Some(P("song")), Some(&"courses"));
        h.leave(Some(P("song")), Some(&"profile"));
        assert_eq!(h.len(), 1, "no duplicate of the most recent entry");
    }

    #[test]
    fn back_skips_entries_for_the_current_page() {
        // The song page was pushed when a run started; the run's exit reopened it directly.
        let mut h = History::default();
        h.leave(Some(P("library")), Some(&"song"));
        h.leave(Some(P("song")), None);
        assert_eq!(back(&mut h, "song"), Some("library"));
    }

    #[test]
    fn history_is_bounded() {
        let mut h = History::with_capacity(3);
        for p in ["a", "b", "c", "d"] {
            h.leave(Some(P(p)), Some(&"x"));
        }
        assert_eq!(h.len(), 3);
        assert_eq!(back(&mut h, "x"), Some("d"));
        assert_eq!(back(&mut h, "x"), Some("c"));
        assert_eq!(back(&mut h, "x"), Some("b"));
        assert_eq!(back(&mut h, "x"), None);
    }
}
