//! The app-side LUMI driver: owns one `LumiSession`, turns the playing scene's
//! song view into key lights and octave shifts, and routes SysEx for the one
//! LUMI it drives (the first connected one, in Devices-page order).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use devices::{DeviceEvent, DeviceId, DeviceInfo, DeviceKind, DeviceSettings};
use lumi::factory::{
    factory_brightness, factory_colour_mode, factory_fixed_velocity, factory_octave,
    factory_pressure_sensitivity, factory_strike_sensitivity, ColourMode,
};
use lumi::{LumiSession, SessionState};
use neothesia_core::config::{ColourModeV1, LumiSettingsV1, OctaveModeV1};

use super::{light_frame, LightInputs, OctaveModel, OctavePlanner, UpcomingNote};

/// Octave limits assumed until the device reports its own (SYSEX.txt: -4..+5).
const FALLBACK_LIMITS: (i8, i8) = (-4, 5);
/// After a factory octave command: ask the device for its octave after this long ...
const CONFIRM_REQUEST_AFTER: Duration = Duration::from_millis(300);
/// ... and trust our own target if nothing confirmed it after this long.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(1);
/// Manual mode: how often the device is asked for its octave while a song runs.
const MANUAL_POLL: Duration = Duration::from_secs(1);
/// A jump of the song clock larger than this (seek, loop wrap, speed change) resets the planner.
const SEEK_JUMP: f32 = 0.5;
/// Seconds the "LUMI octave" banner shows before an automatic shift.
pub const SHIFT_ANNOUNCE: f32 = 1.0;
const UNAVAILABLE: &str = "LUMI lights unavailable — notes still work";
const FIRMWARE: &str = "LUMI lights need firmware 1.3 or newer";

/// True when out-of-range misses are to be excused: at least one enabled
/// device and every enabled device is a LUMI (so a note outside its 24 keys
/// cannot be played on any device).
pub fn excuse_out_of_range(devices: &[(DeviceInfo, DeviceSettings, bool)]) -> bool {
    let mut enabled = devices.iter().filter(|(_, s, _)| s.enabled).peekable();
    enabled.peek().is_some() && enabled.all(|(i, _, _)| i.kind == DeviceKind::Lumi)
}

/// Driver-side settings (mapped from the config by the app).
#[derive(Debug, Clone, PartialEq)]
pub struct DriverSettings {
    pub auto_octave: bool,
    /// 0.0..=1.0
    pub brightness: f32,
    /// Seconds a note is dimly shown before it sounds.
    pub lead: f32,
    pub model: OctaveModel,
}

impl Default for DriverSettings {
    fn default() -> Self {
        Self { auto_octave: true, brightness: 1.0, lead: 1.5, model: OctaveModel::default() }
    }
}

impl DriverSettings {
    pub fn from_config(s: &LumiSettingsV1) -> Self {
        Self {
            auto_octave: s.octave_mode == OctaveModeV1::Auto,
            brightness: s.light_brightness.unwrap_or(100).min(100) as f32 / 100.0,
            lead: s.hint_lead_ms.clamp(500, 3000) as f32 / 1000.0,
            model: OctaveModel::default(),
        }
    }
}

/// Factory messages that bring a LUMI from `old` (what it was last given; `None` =
/// nothing yet) to `new`. Only fields that are `Some` in `new` and differ from
/// `old` are pushed: an untouched (`None`) field is never sent.
pub fn settings_messages(old: Option<&LumiSettingsV1>, new: &LumiSettingsV1) -> Vec<Vec<u8>> {
    fn changed<T: PartialEq + Copy>(
        old: Option<&LumiSettingsV1>,
        new: Option<T>,
        f: impl Fn(&LumiSettingsV1) -> Option<T>,
    ) -> Option<T> {
        new.filter(|n| old.and_then(f) != Some(*n))
    }
    let mut out = Vec::new();
    if let Some(m) = changed(old, new.menu_colour_mode, |o| o.menu_colour_mode) {
        out.push(factory_colour_mode(match m {
            ColourModeV1::Rainbow => ColourMode::Rainbow,
            ColourModeV1::Single => ColourMode::Single,
            ColourModeV1::Piano => ColourMode::Piano,
            ColourModeV1::Night => ColourMode::Night,
        }));
    }
    if let Some(b) = changed(old, new.light_brightness, |o| o.light_brightness) {
        out.push(factory_brightness(b));
    }
    if let Some(v) = changed(old, new.strike_sensitivity, |o| o.strike_sensitivity) {
        out.push(factory_strike_sensitivity(v));
    }
    if let Some(v) = changed(old, new.pressure_sensitivity, |o| o.pressure_sensitivity) {
        out.push(factory_pressure_sensitivity(v));
    }
    if let Some(v) = changed(old, new.fixed_velocity, |o| o.fixed_velocity) {
        match v {
            0 => out.push(factory_fixed_velocity(false, 0)[0].clone()),
            v => out.extend(factory_fixed_velocity(true, v)),
        }
    }
    out
}

