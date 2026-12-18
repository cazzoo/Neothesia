use std::path::{Path, PathBuf};

mod model;

pub use model::{
    resolve_selection, BankSelectionV1, RoomV1, SoundConfigV1, ToneV1, TouchV1,
    ColorSchemaV1, ColourModeV1, KnownDeviceV1, LumiSettingsV1, MicSettingsV1, OctaveModeV1, LUMI_UI_BRIGHTNESS,
    LUMI_UI_FIXED_VELOCITY, LUMI_UI_SENSITIVITY,
};
use model::{
    AppearanceConfig, AppearanceConfigV1, DevicesConfig, DevicesConfigV1, FilterState, History,
    HistoryV1, LayoutConfig, LayoutConfigV1, Model, PianoThemeConfig, PlaybackConfig, PlaybackConfigV1,
    SortPreference, SongLibraryConfig, SynthConfig, SynthConfigV2, WaterfallConfig,
    WaterfallConfigV1,
};

pub use model::default_playback_gain;

fn ron_options() -> ron::Options {
    ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::UNWRAP_VARIANT_NEWTYPES)
}

impl Model {
    fn load() -> Self {
        let config: Option<Self> = if let Some(path) = crate::utils::resources::settings_ron() {
            if let Ok(file) = std::fs::read_to_string(path) {
                match ron_options().from_str(&file) {
                    Ok(config) => Some(config),
                    Err(err) => {
                        log::error!("{err:#?}");
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        config.unwrap_or_default()
    }

    fn from_config(config: Config) -> Self {
        let Config {
            playback,
            waterfall,
            devices,
            history,
            synth_config,
            keyboard_layout,
            appearance,
            song_library,
            piano_theme,
            sound,
            community_server,
        } = config;

        Self {
            waterfall: WaterfallConfig::V1(waterfall),
            playback: PlaybackConfig::V1(playback),
            history: History::V1(history),
            synth: synth_config,
            keyboard_layout: LayoutConfig::V1(keyboard_layout),
            devices: DevicesConfig::V1(devices),
            appearance: AppearanceConfig::V1(appearance),
            song_library,
            piano_theme,
            sound: Some(sound),
            community_server,
        }
    }

    fn build(self) -> Config {
        let sound = self
            .sound
            .unwrap_or_else(|| SoundConfigV1::migrate_from(&self.synth));
        Config {
            sound,
            community_server: self.community_server,
            playback: match self.playback {
                PlaybackConfig::V1(v) => v,
            },
            waterfall: match self.waterfall {
                WaterfallConfig::V1(v) => v,
            },
            appearance: match self.appearance {
                AppearanceConfig::V1(v) => v,
            },
            devices: match self.devices {
                DevicesConfig::V1(v) => v,
            },
            synth_config: self.synth,
            history: match self.history {
                History::V1(v) => v,
            },
            keyboard_layout: match self.keyboard_layout {
                LayoutConfig::V1(v) => v,
            },
            song_library: self.song_library,
            piano_theme: self.piano_theme,
        }
    }
}

#[derive(Clone)]
pub struct Config {
    playback: PlaybackConfigV1,
    waterfall: WaterfallConfigV1,
    appearance: AppearanceConfigV1,
    devices: DevicesConfigV1,
    pub synth_config: SynthConfig,
    history: HistoryV1,
    keyboard_layout: LayoutConfigV1,
    song_library: SongLibraryConfig,
    piano_theme: PianoThemeConfig,
    sound: SoundConfigV1,
    community_server: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

impl Config {
    pub fn new() -> Self {
        Model::load().build()
    }

    pub fn piano_range(&self) -> std::ops::RangeInclusive<u8> {
        self.keyboard_layout.range.0..=self.keyboard_layout.range.1
    }

    pub fn set_piano_range_start(&mut self, start: u8) {
        self.keyboard_layout.range.0 = start;
    }

    pub fn set_piano_range_end(&mut self, start: u8) {
        self.keyboard_layout.range.1 = start.min(127);
    }

    pub fn set_separate_channels(&mut self, separate_channels: bool) {
        self.devices.separate_channels = separate_channels;
    }

    pub fn separate_channels(&self) -> bool {
        self.devices.separate_channels
    }

    pub fn vertical_guidelines(&self) -> bool {
        self.appearance.vertical_guidelines
    }

    pub fn horizontal_guidelines(&self) -> bool {
        self.appearance.horizontal_guidelines
    }

    pub fn set_vertical_guidelines(&mut self, vertical_guidelines: bool) {
        self.appearance.vertical_guidelines = vertical_guidelines;
    }

    pub fn set_horizontal_guidelines(&mut self, horizontal_guidelines: bool) {
        self.appearance.horizontal_guidelines = horizontal_guidelines;
    }

    pub fn glow(&self) -> bool {
        self.appearance.glow
    }

    pub fn set_glow(&mut self, glow: bool) {
        self.appearance.glow = glow;
    }

    pub fn last_opened_song(&self) -> Option<&PathBuf> {
        self.history.last_opened_song.as_ref()
    }

    pub fn set_last_opened_song(&mut self, last_opened_song: Option<PathBuf>) {
        self.history.last_opened_song = last_opened_song;
    }

    pub fn soundfont_path(&self) -> Option<&PathBuf> {
        self.synth_config.soundfont_path()
    }

    pub fn output(&self) -> Option<&str> {
        self.devices.output.as_deref()
    }

    pub fn set_output(&mut self, output: Option<String>) {
        self.devices.output = output;
    }

    pub fn known_devices(&self) -> &[KnownDeviceV1] {
        &self.devices.known_devices
    }

    /// LUMI settings of a device; `None` = never configured (defaults apply).
    pub fn lumi_settings(&self, id: &str) -> Option<&LumiSettingsV1> {
        self.devices
            .known_devices
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.lumi.as_ref())
    }

    pub fn set_lumi_settings(&mut self, id: &str, s: LumiSettingsV1) {
        let s = s.clamped();
        match self.devices.known_devices.iter_mut().find(|d| d.id == id) {
            Some(d) => d.lumi = Some(s),
            None => self.devices.known_devices.push(KnownDeviceV1 {
                id: id.to_owned(),
                enabled: true,
                game_sound: true,
                lumi: Some(s),
                mic: None,
            }),
        }
    }

    /// Microphone settings; `None` = never configured (defaults apply).
    pub fn mic_settings(&self, id: &str) -> Option<&MicSettingsV1> {
        self.devices
            .known_devices
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.mic.as_ref())
    }

    pub fn set_mic_settings(&mut self, id: &str, s: MicSettingsV1) {
        let s = MicSettingsV1 {
            sensitivity_db: s.sensitivity_db.clamp(-12.0, 12.0),
            ..s
        };
        match self.devices.known_devices.iter_mut().find(|d| d.id == id) {
            Some(d) => d.mic = Some(s),
            // Off and silent until the user enables it.
            None => self.devices.known_devices.push(KnownDeviceV1 {
                id: id.to_owned(),
                enabled: false,
                game_sound: false,
                lumi: None,
                mic: Some(s),
            }),
        }
    }

    pub fn set_known_devices(&mut self, v: Vec<KnownDeviceV1>) {
        self.devices.known_devices = v;
    }

    pub fn legacy_input(&self) -> Option<&str> {
        self.devices.input.as_deref()
    }

    pub fn background_color(&self) -> (u8, u8, u8) {
        self.appearance.background_color
    }

    pub fn set_background_color(&mut self, background_color: (u8, u8, u8)) {
        self.appearance.background_color = background_color;
    }

    pub fn color_schema(&self) -> &[ColorSchemaV1] {
        &self.appearance.color_schema
    }

    pub fn set_color_schema(&mut self, color_schema: Vec<ColorSchemaV1>) {
        self.appearance.color_schema = color_schema;
    }

    pub fn audio_gain(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(v1) => v1.audio_gain,
            SynthConfig::V2(v2) => v2.audio_gain,
        }
    }

    pub fn set_audio_gain(&mut self, gain: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(v1) => v1.audio_gain = gain.max(0.0),
            SynthConfig::V2(v2) => v2.audio_gain = gain.max(0.0),
        }
    }

    pub fn playback_gain(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(_v1) => default_playback_gain(),
            SynthConfig::V2(v2) => v2.playback_gain,
        }
    }

