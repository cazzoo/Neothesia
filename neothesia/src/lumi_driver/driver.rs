//! The app-side LUMI driver: owns one `LumiSession`, turns the playing scene's
//! song view into key lights and octave shifts, and routes SysEx for the one
//! LUMI it drives (the first connected one, in Devices-page order).

use std::collections::HashMap;
use std::time::Instant;

use devices::{DeviceEvent, DeviceId, DeviceInfo, DeviceKind, DeviceSettings};
use lumi::factory::{
    factory_brightness, factory_colour_mode, factory_fixed_velocity, factory_pressure_sensitivity,
    factory_strike_sensitivity, ColourMode,
};
use lumi::{LumiSession, SessionState};
use neothesia_core::config::{ColourModeV1, LumiSettingsV1, OctaveModeV1};

use super::{light_frame, LightInputs, OctaveModel, OctavePlanner, UpcomingNote};

const FALLBACK_LIMITS: (i8, i8) = (-4, 4);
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
            brightness: s.light_brightness.min(100) as f32 / 100.0,
            lead: s.hint_lead_ms.clamp(500, 3000) as f32 / 1000.0,
            model: OctaveModel::default(),
        }
    }
}

/// Factory messages that bring a LUMI from `old` (what it was last given; `None` =
/// nothing yet, push everything) to `new`.
pub fn settings_messages(old: Option<&LumiSettingsV1>, new: &LumiSettingsV1) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if old.is_none_or(|o| o.menu_colour_mode != new.menu_colour_mode) {
        out.push(factory_colour_mode(match new.menu_colour_mode {
            ColourModeV1::Rainbow => ColourMode::Rainbow,
            ColourModeV1::Single => ColourMode::Single,
            ColourModeV1::Piano => ColourMode::Piano,
            ColourModeV1::Night => ColourMode::Night,
        }));
    }
    if old.is_none_or(|o| o.light_brightness != new.light_brightness) {
        out.push(factory_brightness(new.light_brightness));
    }
    if old.is_none_or(|o| o.strike_sensitivity != new.strike_sensitivity) {
        out.push(factory_strike_sensitivity(new.strike_sensitivity));
    }
    if old.is_none_or(|o| o.pressure_sensitivity != new.pressure_sensitivity) {
        out.push(factory_pressure_sensitivity(new.pressure_sensitivity));
    }
    if old.is_none_or(|o| o.fixed_velocity != new.fixed_velocity) {
        match new.fixed_velocity {
            Some(v) => out.extend(factory_fixed_velocity(true, v)),
            // Off: only the disable message.
            None => out.push(factory_fixed_velocity(false, 0)[0].clone()),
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
    assumed_octave: i8,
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
            assumed_octave: 0,
            pending_dir: None,
            manual_hint: None,
            incoming: Vec::new(),
            factory_out: Vec::new(),
            configs: HashMap::new(),
            pushed: HashMap::new(),
            notice: None,
            notice_given: false,
            flushed: Vec::new(),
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
    }

    pub fn begin_song(&mut self, now: Instant) {
        self.song_active = true;
        self.start_time = Some(now);
        self.notice_given = false;
        self.assumed_octave = 0;
        // Finish a previous run first: its endAPIMode must not be lost to the restart.
        if let (Some(mut old), Some(id)) = (self.session.take(), self.active.take()) {
            old.end(now);
            let msgs = old.poll(now, &[]);
            self.flushed.extend(msgs.into_iter().map(|m| (id.clone(), m)));
            super::panic_hook::set_target(None);
        }
        self.start_session(now);
    }

    pub fn end_song(&mut self, now: Instant) {
        self.song_active = false;
        self.start_time = None;
        self.pending_dir = None;
        self.manual_hint = None;
        if let Some(s) = &mut self.session {
            s.end(now);
        }
    }

    /// Low and high MIDI note of the LUMI's 24 keys, once the LUMI is lighting.
    pub fn range(&self) -> Option<(u8, u8)> {
        if !self.lights_available() {
            return None;
        }
        let lo = super::lights::BASE_NOTE
            + match self.settings.model {
                OctaveModel::NotesIncludeShift => 12 * self.current_octave() as i32,
                OctaveModel::NotesFixed => 0,
            };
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

    /// Octave the LUMI is on: reported by the device, else our own last command.
    pub fn current_octave(&self) -> i8 {
        self.session
            .as_ref()
            .and_then(LumiSession::octave)
            .map_or(self.assumed_octave, |(v, _, _)| v)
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
                let octave = session
                    .octave()
                    .map_or(self.assumed_octave, |(v, _, _)| v);
                let limits = session.octave().map_or(FALLBACK_LIMITS, |(_, lo, hi)| (lo, hi));
                self.manual_hint = None;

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
                            session.set_octave(target);
                            self.assumed_octave = target;
                            self.pending_dir = None;
                        }
                    }
                } else {
                    self.pending_dir = None;
                    self.manual_hint = song
                        .notes
                        .iter()
                        .filter(|n| n.end > song.now)
                        .filter(|n| super::key_for_note(n.note, octave, self.settings.model).is_none())
                        .min_by(|a, b| a.start.total_cmp(&b.start))
                        .map(|n| if (n.note as i32) < super::lights::BASE_NOTE + 12 * octave as i32 { -1 } else { 1 });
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
                self.session = None;
                self.active = None;
                super::panic_hook::set_target(None);
            }
        }
        flushed.extend(out.into_iter().map(|m| (id.clone(), m)));
        flushed
    }
}