/// What the playing scene shows right now. `Default` = no song.
#[derive(Debug, Clone, Default)]
pub struct SongView {
    pub now: f32,
    pub lead: f32,
    /// Notes in `[now, now + max(lead, 4 s)]` (plus those sounding now).
    pub notes: Vec<UpcomingNote>,
    pub waiting: Vec<u8>,
    /// `(note, correct, until)` in song time.
    pub flashes: Vec<(u8, bool, f32)>,
}

pub struct LumiDriver {
    /// Connected LUMIs, Devices-page order (by name, then id).
    lumis: Vec<(String, DeviceId)>,
    active: Option<DeviceId>,
    start_time: Option<Instant>,
    session: Option<LumiSession>,
    settings: DriverSettings,
    song_active: bool,
    planner: Option<OctavePlanner>,
    planner_limits: (i8, i8),
    /// Octave we commanded and trust over the device's reports until it confirms.
    forced_octave: Option<i8>,
    /// `(sent at, octave requested yet)` while a commanded octave awaits confirmation.
    awaiting: Option<(Instant, bool)>,
    /// The LUMI's own octave before we shifted it (restored when the song ends).
    initial_octave: Option<i8>,
    octave_changed: bool,
    last_poll: Option<Instant>,
    last_view_now: Option<f32>,
    pending_dir: Option<i8>,
    manual_hint: Option<i8>,
    incoming: Vec<Vec<u8>>,
    /// Factory messages (settings pushes) queued for specific LUMIs.
    factory_out: Vec<(DeviceId, Vec<u8>)>,
    configs: HashMap<DeviceId, LumiSettingsV1>,
    pushed: HashMap<DeviceId, LumiSettingsV1>,
    notice: Option<String>,
    notice_given: bool,
    /// endAPIMode of a replaced session, sent by the next update.
    flushed: Vec<(DeviceId, Vec<u8>)>,
    /// Start of a running celebration light show (between songs only).
    celebration: Option<Instant>,
}

impl Default for LumiDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl LumiDriver {
    pub fn new() -> Self {
        Self {
            lumis: Vec::new(),
            active: None,
            start_time: None,
            session: None,
            settings: DriverSettings::default(),
            song_active: false,
            planner: None,
            planner_limits: FALLBACK_LIMITS,
            forced_octave: None,
            awaiting: None,
            initial_octave: None,
            octave_changed: false,
            last_poll: None,
            last_view_now: None,
            pending_dir: None,
            manual_hint: None,
            incoming: Vec::new(),
            factory_out: Vec::new(),
            configs: HashMap::new(),
            pushed: HashMap::new(),
            notice: None,
            notice_given: false,
            flushed: Vec::new(),
            celebration: None,
        }
    }

    pub fn settings(&self) -> &DriverSettings {
        &self.settings
    }

    /// Set (or clear) the stored settings of a LUMI. Connected LUMIs get the changed
    /// values pushed on the next `update`; nothing is pushed for a device without settings.
    pub fn set_config(&mut self, id: &DeviceId, s: Option<LumiSettingsV1>) {
        match s {
            Some(s) => {
                self.configs.insert(id.clone(), s.clamped());
            }
            None => {
                self.configs.remove(id);
                self.pushed.remove(id);
            }
        }
        self.refresh_settings();
    }

    fn refresh_settings(&mut self) {
        self.settings = self
            .lumis
            .first()
            .and_then(|(_, id)| self.configs.get(id))
            .map(DriverSettings::from_config)
            .unwrap_or_default();
        let connected: Vec<DeviceId> = self.lumis.iter().map(|(_, id)| id.clone()).collect();
        self.pushed.retain(|id, _| connected.contains(id));
        for id in connected {
            let Some(new) = self.configs.get(&id) else { continue };
            for msg in settings_messages(self.pushed.get(&id), new) {
                self.factory_out.push((id.clone(), msg));
            }
            self.pushed.insert(id, new.clone());
        }
    }

    /// Replace the list of drivable LUMIs from the device list: connected and enabled only.
    pub fn sync(&mut self, devices: &[(DeviceInfo, DeviceSettings, bool)]) {
        self.lumis = devices
            .iter()
            .filter(|(i, s, connected)| i.kind == DeviceKind::Lumi && s.enabled && *connected)
            .map(|(i, _, _)| (i.name.clone(), i.id.clone()))
            .collect();
        self.lumis.sort_by(|a, b| (&a.0, &a.1 .0).cmp(&(&b.0, &b.1 .0)));
        self.after_devices_changed();
        self.refresh_settings();
    }