    pub fn set_playback_gain(&mut self, gain: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(_v1) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = gain.max(0.0);
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.playback_gain = gain.max(0.0),
        }
    }

    pub fn keyboard_gain(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(_v1) => 1.0, // Default full volume
            SynthConfig::V2(v2) => v2.keyboard_gain,
        }
    }

    pub fn set_keyboard_gain(&mut self, gain: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(_v1) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = self.playback_gain();
                v2.keyboard_gain = gain.max(0.0).min(1.0);
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.keyboard_gain = gain.max(0.0).min(1.0),
        }
    }

    pub fn velocity_enabled(&self) -> bool {
        self.touch() != TouchV1::Fixed
    }

    pub fn set_velocity_enabled(&mut self, enabled: bool) {
        match &mut self.synth_config {
            SynthConfig::V1(_) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = self.playback_gain();
                v2.keyboard_gain = self.keyboard_gain();
                v2.velocity_enabled = enabled;
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.velocity_enabled = enabled,
        }
        self.sound.default_touch = if enabled { TouchV1::Normal } else { TouchV1::Fixed };
        if let Some(path) = self.sound.selection.as_ref().map(|s| s.path.clone()) {
            let mut tone = self.tone_for(&path);
            tone.touch = if enabled { TouchV1::Normal } else { TouchV1::Fixed };
            self.set_tone_for(&path, tone);
        }
    }

    pub fn sound(&self) -> &SoundConfigV1 {
        &self.sound
    }

    pub fn bank_selection(&self) -> Option<&BankSelectionV1> {
        self.sound.selection.as_ref()
    }

    pub fn set_bank_selection(&mut self, sel: BankSelectionV1) {
        self.sound.selection = Some(sel);
    }

    pub fn set_show_all_instruments(&mut self, show: bool) {
        self.sound.show_all_instruments = show;
    }

    pub fn tone_for(&self, bank_path: &Path) -> ToneV1 {
        self.sound
            .tones
            .get(&model::tone_key(bank_path))
            .copied()
            .unwrap_or(ToneV1 {
                touch: self.sound.default_touch,
                ..ToneV1::default()
            })
    }

    pub fn set_tone_for(&mut self, bank_path: &Path, mut tone: ToneV1) {
        tone.a4_hz = tone.a4_hz.clamp(model::A4_MIN_HZ, model::A4_MAX_HZ);
        tone.trim_db = tone.trim_db.clamp(model::TRIM_MIN_DB, model::TRIM_MAX_DB);
        self.sound.tones.insert(model::tone_key(bank_path), tone);
    }

    /// Touch of the selected bank. With no selection, falls back to the
    /// legacy velocity flag so unmigrated configs keep their behaviour.
    pub fn touch(&self) -> TouchV1 {
        match self.bank_selection() {
            Some(sel) => self.tone_for(&sel.path).touch,
            None => self.sound.default_touch,
        }
    }

    pub fn velocity_min(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(_) => 0.0,
            SynthConfig::V2(v2) => v2.velocity_min,
        }
    }

    pub fn set_velocity_min(&mut self, val: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(_) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = self.playback_gain();
                v2.keyboard_gain = self.keyboard_gain();
                v2.velocity_min = val.clamp(0.0, 1.0);
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.velocity_min = val.clamp(0.0, 1.0),
        }
    }

    pub fn velocity_max(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(_) => 1.0,
            SynthConfig::V2(v2) => v2.velocity_max,
        }
    }

    pub fn set_velocity_max(&mut self, val: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(_) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = self.playback_gain();
                v2.keyboard_gain = self.keyboard_gain();
                v2.velocity_max = val.clamp(0.0, 1.0);
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.velocity_max = val.clamp(0.0, 1.0),
        }
    }

    pub fn pressure_sensitivity(&self) -> f32 {
        match &self.synth_config {
            SynthConfig::V1(_) => 1.0,
            SynthConfig::V2(v2) => v2.pressure_sensitivity,
        }
    }

    pub fn set_pressure_sensitivity(&mut self, val: f32) {
        match &mut self.synth_config {
            SynthConfig::V1(_) => {
                let mut v2 = SynthConfigV2::default();
                v2.audio_gain = self.audio_gain();
                v2.playback_gain = self.playback_gain();
                v2.keyboard_gain = self.keyboard_gain();
                v2.pressure_sensitivity = val.clamp(0.0, 2.0);
                self.synth_config = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.pressure_sensitivity = val.clamp(0.0, 2.0),
        }
    }

    pub fn animation_offset(&self) -> f32 {
        self.waterfall.animation_offset
    }

    pub fn set_animation_offset(&mut self, offset: f32) {
        self.waterfall.animation_offset = offset;
    }

    pub fn animation_speed(&self) -> f32 {
        self.waterfall.animation_speed
    }

    pub fn set_animation_speed(&mut self, speed: f32) {
        if speed == 0.0 {
            // 0.0 is invalid speed, let's skip it and negate
            self.waterfall.animation_speed = -self.waterfall.animation_speed;
        } else {
            self.waterfall.animation_speed = speed;
        }
    }

    pub fn set_note_labels(&mut self, show: bool) {
        self.waterfall.note_labels = show;
    }

    pub fn note_labels(&self) -> bool {
        self.waterfall.note_labels
    }

    pub fn speed_multiplier(&self) -> f32 {
        self.playback.speed_multiplier
    }

    pub fn set_speed_multiplier(&mut self, speed_multiplier: f32) {
        self.playback.speed_multiplier = speed_multiplier.max(0.0);
    }

    pub fn wait_mode(&self) -> bool {
        self.playback.wait_mode
    }

    pub fn set_wait_mode(&mut self, wait_mode: bool) {
        self.playback.wait_mode = wait_mode;
    }

    pub fn lumi_color_mode(&self) -> u8 {
        self.playback.lumi_color_mode
    }

    pub fn set_lumi_color_mode(&mut self, mode: u8) {
        self.playback.lumi_color_mode = mode;
    }

    pub fn lumi_brightness(&self) -> u8 {
        self.playback.lumi_brightness
    }

    pub fn set_lumi_brightness(&mut self, brightness: u8) {
        self.playback.lumi_brightness = brightness;
    }

    /// Address of the community server, if the player set one.
    pub fn community_server(&self) -> Option<&str> {
        self.community_server.as_deref()
    }

    pub fn set_community_server(&mut self, url: Option<String>) {
        self.community_server = url.filter(|u| !u.trim().is_empty());
    }

    pub fn song_directories(&self) -> Vec<PathBuf> {
        self.song_library.song_directories().clone()
    }

    pub fn add_song_directory(&mut self, path: PathBuf) {
        self.song_library.add_song_directory(path);
        self.save();
    }

    pub fn remove_song_directory(&mut self, index: usize) {
        self.song_library.remove_song_directory(index);
        self.save();
    }

    pub fn song_library_sort_preference(&self) -> SortPreference {
        self.song_library.sort_preference()
    }

    pub fn set_song_library_sort_preference(&mut self, pref: SortPreference) {
        self.song_library.set_sort_preference(pref);
        self.save();
    }

    pub fn song_library_filter(&self) -> &FilterState {
        self.song_library.filter_state()
    }

    pub fn set_song_library_filter(&mut self, filter: FilterState) {
        self.song_library.set_filter_state(filter);
        self.save();
    }

    pub fn piano_theme_name(&self) -> &str {
        self.piano_theme.theme_name()
    }

    pub fn set_piano_theme_name(&mut self, name: String) {
        self.piano_theme.set_theme_name(name);
        self.save();
    }

    pub fn save(&self) {
        let res = ron_options().to_string_pretty(
            &Model::from_config(self.clone()),
            ron::ser::PrettyConfig::default(),
        );

        if let Ok(s) = res
            && let Some(path) = crate::utils::resources::settings_ron()
        {
            std::fs::create_dir_all(path.parent().unwrap()).ok();
            std::fs::write(path, s).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Config {
        let model: Model = ron_options().from_str(src).unwrap();
        model.build()
    }

    #[test]
    fn old_config_without_known_devices_loads() {
        let cfg = parse(
            r#"(devices: V1(output: Some("Out"), input: Some("Piano"), separate_channels: false))"#,
        );
        assert!(cfg.known_devices().is_empty());
        assert_eq!(cfg.legacy_input(), Some("Piano"));
    }

    #[test]
    fn known_devices_roundtrip() {
        let mut cfg = Config::from_model_default();
        let v = vec![
            KnownDeviceV1 {
                id: "A".into(),
                enabled: true,
                game_sound: false,
                lumi: None,
                mic: None,
            },
            KnownDeviceV1 {
                id: "B #2".into(),
                enabled: false,
                game_sound: true,
                lumi: Some(LumiSettingsV1 {
                    octave_mode: OctaveModeV1::Manual,
                    light_brightness: Some(40),
                    hint_lead_ms: 2000,
                    menu_colour_mode: Some(ColourModeV1::Night),
                    strike_sensitivity: Some(10),
                    pressure_sensitivity: None,
                    fixed_velocity: Some(90),
                }),
                mic: None,
            },
        ];
        cfg.set_known_devices(v.clone());
        let s = ron_options()
            .to_string(&Model::from_config(cfg))
            .unwrap();
        let back = parse(&s);
        assert_eq!(back.known_devices(), v.as_slice());
    }

    #[test]
    fn lumi_settings_default_when_missing() {
        // Config written before LUMI settings existed: no `lumi` key at all.
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "LUMI Keys", enabled: true, game_sound: true)]))"#,
        );
        assert_eq!(cfg.known_devices().len(), 1);
        assert_eq!(cfg.lumi_settings("LUMI Keys"), None);
        let d = LumiSettingsV1::default();
        assert_eq!(d.octave_mode, OctaveModeV1::Auto);
        assert_eq!((d.light_brightness, d.hint_lead_ms), (None, 1500));
        assert_eq!(d.menu_colour_mode, None);
        assert_eq!((d.strike_sensitivity, d.pressure_sensitivity, d.fixed_velocity), (None, None, None));
        // A partial `lumi` struct fills the rest with defaults.
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "L", enabled: true, game_sound: true, lumi: Some(strike_sensitivity: 5))]))"#,
        );
        let s = cfg.lumi_settings("L").unwrap();
        // Bare values (the pre-Option format) count as touched.
        assert_eq!(s.strike_sensitivity, Some(5));
        assert_eq!(s.light_brightness, None);
        // Full old-format struct with bare values everywhere.
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "L", enabled: true, game_sound: true, lumi: Some(octave_mode: Manual, light_brightness: 55, hint_lead_ms: 900, menu_colour_mode: Night, strike_sensitivity: 30, pressure_sensitivity: 40, fixed_velocity: None))]))"#,
        );
        let s = cfg.lumi_settings("L").unwrap();
        assert_eq!(s.octave_mode, OctaveModeV1::Manual);
        assert_eq!(s.light_brightness, Some(55));
        assert_eq!(s.menu_colour_mode, Some(ColourModeV1::Night));
        assert_eq!((s.strike_sensitivity, s.pressure_sensitivity), (Some(30), Some(40)));
        assert_eq!(s.fixed_velocity, None);
        // Old `fixed_velocity: Some(90)` and new `Some(..)` forms both load.
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "L", enabled: true, game_sound: true, lumi: Some(fixed_velocity: Some(90), light_brightness: Some(20)))]))"#,
        );
        let s = cfg.lumi_settings("L").unwrap();
        assert_eq!((s.fixed_velocity, s.light_brightness), (Some(90), Some(20)));
    }

    #[test]
    fn lumi_settings_roundtrip() {
        let mut cfg = Config::from_model_default();
        let s = LumiSettingsV1 {
            octave_mode: OctaveModeV1::Manual,
            light_brightness: Some(55),
            hint_lead_ms: 800,
            menu_colour_mode: Some(ColourModeV1::Rainbow),
            strike_sensitivity: Some(33),
            pressure_sensitivity: Some(99),
            fixed_velocity: Some(100),
        };
        cfg.set_lumi_settings("LUMI Keys", s.clone());
        let text = ron_options().to_string(&Model::from_config(cfg)).unwrap();
        let back = parse(&text);
        assert_eq!(back.lumi_settings("LUMI Keys"), Some(&s));
    }

    #[test]
    fn lumi_settings_are_clamped() {
        let mut cfg = Config::from_model_default();
        cfg.set_lumi_settings(
            "L",
            LumiSettingsV1 {
                light_brightness: Some(250),
                hint_lead_ms: 10,
                strike_sensitivity: Some(200),
                fixed_velocity: Some(200),
                ..Default::default()
            },
        );
        let s = cfg.lumi_settings("L").unwrap();
        assert_eq!(
            (s.light_brightness, s.hint_lead_ms, s.strike_sensitivity),
            (Some(100), 500, Some(127))
        );
        assert_eq!(s.fixed_velocity, Some(127));
    }

    impl Config {
        fn from_model_default() -> Self {
            Model::default().build()
        }
    }

    #[test]
    fn sound_defaults() {
        let cfg = Config::from_model_default();
        assert!(cfg.bank_selection().is_none());
        assert!(!cfg.sound().show_all_instruments);
        let t = cfg.tone_for(Path::new("/x/a.sf2"));
        assert_eq!(t, ToneV1::default());
        assert_eq!((t.room, t.touch, t.a4_hz, t.trim_db), (RoomV1::SmallRoom, TouchV1::Normal, 440.0, 0.0));
        assert_eq!(cfg.touch(), TouchV1::Normal);
    }

    #[test]
    fn migrate_velocity_flag() {
        let off = parse(r#"(synth: V2(soundfont_folders: [], velocity_enabled: false, soundfont_path: Some("/a/x.sf2")))"#);
        assert_eq!(off.touch(), TouchV1::Fixed);
        assert!(!off.velocity_enabled());
        let on = parse(r#"(synth: V2(soundfont_folders: [], velocity_enabled: true, soundfont_path: Some("/a/x.sf2")))"#);
        assert_eq!(on.touch(), TouchV1::Normal);
        assert!(on.velocity_enabled());
        // No soundfont: the legacy flag still decides.
        let none = parse(r#"(synth: V2(soundfont_folders: [], velocity_enabled: false))"#);
        assert_eq!(none.touch(), TouchV1::Fixed);
    }

    #[test]
    fn legacy_fixed_touch_survives_first_bank_pick() {
        let mut cfg = parse(r#"(synth: V2(soundfont_folders: [], velocity_enabled: false))"#);
        assert_eq!(cfg.touch(), TouchV1::Fixed);
        cfg.set_bank_selection(BankSelectionV1 { path: PathBuf::from("/a/x.sf2"), bank: 0, program: 0 });
        assert_eq!(cfg.touch(), TouchV1::Fixed);
        assert_eq!(cfg.tone_for(Path::new("/a/x.sf2")).touch, TouchV1::Fixed);
    }

    #[test]
    fn migrate_soundfont_path_to_selection() {
        let cfg = parse(r#"(synth: V2(soundfont_folders: [], soundfont_path: Some("/a/x.sf2")))"#);
        let sel = cfg.bank_selection().unwrap();
        assert_eq!(sel.path, PathBuf::from("/a/x.sf2"));
        assert_eq!((sel.bank, sel.program), (0, 0));
        assert!(cfg.sound().tones.contains_key("/a/x.sf2"));
    }

    #[test]
    fn sound_section_roundtrips_and_wins_over_migration() {
        let mut cfg = Config::from_model_default();
        cfg.set_bank_selection(BankSelectionV1 { path: "/b/y.sf2".into(), bank: 8, program: 1 });
        let ron = ron_options().to_string(&Model::from_config(cfg)).unwrap();
        let back = parse(&ron);
        assert_eq!(back.bank_selection().unwrap().program, 1);
    }

    #[test]
    fn tone_clamps() {
        let mut cfg = Config::from_model_default();
        let p = Path::new("/a/x.sf2");
        cfg.set_tone_for(p, ToneV1 { a4_hz: 500.0, trim_db: -40.0, ..ToneV1::default() });
        assert_eq!((cfg.tone_for(p).a4_hz, cfg.tone_for(p).trim_db), (450.0, -12.0));
        cfg.set_tone_for(p, ToneV1 { a4_hz: 400.0, trim_db: 20.0, ..ToneV1::default() });
        assert_eq!((cfg.tone_for(p).a4_hz, cfg.tone_for(p).trim_db), (430.0, 6.0));
    }

    #[test]
    fn tone_keyed_by_path() {
        let mut cfg = Config::from_model_default();
        let a = Path::new("/one/piano.sf2");
        let b = Path::new("/two/piano.sf2");
        cfg.set_tone_for(a, ToneV1 { room: RoomV1::Hall, ..ToneV1::default() });
        assert_eq!(cfg.tone_for(a).room, RoomV1::Hall);
        assert_eq!(cfg.tone_for(b).room, RoomV1::SmallRoom);
    }

    #[test]
    fn resolve_missing_falls_back() {
        let sel = BankSelectionV1 { path: "/gone/old.sf2".into(), bank: 0, program: 0 };
        let bundled = Some(PathBuf::from("/app/default.sf2"));
        let (load, missing) = resolve_selection(Some(&sel), |_| false, bundled.clone());
        assert_eq!(load, bundled);
        assert_eq!(missing.as_deref(), Some("old.sf2"));
        let (load, missing) = resolve_selection(Some(&sel), |_| true, bundled.clone());
        assert_eq!(load, Some(PathBuf::from("/gone/old.sf2")));
        assert_eq!(missing, None);
        let (load, missing) = resolve_selection(None, |_| true, bundled.clone());
        assert_eq!((load, missing), (bundled, None));
    }

    #[test]
    fn old_config_without_sound_loads() {
        let cfg = parse("(waterfall: V1(animation_speed: 400.0))");
        assert!(cfg.bank_selection().is_none());
        assert_eq!(cfg.touch(), TouchV1::Normal);
    }

    #[test]
    fn mic_settings_roundtrip() {
        let mut cfg = Config::from_model_default();
        let m = MicSettingsV1 {
            input_device: Some("USB Mic".into()),
            latency_ms: 85.0,
            noise_floor_db: -52.0,
            sensitivity_db: 3.0,
            calibrated: true,
        };
        cfg.set_mic_settings("Microphone", m.clone());
        assert_eq!(cfg.mic_settings("Microphone"), Some(&m));
        assert_eq!(cfg.mic_settings("Other"), None);
        // Creating the entry must not enable the microphone.
        let d = &cfg.known_devices()[0];
        assert!(!d.enabled && !d.game_sound);
        let s = ron_options().to_string(&Model::from_config(cfg)).unwrap();
        let back = parse(&s);
        assert_eq!(back.mic_settings("Microphone"), Some(&m));
    }

    #[test]
    fn old_config_without_mic_loads() {
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "Microphone", enabled: true, game_sound: true)]))"#,
        );
        assert_eq!(cfg.known_devices().len(), 1);
        assert_eq!(cfg.mic_settings("Microphone"), None);
        let d = MicSettingsV1::default();
        assert_eq!(
            (d.input_device, d.latency_ms, d.noise_floor_db, d.sensitivity_db),
            (None, 0.0, -60.0, 0.0)
        );
        // A partial `mic` struct fills the rest with defaults.
        let cfg = parse(
            r#"(devices: V1(output: None, input: None, separate_channels: false, known_devices: [(id: "Microphone", enabled: true, game_sound: false, mic: Some(latency_ms: 90.0))]))"#,
        );
        let m = cfg.mic_settings("Microphone").unwrap();
        assert_eq!((m.latency_ms, m.noise_floor_db), (90.0, -60.0));
    }
}