#[cfg(test)]
mod tests {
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
    fn settings_change_emits_factory_commands() {
        let mut h = Harness::new(&["LUMI Keys"]);
        let base = LumiSettingsV1::default();
        h.driver.set_config(&lumi_id(), Some(base.clone()));
        let first = h.driver.update(h.now, &SongView::default());
        // Everything is pushed once on first sight: colour, brightness, strike, pressure, fixed-velocity off.
        assert_eq!(first.len(), 5);
        assert!(h.driver.update(h.now, &SongView::default()).is_empty(), "nothing more");

        let mut changed = base.clone();
        changed.strike_sensitivity = 90;
        h.driver.set_config(&lumi_id(), Some(changed.clone()));
        let out = h.driver.update(h.now, &SongView::default());
        assert_eq!(out, vec![(lumi_id(), lumi::factory::factory_strike_sensitivity(90))]);

        // Fixed velocity on: enable + value; off again: only the disable message.
        changed.fixed_velocity = Some(100);
        h.driver.set_config(&lumi_id(), Some(changed.clone()));
        let out: Vec<_> = h.driver.update(h.now, &SongView::default()).into_iter().map(|o| o.1).collect();
        assert_eq!(out, lumi::factory::factory_fixed_velocity(true, 100).to_vec());
        changed.fixed_velocity = None;
        h.driver.set_config(&lumi_id(), Some(changed));
        let out: Vec<_> = h.driver.update(h.now, &SongView::default()).into_iter().map(|o| o.1).collect();
        assert_eq!(out, vec![lumi::factory::factory_fixed_velocity(false, 0)[0].clone()]);
    }

    #[test]
    fn settings_are_pushed_again_after_reconnect() {
        let mut h = Harness::new(&["LUMI Keys"]);
        h.driver.set_config(&lumi_id(), Some(LumiSettingsV1::default()));
        h.driver.update(h.now, &SongView::default());
        h.driver.on_device_event(&DeviceEvent::Disconnected(lumi_id()));
        h.driver.on_device_event(&DeviceEvent::Connected(info("LUMI Keys", DeviceKind::Lumi)));
        assert_eq!(h.driver.update(h.now, &SongView::default()).len(), 5);
    }

    #[test]
    fn no_config_pushes_nothing_and_manual_mode_applies() {
        let mut h = Harness::new(&["LUMI Keys"]);
        assert!(h.driver.update(h.now, &SongView::default()).is_empty());
        assert!(h.driver.settings().auto_octave);
        let s = LumiSettingsV1 { octave_mode: OctaveModeV1::Manual, hint_lead_ms: 2500, light_brightness: 50, ..Default::default() };
        h.driver.set_config(&lumi_id(), Some(s));
        let d = h.driver.settings();
        assert!(!d.auto_octave);
        assert_eq!((d.lead, d.brightness), (2.5, 0.5));
    }
}