    pub fn on_device_event(&mut self, ev: &DeviceEvent) {
        match ev {
            DeviceEvent::Connected(info) if info.kind == DeviceKind::Lumi => {
                if !self.lumis.iter().any(|(_, id)| *id == info.id) {
                    self.lumis.push((info.name.clone(), info.id.clone()));
                    self.lumis.sort_by(|a, b| (&a.0, &a.1 .0).cmp(&(&b.0, &b.1 .0)));
                }
                self.after_devices_changed();
                self.refresh_settings();
            }
            DeviceEvent::Disconnected(id) => {
                self.lumis.retain(|(_, l)| l != id);
                self.pushed.remove(id);
                self.refresh_settings();
                // The active session is kept: it goes Lost by itself and
                // re-handshakes if the same device returns.
            }
            DeviceEvent::SysEx { device, bytes } if self.active.as_ref() == Some(device) => {
                self.incoming.push(bytes.clone());
            }
            _ => {}
        }
    }

    fn after_devices_changed(&mut self) {
        // A LUMI appeared mid-song and nothing is driven yet.
        if self.song_active && self.session.is_none() {
            if let Some(now) = self.start_time {
                self.start_session(now);
            }
        }
    }

    fn start_session(&mut self, now: Instant) {
        let Some((name, id)) = self.lumis.first().cloned() else { return };
        super::panic_hook::set_target(Some(name));
        let mut s = LumiSession::new(0);
        s.start(now);
        self.session = Some(s);
        self.active = Some(id);
        self.planner = None;
        self.pending_dir = None;
        self.forced_octave = None;
        self.awaiting = None;
        self.initial_octave = None;
        self.octave_changed = false;
        self.last_poll = None;
        self.last_view_now = None;
    }

    /// Queue the factory command that puts the LUMI back on the octave it had
    /// before this song, if we shifted it.
    fn restore_octave(&mut self, id: &DeviceId) {
        if let (true, Some(initial)) = (self.octave_changed, self.initial_octave) {
            self.factory_out.push((id.clone(), factory_octave(initial)));
        }
        self.octave_changed = false;
    }

    pub fn begin_song(&mut self, now: Instant) {
        self.celebration = None;
        self.song_active = true;
        self.start_time = Some(now);
        self.notice_given = false;
        // Finish a previous run first: its endAPIMode must not be lost to the restart.
        if let (Some(mut old), Some(id)) = (self.session.take(), self.active.take()) {
            self.restore_octave(&id);
            old.end(now);
            let msgs = old.poll(now, &[]);
            self.flushed.extend(msgs.into_iter().map(|m| (id.clone(), m)));
            super::panic_hook::set_target(None);
        }
        self.start_session(now);
    }

    pub fn end_song(&mut self, now: Instant) {
        self.celebration = None;
        self.song_active = false;
        self.start_time = None;
        self.pending_dir = None;
        self.manual_hint = None;
        self.awaiting = None;
        self.forced_octave = None;
        if let Some(id) = self.active.clone() {
            self.restore_octave(&id);
        }
        if let Some(s) = &mut self.session {
            s.end(now);
        }
    }

    /// Start a short rainbow sweep (level-up, achievement). Only between songs and only when
    /// a LUMI is connected; false otherwise. The main loop feeds it through `celebration_view`.
    pub fn celebrate(&mut self, now: Instant) -> bool {
        if self.song_active || self.celebration.is_some() || self.lumis.is_empty() {
            return false;
        }
        self.begin_song(now);
        self.celebration = Some(now);
        true
    }

    /// The view to light while a celebration runs; `None` when there is none (it ends itself).
    pub fn celebration_view(&mut self, now: Instant) -> Option<SongView> {
        let start = self.celebration?;
        let t = now.saturating_duration_since(start).as_secs_f32();
        if t >= CELEBRATION_SECS {
            self.end_song(now);
            return None;
        }
        let (lo, hi) = self.range().unwrap_or((48, 71));
        Some(SongView {
            now: t,
            lead: 0.0,
            notes: celebration_notes(lo, hi),
            waiting: Vec::new(),
            flashes: Vec::new(),
        })
    }

    /// Low and high MIDI note of the LUMI's 24 keys, once the LUMI is lighting.
    pub fn range(&self) -> Option<(u8, u8)> {
        if !self.lights_available() {
            return None;
        }
        let lo = range_low(self.current_octave(), self.settings.model);
        let hi = lo + super::lights::KEY_COUNT as i32 - 1;
        (lo >= 0 && hi <= 127).then_some((lo as u8, hi as u8))
    }

    /// Song-light window lead (seconds), from the LUMI settings.
    pub fn lead(&self) -> f32 {
        self.settings.lead
    }

    /// A session exists and a song is running: the scene should feed `SongView`s.
    pub fn is_driving(&self) -> bool {
        self.song_active && self.session.is_some()
    }

    /// Direction (+1 up / -1 down) of the automatic shift announced right now.
    pub fn pending_shift(&self) -> Option<i8> {
        self.pending_dir
    }

    /// Manual mode: direction of the next note outside the range.
    pub fn out_of_range_hint(&self) -> Option<i8> {
        self.manual_hint
    }

    pub fn lights_available(&self) -> bool {
        self.song_active
            && matches!(
                self.session.as_ref().map(LumiSession::state),
                Some(SessionState::Ready)
            )
    }

    /// Octave the LUMI is on: our own command until the device confirms it,
    /// else the device's report, else 0.
    pub fn current_octave(&self) -> i8 {
        effective_octave(self.forced_octave, self.session.as_ref())
    }

    /// True when `note` has no key at the current LUMI octave.
    pub fn out_of_range(&self, note: u8) -> bool {
        super::key_for_note(note, self.current_octave(), self.settings.model).is_none()
    }

    /// A one-shot message for the toast, if the LUMI became unusable.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// Run every frame. Returns the SysEx messages to send, each to its device.
    pub fn update(&mut self, now: Instant, song: &SongView) -> Vec<(DeviceId, Vec<u8>)> {
        let mut flushed = std::mem::take(&mut self.flushed);
        flushed.extend(std::mem::take(&mut self.factory_out));
        let Some(id) = self.active.clone() else {
            self.incoming.clear();
            return flushed;
        };
        let incoming = std::mem::take(&mut self.incoming);
        let mut out: Vec<Vec<u8>> = Vec::new();

        if let Some(session) = &mut self.session {
            if self.song_active {
                let reported = session.octave();
                if self.initial_octave.is_none() && self.forced_octave.is_none() {
                    self.initial_octave = reported.map(|(v, _, _)| v);
                }
                // Confirmation of a commanded octave: the device reports it, or we give up waiting.
                if let Some(target) = self.forced_octave {
                    if reported.is_some_and(|(v, _, _)| v == target) {
                        self.forced_octave = None;
                        self.awaiting = None;
                    } else if let Some((since, requested)) = self.awaiting {
                        let waited = now.saturating_duration_since(since);
                        if waited >= CONFIRM_TIMEOUT {
                            self.awaiting = None; // trust our target from here on
                        } else if !requested && waited >= CONFIRM_REQUEST_AFTER {
                            session.request_octave();
                            self.awaiting = Some((since, true));
                        }
                    }
                }
                let octave = effective_octave(self.forced_octave, Some(&*session));
                let limits = session.octave().map_or(FALLBACK_LIMITS, |(_, lo, hi)| (lo, hi));
                self.manual_hint = None;

                // Seek / loop wrap / speed change: forget the plan made for the old passage.
                if self.last_view_now.is_some_and(|t| (song.now - t).abs() > SEEK_JUMP) {
                    if let Some(p) = &mut self.planner {
                        p.reset();
                    }
                    self.pending_dir = None;
                }
                self.last_view_now = Some(song.now);

                if self.settings.auto_octave {
                    if self.planner.is_none() || self.planner_limits != limits {
                        self.planner = Some(OctavePlanner::new(limits.0, limits.1));
                        self.planner_limits = limits;
                    }
                    if let Some(p) = &mut self.planner {
                        // plan() must run every frame (tracks sounding notes).
                        if let Some(target) = p.plan(song.now, octave, &song.notes) {
                            self.pending_dir = Some((target - octave).signum());
                        }
                        if let Some(target) = p.due(song.now) {
                            if self.initial_octave.is_none() {
                                self.initial_octave = Some(reported.map_or(0, |(v, _, _)| v));
                            }
                            session.set_octave(target);
                            self.octave_changed = true;
                            self.forced_octave = Some(target);
                            self.awaiting = Some((now, false));
                            self.pending_dir = None;
                        }
                    }
                } else {
                    self.pending_dir = None;
                    // The octave buttons are on the device: ask for its octave once a second.
                    if matches!(session.state(), SessionState::Ready)
                        && self.last_poll.is_none_or(|t| now.saturating_duration_since(t) >= MANUAL_POLL)
                    {
                        session.request_octave();
                        self.last_poll = Some(now);
                    }
                    let low = range_low(octave, self.settings.model);
                    self.manual_hint = song
                        .notes
                        .iter()
                        .filter(|n| n.end > song.now)
                        .filter(|n| super::key_for_note(n.note, octave, self.settings.model).is_none())
                        .min_by(|a, b| a.start.total_cmp(&b.start))
                        .map(|n| if (n.note as i32) < low { -1 } else { 1 });
                }

                let frame = light_frame(
                    &LightInputs {
                        now: song.now,
                        lead: song.lead,
                        brightness: self.settings.brightness,
                        notes: &song.notes,
                        waiting_for: &song.waiting,
                        flashes: &song.flashes,
                    },
                    octave,
                    self.settings.model,
                );
                session.set_keys(frame);
            }
            out.extend(session.poll(now, &incoming));

            match session.state() {
                SessionState::Failed(why) if !self.notice_given => {
                    self.notice_given = true;
                    self.notice =
                        Some(if why == "firmware" { FIRMWARE } else { UNAVAILABLE }.to_string());
                }
                SessionState::Lost if self.song_active && !self.notice_given => {
                    self.notice_given = true;
                    self.notice = Some(UNAVAILABLE.to_string());
                }
                _ => {}
            }
            if !self.song_active && matches!(session.state(), SessionState::Ended | SessionState::Failed(_)) && out.is_empty() {
                // endAPIMode (if any) has been flushed; release the session.
                // The program renderer forces the menu brightness to 100 on init: put the user's back.
                let brightness = self.configs.get(&id).and_then(|c| c.light_brightness);
                if let (SessionState::Ended, Some(b)) = (session.state(), brightness) {
                    flushed.push((id.clone(), factory_brightness(b)));
                }
                self.session = None;
                self.active = None;
                super::panic_hook::set_target(None);
            }
        }
        flushed.extend(out.into_iter().map(|m| (id.clone(), m)));
        flushed
    }
}

/// Length of the celebration light show.
pub const CELEBRATION_SECS: f32 = 1.5;

/// Hue 0..1 to a fully saturated RGB colour.
fn rainbow(h: f32) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// A rainbow sweeping up the keys `lo..=hi`: each key lights for 0.3 s, 0.04 s after the last.
pub fn celebration_notes(lo: u8, hi: u8) -> Vec<UpcomingNote> {
    let count = (hi.saturating_sub(lo) as usize + 1).min(24);
    (0..count)
        .map(|i| {
            let start = i as f32 * 0.04;
            UpcomingNote {
                note: lo + i as u8,
                start,
                end: start + 0.3,
                colour: rainbow(i as f32 / count as f32),
            }
        })
        .collect()
}

/// Playback speed as used to turn song seconds into real seconds (never 0).
pub fn clamp_speed(speed: f32) -> f32 {
    speed.max(0.05)
}

/// Notes in song seconds to the driver's clock, which runs in real seconds
/// (so lead, windows, gaps and banners are "at current speed").
pub fn notes_to_real_time(notes: Vec<UpcomingNote>, speed: f32) -> Vec<UpcomingNote> {
    let speed = clamp_speed(speed);
    notes
        .into_iter()
        .map(|n| UpcomingNote { start: n.start / speed, end: n.end / speed, ..n })
        .collect()
}

/// Lowest MIDI note of the LUMI's keys at `octave`.
fn range_low(octave: i8, model: OctaveModel) -> i32 {
    super::lights::BASE_NOTE
        + match model {
            OctaveModel::NotesIncludeShift => 12 * octave as i32,
            OctaveModel::NotesFixed => 0,
        }
}

fn effective_octave(forced: Option<i8>, session: Option<&LumiSession>) -> i8 {
    forced
        .or_else(|| session.and_then(LumiSession::octave).map(|(v, _, _)| v))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn celebration_is_short_rainbow() {
        let notes = celebration_notes(48, 71);
        assert_eq!(notes.len(), 24);
        assert!(notes.iter().all(|n| n.end <= CELEBRATION_SECS));
        assert_eq!(notes[0].start, 0.0);
        assert_ne!(notes[0].colour, notes[12].colour);
        assert!(CELEBRATION_SECS <= 1.5);
    }
    use super::*;
    use devices::Capabilities;
    use lumi::sim::{Rx, SimDevice};
    use std::time::Duration;

    fn info(name: &str, kind: DeviceKind) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(name.into()),
            name: name.into(),
            kind,
            capabilities: Capabilities { lights: kind == DeviceKind::Lumi, pressure: false },
        }
    }

    struct Harness {
        driver: LumiDriver,
        sims: Vec<(DeviceId, SimDevice)>,
        now: Instant,
    }

    impl Harness {
        fn new(names: &[&str]) -> Self {
            let now = Instant::now();
            let mut driver = LumiDriver::new();
            let mut sims = Vec::new();
            for n in names {
                driver.on_device_event(&DeviceEvent::Connected(info(n, DeviceKind::Lumi)));
                sims.push((DeviceId((*n).into()), SimDevice::new(now)));
            }
            Self { driver, sims, now }
        }

        fn step(&mut self, view: &SongView) {
            self.now += Duration::from_millis(10);
            for (id, sim) in &mut self.sims {
                for f in sim.drain(self.now) {
                    self.driver
                        .on_device_event(&DeviceEvent::SysEx { device: id.clone(), bytes: f });
                }
            }
            for (id, msg) in self.driver.update(self.now, view) {
                if let Some((_, sim)) = self.sims.iter_mut().find(|(i, _)| *i == id) {
                    sim.receive(self.now, &[msg]);
                }
            }
        }

        fn run(&mut self, secs: f32, view: &SongView) {
            for _ in 0..(secs * 100.0) as usize {
                self.step(view);
            }
        }
    }

    #[test]
    fn drives_first_lumi_only() {
        let mut h = Harness::new(&["LUMI B", "LUMI A"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        assert!(h.driver.lights_available());
        let a = &h.sims[1].1;
        let b = &h.sims[0].1;
        assert!(a.count(|r| *r == Rx::Begin) >= 1, "A is driven");
        assert!(b.log.is_empty(), "B never receives anything: {:?}", b.log);
        // SysEx from the second LUMI is ignored
        h.driver.on_device_event(&DeviceEvent::SysEx {
            device: DeviceId("LUMI B".into()),
            bytes: vec![0xF0, 0xF7],
        });
        assert!(h.driver.incoming.is_empty());
    }

    #[test]
    fn end_song_sends_end_api_once() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        assert!(h.driver.lights_available());
        // The handshake itself sends an End before Begin; count from here.
        let before = h.sims[0].1.count(|r| *r == Rx::End);
        h.driver.end_song(h.now);
        h.run(2.0, &SongView::default());
        assert_eq!(h.sims[0].1.count(|r| *r == Rx::End), before + 1);
        assert!(!h.driver.lights_available());
    }

    #[test]
    fn restart_flushes_previous_end_api() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        let before = h.sims[0].1.count(|r| *r == Rx::End);
        h.driver.begin_song(h.now); // no end_song in between
        h.run(3.0, &SongView::default());
        // one flushed endAPIMode of the old run, one from the new handshake
        assert_eq!(h.sims[0].1.count(|r| *r == Rx::End), before + 2);
        assert!(h.driver.lights_available());
    }

    #[test]
    fn failed_session_reports_unavailable() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.sims[0].1.version = Some("1.2.0".into());
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        assert_eq!(h.driver.take_notice().as_deref(), Some(FIRMWARE));
        assert_eq!(h.driver.take_notice(), None, "toast once");

        let mut h = Harness::new(&["LUMI Keys"]);
        h.sims[0].1.unplug();
        h.driver.begin_song(h.now);
        h.run(8.0, &SongView::default());
        assert_eq!(h.driver.take_notice().as_deref(), Some(UNAVAILABLE));
    }

    #[test]
    fn auto_octave_shifts_to_notes() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        // Notes sit in octave +1 (60..84): 75, 78, 80 over the next seconds.
        let notes = vec![
            UpcomingNote { note: 75, start: 1.0, end: 1.5, colour: [255; 3] },
            UpcomingNote { note: 78, start: 2.0, end: 2.5, colour: [255; 3] },
            UpcomingNote { note: 80, start: 3.0, end: 3.5, colour: [255; 3] },
        ];
        let mut saw_pending = false;
        for i in 0..400 {
            let view = SongView { now: i as f32 * 0.01, lead: 1.5, notes: notes.clone(), ..Default::default() };
            h.step(&view);
            saw_pending |= h.driver.pending_shift() == Some(1);
        }
        assert!(saw_pending);
        assert_eq!(h.sims[0].1.octave, 1);
        assert_eq!(h.driver.range(), Some((60, 83)));
    }

    #[test]
    fn excuse_out_of_range_only_when_all_devices_lumi() {
        let s = DeviceSettings { enabled: true, game_sound: true };
        let off = DeviceSettings { enabled: false, game_sound: true };
        let lumi = (info("LUMI Keys", DeviceKind::Lumi), s, true);
        let midi = (info("Piano", DeviceKind::Midi), s, true);
        let midi_off = (info("Piano", DeviceKind::Midi), off, true);
        assert!(!excuse_out_of_range(&[]));
        assert!(excuse_out_of_range(&[lumi.clone()]));
        assert!(!excuse_out_of_range(&[lumi.clone(), midi.clone()]));
        assert!(excuse_out_of_range(&[lumi, midi_off]), "disabled devices do not count");
        assert!(!excuse_out_of_range(&[midi]));
    }

    fn lumi_id() -> DeviceId {
        DeviceId("LUMI Keys".into())
    }

    #[test]
    fn untouched_settings_push_nothing_and_only_the_changed_field_is_sent() {
        let mut h = Harness::new(&["LUMI Keys"]);
        let base = LumiSettingsV1::default();
        h.driver.set_config(&lumi_id(), Some(base.clone()));
        assert!(h.driver.update(h.now, &SongView::default()).is_empty(), "defaults are never pushed");

        // Touching one control pushes only that one.
        let mut changed = base.clone();
        changed.strike_sensitivity = Some(90);
        h.driver.set_config(&lumi_id(), Some(changed.clone()));
        let out = h.driver.update(h.now, &SongView::default());
        assert_eq!(out, vec![(lumi_id(), lumi::factory::factory_strike_sensitivity(90))]);
        assert!(h.driver.update(h.now, &SongView::default()).is_empty(), "nothing more");

        // Another field: again only that one.
        changed.menu_colour_mode = Some(ColourModeV1::Night);
        h.driver.set_config(&lumi_id(), Some(changed.clone()));
        let out = h.driver.update(h.now, &SongView::default());
        assert_eq!(out, vec![(lumi_id(), lumi::factory::factory_colour_mode(ColourMode::Night))]);

        // Fixed velocity on: enable + value; explicit off (Some(0)): only the disable message.
        changed.fixed_velocity = Some(100);
        h.driver.set_config(&lumi_id(), Some(changed.clone()));
        let out: Vec<_> = h.driver.update(h.now, &SongView::default()).into_iter().map(|o| o.1).collect();
        assert_eq!(out, lumi::factory::factory_fixed_velocity(true, 100).to_vec());
        changed.fixed_velocity = Some(0);
        h.driver.set_config(&lumi_id(), Some(changed));
        let out: Vec<_> = h.driver.update(h.now, &SongView::default()).into_iter().map(|o| o.1).collect();
        assert_eq!(out, vec![lumi::factory::factory_fixed_velocity(false, 0)[0].clone()]);
    }

    #[test]
    fn touched_settings_are_pushed_again_after_reconnect() {
        let mut h = Harness::new(&["LUMI Keys"]);
        let s = LumiSettingsV1 {
            light_brightness: Some(70),
            strike_sensitivity: Some(30),
            ..Default::default()
        };
        h.driver.set_config(&lumi_id(), Some(s));
        assert_eq!(h.driver.update(h.now, &SongView::default()).len(), 2);
        h.driver.on_device_event(&DeviceEvent::Disconnected(lumi_id()));
        h.driver.on_device_event(&DeviceEvent::Connected(info("LUMI Keys", DeviceKind::Lumi)));
        assert_eq!(h.driver.update(h.now, &SongView::default()).len(), 2);
    }

    #[test]
    fn brightness_is_pushed_again_after_the_song() {
        let mut h = Harness::new(&["LUMI Keys"]);
        let s = LumiSettingsV1 { light_brightness: Some(40), ..Default::default() };
        h.driver.set_config(&lumi_id(), Some(s));
        h.driver.update(h.now, &SongView::default());
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        h.driver.end_song(h.now);
        let mut sent = Vec::new();
        for _ in 0..200 {
            h.now += Duration::from_millis(10);
            sent.extend(h.driver.update(h.now, &SongView::default()).into_iter().map(|o| o.1));
        }
        let b = lumi::factory::factory_brightness(40);
        assert_eq!(sent.iter().filter(|m| **m == b).count(), 1, "re-pushed once");
        // ... and after endAPIMode (the last message of the run).
        let end_pos = sent.iter().position(|m| *m != b).map(|_| sent.len() - 1);
        assert_eq!(sent.iter().position(|m| *m == b), end_pos);
    }

    const NOTES_IN_OCTAVE_1: [(u8, f32); 3] = [(75, 1.0), (78, 2.0), (80, 3.0)];

    fn octave1_view(t: f32) -> SongView {
        let notes = NOTES_IN_OCTAVE_1
            .iter()
            .map(|&(note, start)| UpcomingNote { note, start, end: start + 0.5, colour: [255; 3] })
            .collect();
        SongView { now: t, lead: 1.5, notes, ..Default::default() }
    }

    /// Plays 8 s of a passage that wants octave +1; returns how often the shift was announced.
    fn play_octave1(h: &mut Harness) -> usize {
        let mut announced = 0;
        let mut was = false;
        for i in 0..800 {
            h.step(&octave1_view(i as f32 * 0.01));
            let now = h.driver.pending_shift().is_some();
            announced += (now && !was) as usize;
            was = now;
        }
        announced
    }

    #[test]
    fn shift_is_announced_once_whether_or_not_the_device_echoes() {
        for (echo, report) in [(true, true), (false, true), (false, false)] {
            let mut h = Harness::new(&["LUMI Keys"]);
            h.sims[0].1.echo_octave_set = echo;
            h.sims[0].1.report_octave = report;
            h.driver.begin_song(h.now);
            h.run(3.0, &SongView::default());
            let announced = play_octave1(&mut h);
            let sets = h.sims[0].1.count(|r| matches!(r, Rx::ConfigSet(4, _)));
            assert_eq!(announced, 1, "echo={echo} report={report}");
            assert_eq!(sets, 1, "one factory command, echo={echo} report={report}");
            assert_eq!(h.sims[0].1.octave, 1);
            assert_eq!(h.driver.current_octave(), 1);
            assert_eq!(h.driver.range(), Some((60, 83)));
        }
    }

    #[test]
    fn driver_uses_its_target_octave_immediately_then_confirms() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.sims[0].1.echo_octave_set = false;
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        // Step until the shift is issued.
        let mut t = 0;
        while h.sims[0].1.count(|r| matches!(r, Rx::ConfigSet(4, _))) == 0 {
            h.step(&octave1_view(t as f32 * 0.01));
            t += 1;
            assert!(t < 800);
        }
        assert_eq!(h.driver.current_octave(), 1, "own target is used at once");
        assert_eq!(h.sims[0].1.count(|r| matches!(r, Rx::ConfigRequest(4))), 0);
        let before = h.sims[0].1.count(|r| matches!(r, Rx::ConfigRequest(4)));
        for _ in 0..40 {
            h.step(&octave1_view(t as f32 * 0.01));
            t += 1;
        }
        assert_eq!(h.sims[0].1.count(|r| matches!(r, Rx::ConfigRequest(4))), before + 1, "confirmation requested after ~300 ms");
        assert_eq!(h.driver.current_octave(), 1);
    }

    #[test]
    fn octave_is_restored_when_the_song_ends() {
        for initial in [0, -2] {
            let mut h = Harness::new(&["LUMI Keys"]);
            h.sims[0].1.octave = initial;
            h.driver.begin_song(h.now);
            h.run(3.0, &SongView::default());
            play_octave1(&mut h);
            assert_eq!(h.sims[0].1.octave, 1, "auto octave moved the LUMI");
            h.driver.end_song(h.now);
            h.run(2.0, &SongView::default());
            assert_eq!(h.sims[0].1.octave, initial);
            // restored before endAPIMode
            let log: Vec<_> = h.sims[0].1.log.iter().map(|(_, r)| r.clone()).collect();
            let set = log.iter().rposition(|r| matches!(r, Rx::ConfigSet(4, _))).unwrap();
            let end = log.iter().rposition(|r| *r == Rx::End).unwrap();
            assert!(set < end);
        }
    }

    #[test]
    fn nothing_is_restored_when_the_octave_was_never_changed() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        h.driver.end_song(h.now);
        h.run(2.0, &SongView::default());
        assert_eq!(h.sims[0].1.count(|r| matches!(r, Rx::ConfigSet(4, _))), 0);
    }

    #[test]
    fn manual_mode_polls_the_octave_once_a_second() {
        let mut h = Harness::new(&["LUMI Keys"]);
        let s = LumiSettingsV1 { octave_mode: OctaveModeV1::Manual, ..Default::default() };
        h.driver.set_config(&lumi_id(), Some(s));
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        assert!(h.driver.lights_available());
        let before = h.sims[0].1.count(|r| matches!(r, Rx::ConfigRequest(4)));
        // The player presses the octave button; the device does not announce it.
        h.sims[0].1.octave = 2;
        h.sims[0].1.echo_octave_set = false;
        h.run(5.0, &SongView::default());
        let polls = h.sims[0].1.count(|r| matches!(r, Rx::ConfigRequest(4))) - before;
        assert!((4..=6).contains(&polls), "{polls} polls in 5 s");
        assert_eq!(h.driver.current_octave(), 2);
        assert_eq!(h.driver.range(), Some((72, 95)));
    }

    #[test]
    fn song_time_scales_to_real_time() {
        let n = vec![UpcomingNote { note: 60, start: 2.0, end: 3.0, colour: [1; 3] }];
        let half = notes_to_real_time(n.clone(), 0.5);
        assert_eq!((half[0].start, half[0].end), (4.0, 6.0));
        let dbl = notes_to_real_time(n.clone(), 2.0);
        assert_eq!((dbl[0].start, dbl[0].end), (1.0, 1.5));
        assert!(notes_to_real_time(n, 0.0)[0].start.is_finite());
    }

    #[test]
    fn seek_resets_the_planner() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.begin_song(h.now);
        h.run(3.0, &SongView::default());
        // Plan a shift late in the song, then seek back before it fires.
        h.step(&octave1_view(100.0));
        h.step(&octave1_view(100.0));
        assert_eq!(h.driver.pending_shift(), None, "notes at 0..3 s are not near t=100");
        let far: Vec<_> = NOTES_IN_OCTAVE_1
            .iter()
            .map(|&(note, start)| UpcomingNote { note, start: 100.5 + start, end: 101.0 + start, colour: [255; 3] })
            .collect();
        h.step(&SongView { now: 100.0, lead: 1.5, notes: far, ..Default::default() });
        assert_eq!(h.driver.pending_shift(), Some(1));
        h.step(&SongView { now: 5.0, ..Default::default() });
        assert_eq!(h.driver.pending_shift(), None, "seek cleared the pending shift");
        assert_eq!(h.sims[0].1.count(|r| matches!(r, Rx::ConfigSet(4, _))), 0);
    }

    #[test]
    fn no_config_pushes_nothing_and_manual_mode_applies() {
        let mut h = Harness::new(&["LUMI Keys"]);
        assert!(h.driver.update(h.now, &SongView::default()).is_empty());
        assert!(h.driver.settings().auto_octave);
        let s = LumiSettingsV1 { octave_mode: OctaveModeV1::Manual, hint_lead_ms: 2500, light_brightness: Some(50), ..Default::default() };
        h.driver.set_config(&lumi_id(), Some(s));
        let d = h.driver.settings();
        assert!(!d.auto_octave);
        assert_eq!((d.lead, d.brightness), (2.5, 0.5));
    }
}
