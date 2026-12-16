use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Model {
    #[serde(default)]
    pub waterfall: WaterfallConfig,
    #[serde(default)]
    pub playback: PlaybackConfig,
    #[serde(default)]
    pub history: History,
    #[serde(default)]
    pub synth: SynthConfig,
    #[serde(default)]
    pub keyboard_layout: LayoutConfig,
    #[serde(default)]
    pub devices: DevicesConfig,
    #[serde(default)]
    pub appearance: AppearanceConfig,
    #[serde(default)]
    pub song_library: SongLibraryConfig,
    #[serde(default)]
    pub piano_theme: PianoThemeConfig,
    #[serde(default)]
    pub sound: Option<SoundConfigV1>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct WaterfallConfigV1 {
    #[serde(default = "default_animation_speed")]
    pub animation_speed: f32,

    #[serde(default = "default_animation_offset")]
    pub animation_offset: f32,

    #[serde(default = "default_note_labels")]
    pub note_labels: bool,
}

#[derive(Serialize, Deserialize)]
pub enum WaterfallConfig {
    V1(WaterfallConfigV1),
}

impl Default for WaterfallConfig {
    fn default() -> Self {
        Self::V1(WaterfallConfigV1 {
            animation_speed: default_animation_speed(),
            animation_offset: default_animation_offset(),
            note_labels: default_note_labels(),
        })
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct PlaybackConfigV1 {
    #[serde(default = "default_speed_multiplier")]
    pub speed_multiplier: f32,

    #[serde(default = "default_wait_mode")]
    pub wait_mode: bool,

    #[serde(default = "default_lumi_color_mode")]
    pub lumi_color_mode: u8,

    #[serde(default = "default_lumi_brightness")]
    pub lumi_brightness: u8,
}

#[derive(Serialize, Deserialize)]
pub enum PlaybackConfig {
    V1(PlaybackConfigV1),
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self::V1(PlaybackConfigV1 {
            speed_multiplier: default_speed_multiplier(),
            wait_mode: default_wait_mode(),
            lumi_color_mode: default_lumi_color_mode(),
            lumi_brightness: default_lumi_brightness(),
        })
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct HistoryV1 {
    pub last_opened_song: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
pub enum History {
    V1(HistoryV1),
}

impl Default for History {
    fn default() -> Self {
        Self::V1(HistoryV1 {
            last_opened_song: None,
        })
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SynthConfigV1 {
    pub soundfont_path: Option<PathBuf>,
    #[serde(default = "default_audio_gain")]
    pub audio_gain: f32,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SynthConfigV2 {
    pub soundfont_path: Option<PathBuf>,
    pub soundfont_folders: Vec<PathBuf>,
    pub soundfont_index: Option<usize>,
    #[serde(default = "default_audio_gain")]
    pub audio_gain: f32,
    #[serde(default = "default_playback_gain")]
    pub playback_gain: f32,
    #[serde(default = "default_keyboard_gain")]
    pub keyboard_gain: f32,
    #[serde(default)]
    pub velocity_enabled: bool,
    #[serde(default = "default_velocity_min")]
    pub velocity_min: f32,
    #[serde(default = "default_velocity_max")]
    pub velocity_max: f32,
    #[serde(default = "default_pressure_sensitivity")]
    pub pressure_sensitivity: f32,
}

fn default_pressure_sensitivity() -> f32 {
    1.0
}

fn default_velocity_min() -> f32 {
    0.8
}

fn default_velocity_max() -> f32 {
    1.0
}

impl From<SynthConfigV1> for SynthConfigV2 {
    fn from(v1: SynthConfigV1) -> Self {
        Self {
            soundfont_path: v1.soundfont_path,
            soundfont_folders: Vec::new(),
            soundfont_index: None,
            audio_gain: v1.audio_gain,
            playback_gain: default_playback_gain(),
            keyboard_gain: default_keyboard_gain(),
            velocity_enabled: false,
            velocity_min: default_velocity_min(),
            velocity_max: default_velocity_max(),
            pressure_sensitivity: default_pressure_sensitivity(),
        }
    }
}

impl Default for SynthConfigV2 {
    fn default() -> Self {
        Self {
            soundfont_path: None,
            soundfont_folders: Vec::new(),
            soundfont_index: None,
            audio_gain: default_audio_gain(),
            playback_gain: default_playback_gain(),
            keyboard_gain: default_keyboard_gain(),
            // New installs start with Touch Normal.
            velocity_enabled: true,
            velocity_min: default_velocity_min(),
            velocity_max: default_velocity_max(),
            pressure_sensitivity: default_pressure_sensitivity(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub enum SynthConfig {
    V1(SynthConfigV1),
    V2(SynthConfigV2),
}

impl Default for SynthConfig {
    fn default() -> Self {
        Self::V2(SynthConfigV2::default())
    }
}

impl SynthConfig {
    pub fn velocity_enabled(&self) -> bool {
        match self {
            SynthConfig::V1(_) => false,
            SynthConfig::V2(v2) => v2.velocity_enabled,
        }
    }

    pub fn soundfont_path(&self) -> Option<&PathBuf> {
        match self {
            SynthConfig::V1(v1) => v1.soundfont_path.as_ref(),
            SynthConfig::V2(v2) => v2.soundfont_path.as_ref(),
        }
    }

    pub fn set_soundfont_path(&mut self, path: Option<PathBuf>) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.soundfont_path = path;
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.soundfont_path = path,
        }
    }

    pub fn soundfont_folders(&self) -> &Vec<PathBuf> {
        match self {
            SynthConfig::V1(_v1) => {
                static EMPTY: Vec<PathBuf> = Vec::new();
                &EMPTY
            }
            SynthConfig::V2(v2) => &v2.soundfont_folders,
        }
    }

    pub fn add_soundfont_folder(&mut self, folder: PathBuf) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.soundfont_folders.push(folder);
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.soundfont_folders.push(folder),
        }
    }

    pub fn remove_soundfont_folder(&mut self, index: usize) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                if index < v2.soundfont_folders.len() {
                    v2.soundfont_folders.remove(index);
                }
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => {
                if index < v2.soundfont_folders.len() {
                    v2.soundfont_folders.remove(index);
                }
            }
        }
    }

    pub fn clear_soundfont_folders(&mut self) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.soundfont_folders.clear();
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.soundfont_folders.clear(),
        }
    }

    pub fn set_soundfont_folders(&mut self, folders: Vec<PathBuf>) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.soundfont_folders = folders;
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.soundfont_folders = folders,
        }
    }

    pub fn soundfont_index(&self) -> Option<usize> {
        match self {
            SynthConfig::V1(_) => None,
            SynthConfig::V2(v2) => v2.soundfont_index,
        }
    }

    pub fn set_soundfont_index(&mut self, index: Option<usize>) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.soundfont_index = index;
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.soundfont_index = index,
        }
    }

    pub fn audio_gain(&self) -> f32 {
        match self {
            SynthConfig::V1(v1) => v1.audio_gain,
            SynthConfig::V2(v2) => v2.audio_gain,
        }
    }

    pub fn set_audio_gain(&mut self, gain: f32) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.audio_gain = gain;
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.audio_gain = gain,
        }
    }

    pub fn playback_gain(&self) -> f32 {
        match self {
            SynthConfig::V1(_v1) => default_playback_gain(),
            SynthConfig::V2(v2) => v2.playback_gain,
        }
    }

    pub fn set_playback_gain(&mut self, gain: f32) {
        match self {
            SynthConfig::V1(v1) => {
                let mut v2 = SynthConfigV2::from(v1.clone());
                v2.playback_gain = gain.max(0.0);
                *self = SynthConfig::V2(v2);
            }
            SynthConfig::V2(v2) => v2.playback_gain = gain.max(0.0),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LayoutConfigV1 {
    #[serde(default = "default_piano_range")]
    pub range: (u8, u8),
}

#[derive(Serialize, Deserialize)]
pub enum LayoutConfig {
    V1(LayoutConfigV1),
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self::V1(LayoutConfigV1 {
            range: default_piano_range(),
        })
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct DevicesConfigV1 {
    #[serde(default = "default_output")]
    pub output: Option<String>,
    pub input: Option<String>,

    #[serde(default = "default_separate_channels")]
    pub separate_channels: bool,

    #[serde(default)]
    pub known_devices: Vec<KnownDeviceV1>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KnownDeviceV1 {
    pub id: String,
    pub enabled: bool,
    pub game_sound: bool,
    /// ROLI LUMI settings; `None` until the user touches them (nothing is pushed then).
    #[serde(default)]
    pub lumi: Option<LumiSettingsV1>,
    /// Microphone settings (only meaningful on the `Microphone` device).
    #[serde(default)]
    pub mic: Option<MicSettingsV1>,
}

/// Settings of the microphone input device.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MicSettingsV1 {
    /// Audio input device name; `None` = system default.
    #[serde(default)]
    pub input_device: Option<String>,
    /// Calibrated delay between playing and hearing a note.
    #[serde(default)]
    pub latency_ms: f32,
    /// Calibrated background level in dBFS.
    #[serde(default = "default_mic_noise_floor_db")]
    pub noise_floor_db: f32,
    /// -12..=12 dB shift of the detection threshold.
    #[serde(default)]
    pub sensitivity_db: f32,
    /// True once a calibration has been accepted (a 0 ms delay is valid).
    #[serde(default)]
    pub calibrated: bool,
}

fn default_mic_noise_floor_db() -> f32 {
    -60.0
}

impl Default for MicSettingsV1 {
    fn default() -> Self {
        Self {
            input_device: None,
            latency_ms: 0.0,
            noise_floor_db: default_mic_noise_floor_db(),
            sensitivity_db: 0.0,
            calibrated: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OctaveModeV1 {
    #[default]
    Auto,
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColourModeV1 {
    Rainbow,
    Single,
    #[default]
    Piano,
    Night,
}

/// Accepts both `Some(x)` / `None` and (files written before device-side
/// fields became optional) a bare `x`, which counts as `Some(x)`.
fn opt_or_plain<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OptOrPlain<T> {
        Opt(Option<T>),
    }
    let OptOrPlain::Opt(v) = OptOrPlain::<T>::deserialize(d)?;
    Ok(v)
}

/// Settings of one LUMI. The device-side fields (`light_brightness`,
/// `menu_colour_mode`, strike/pressure sensitivity, `fixed_velocity`) are
/// `None` until the user touches them: `None` is never pushed to the device,
/// so its own calibration is left alone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LumiSettingsV1 {
    #[serde(default)]
    pub octave_mode: OctaveModeV1,
    /// 0..=100
    #[serde(default, deserialize_with = "opt_or_plain")]
    pub light_brightness: Option<u8>,
    /// 500..=3000
    #[serde(default = "default_lumi_hint_lead_ms")]
    pub hint_lead_ms: u16,
    #[serde(default, deserialize_with = "opt_or_plain")]
    pub menu_colour_mode: Option<ColourModeV1>,
    /// 0..=127
    #[serde(default, deserialize_with = "opt_or_plain")]
    pub strike_sensitivity: Option<u8>,
    /// 0..=127
    #[serde(default, deserialize_with = "opt_or_plain")]
    pub pressure_sensitivity: Option<u8>,
    /// `None` = untouched, `Some(0)` = explicitly off, `Some(1..=127)` = on with that velocity.
    #[serde(default, deserialize_with = "opt_or_plain")]
    pub fixed_velocity: Option<u8>,
}

/// Value shown by the UI for a control that has not been touched yet.
pub const LUMI_UI_BRIGHTNESS: u8 = 100;
pub const LUMI_UI_SENSITIVITY: u8 = 64;
pub const LUMI_UI_FIXED_VELOCITY: u8 = 100;

fn default_lumi_hint_lead_ms() -> u16 {
    1500
}

impl Default for LumiSettingsV1 {
    fn default() -> Self {
        Self {
            octave_mode: OctaveModeV1::default(),
            light_brightness: None,
            hint_lead_ms: default_lumi_hint_lead_ms(),
            menu_colour_mode: None,
            strike_sensitivity: None,
            pressure_sensitivity: None,
            fixed_velocity: None,
        }
    }
}

impl LumiSettingsV1 {
    /// Clamp every field into its documented range.
    pub fn clamped(mut self) -> Self {
        self.light_brightness = self.light_brightness.map(|v| v.min(100));
        self.hint_lead_ms = self.hint_lead_ms.clamp(500, 3000);
        self.strike_sensitivity = self.strike_sensitivity.map(|v| v.min(127));
        self.pressure_sensitivity = self.pressure_sensitivity.map(|v| v.min(127));
        self.fixed_velocity = self.fixed_velocity.map(|v| v.min(127));
        self
    }
}

#[derive(Serialize, Deserialize)]
pub enum DevicesConfig {
    V1(DevicesConfigV1),
}

impl Default for DevicesConfig {
    fn default() -> Self {
        Self::V1(DevicesConfigV1 {
            output: default_output(),
            input: None,
            separate_channels: default_separate_channels(),
            known_devices: Vec::new(),
        })
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct ColorSchemaV1 {
    pub base: (u8, u8, u8),
    pub dark: (u8, u8, u8),
}

#[derive(Serialize, Deserialize, Clone)]
pub struct AppearanceConfigV1 {
    #[serde(default = "default_color_schema")]
    pub color_schema: Vec<ColorSchemaV1>,

    #[serde(default)]
    pub background_color: (u8, u8, u8),

    #[serde(default = "default_vertical_guidelines")]
    pub vertical_guidelines: bool,

    #[serde(default = "default_horizontal_guidelines")]
    pub horizontal_guidelines: bool,

    #[serde(default = "default_glow")]
    pub glow: bool,
}

#[derive(Serialize, Deserialize)]
pub enum AppearanceConfig {
    V1(AppearanceConfigV1),
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self::V1(AppearanceConfigV1 {
            color_schema: default_color_schema(),
            background_color: Default::default(),
            vertical_guidelines: default_vertical_guidelines(),
            horizontal_guidelines: default_horizontal_guidelines(),
            glow: default_glow(),
        })
    }
}

fn default_piano_range() -> (u8, u8) {
    (21, 108)
}

fn default_speed_multiplier() -> f32 {
    1.0
}

fn default_wait_mode() -> bool {
    false
}

fn default_lumi_color_mode() -> u8 {
    3 // Night mode
}

fn default_lumi_brightness() -> u8 {
    64 // 50%
}

fn default_animation_speed() -> f32 {
    400.0
}

fn default_animation_offset() -> f32 {
    0.0
}

fn default_note_labels() -> bool {
    false
}

fn default_audio_gain() -> f32 {
    0.2
}

pub fn default_playback_gain() -> f32 {
    1.0
}

pub fn default_keyboard_gain() -> f32 {
    1.0
}

fn default_vertical_guidelines() -> bool {
    true
}

fn default_horizontal_guidelines() -> bool {
    true
}

fn default_glow() -> bool {
    true
}

fn default_separate_channels() -> bool {
    false
}

fn default_color_schema() -> Vec<ColorSchemaV1> {
    vec![
        ColorSchemaV1 {
            base: (210, 89, 222),
            dark: (125, 69, 134),
        },
        ColorSchemaV1 {
            base: (93, 188, 255),
            dark: (48, 124, 255),
        },
        ColorSchemaV1 {
            base: (255, 126, 51),
            dark: (192, 73, 0),
        },
        ColorSchemaV1 {
            base: (51, 255, 102),
            dark: (0, 168, 2),
        },
        ColorSchemaV1 {
            base: (255, 51, 129),
            dark: (48, 124, 255),
        },
        ColorSchemaV1 {
            base: (210, 89, 222),
            dark: (125, 69, 134),
        },
    ]
}

fn default_output() -> Option<String> {
    Some("Buildin Synth".into())
}

#[derive(Serialize, Deserialize, Clone, Copy, Default)]
pub enum SortPreference {
    #[default]
    NameAsc,
    NameDesc,
    DifficultyAsc,
    DifficultyDesc,
    PlayCountDesc,
    PlayCountAsc,
    LastPlayedDesc,
    LastPlayedAsc,
    LastScoreDesc,
    LastScoreAsc,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct FilterState {
    #[serde(default)]
    pub difficulty_min: Option<u8>,

    #[serde(default)]
    pub difficulty_max: Option<u8>,

    #[serde(default)]
    pub played_only: bool,

    #[serde(default)]
    pub unplayed_only: bool,

    #[serde(default)]
    pub search_query: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct SongLibraryConfigV1 {
    #[serde(default)]
    pub song_directories: Vec<PathBuf>,

    #[serde(default)]
    pub sort_preference: SortPreference,

    #[serde(default)]
    pub filter_state: FilterState,
}

#[derive(Serialize, Deserialize, Clone)]
pub enum SongLibraryConfig {
    V1(SongLibraryConfigV1),
}

impl Default for SongLibraryConfig {
    fn default() -> Self {
        Self::V1(SongLibraryConfigV1::default())
    }
}

impl SongLibraryConfig {
    pub fn song_directories(&self) -> &Vec<PathBuf> {
        match self {
            SongLibraryConfig::V1(v1) => &v1.song_directories,
        }
    }

    pub fn add_song_directory(&mut self, directory: PathBuf) {
        match self {
            SongLibraryConfig::V1(v1) => {
                if !v1.song_directories.contains(&directory) {
                    v1.song_directories.push(directory);
                }
            }
        }
    }

    pub fn remove_song_directory(&mut self, index: usize) {
        match self {
            SongLibraryConfig::V1(v1) => {
                if index < v1.song_directories.len() {
                    v1.song_directories.remove(index);
                }
            }
        }
    }

    pub fn set_song_directories(&mut self, directories: Vec<PathBuf>) {
        match self {
            SongLibraryConfig::V1(v1) => v1.song_directories = directories,
        }
    }

    pub fn sort_preference(&self) -> SortPreference {
        match self {
            SongLibraryConfig::V1(v1) => v1.sort_preference,
        }
    }

    pub fn set_sort_preference(&mut self, pref: SortPreference) {
        match self {
            SongLibraryConfig::V1(v1) => v1.sort_preference = pref,
        }
    }

    pub fn filter_state(&self) -> &FilterState {
        match self {
            SongLibraryConfig::V1(v1) => &v1.filter_state,
        }
    }

    pub fn set_filter_state(&mut self, filter: FilterState) {
        match self {
            SongLibraryConfig::V1(v1) => v1.filter_state = filter,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct PianoThemeConfigV1 {
    /// Name of the selected theme
    #[serde(default = "default_piano_theme_name")]
    pub theme_name: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub enum PianoThemeConfig {
    V1(PianoThemeConfigV1),
}

impl Default for PianoThemeConfig {
    fn default() -> Self {
        Self::V1(PianoThemeConfigV1::default())
    }
}

impl Default for PianoThemeConfigV1 {
    fn default() -> Self {
        Self {
            theme_name: default_piano_theme_name(),
        }
    }
}

fn default_piano_theme_name() -> String {
    "Modern".to_string()
}

impl PianoThemeConfig {
    pub fn theme_name(&self) -> &str {
        match self {
            PianoThemeConfig::V1(v1) => &v1.theme_name,
        }
    }

    pub fn set_theme_name(&mut self, name: String) {
        match self {
            PianoThemeConfig::V1(v1) => v1.theme_name = name,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RoomV1 {
    Dry,
    #[default]
    SmallRoom,
    Hall,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TouchV1 {
    Soft,
    #[default]
    Normal,
    Hard,
    Fixed,
}

pub const A4_MIN_HZ: f32 = 430.0;
pub const A4_MAX_HZ: f32 = 450.0;
pub const TRIM_MIN_DB: f32 = -12.0;
pub const TRIM_MAX_DB: f32 = 6.0;

fn default_a4_hz() -> f32 {
    440.0
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct ToneV1 {
    #[serde(default)]
    pub room: RoomV1,
    #[serde(default)]
    pub touch: TouchV1,
    #[serde(default = "default_a4_hz")]
    pub a4_hz: f32,
    #[serde(default)]
    pub trim_db: f32,
}

impl Default for ToneV1 {
    fn default() -> Self {
        Self {
            room: RoomV1::default(),
            touch: TouchV1::default(),
            a4_hz: default_a4_hz(),
            trim_db: 0.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BankSelectionV1 {
    pub path: PathBuf,
    #[serde(default)]
    pub bank: u16,
    #[serde(default)]
    pub program: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SoundConfigV1 {
    #[serde(default)]
    pub selection: Option<BankSelectionV1>,
    /// Keyed by full bank path string.
    #[serde(default)]
    pub tones: BTreeMap<String, ToneV1>,
    #[serde(default)]
    pub show_all_instruments: bool,
}

pub fn tone_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl SoundConfigV1 {
    /// Builds the initial sound settings from the legacy synth section.
    pub fn migrate_from(synth: &SynthConfig) -> Self {
        let mut out = Self::default();
        if let Some(path) = synth.soundfont_path() {
            out.selection = Some(BankSelectionV1 {
                path: path.clone(),
                bank: 0,
                program: 0,
            });
            let tone = ToneV1 {
                touch: if synth.velocity_enabled() {
                    TouchV1::Normal
                } else {
                    TouchV1::Fixed
                },
                ..ToneV1::default()
            };
            out.tones.insert(tone_key(path), tone);
        }
        out
    }
}

/// Chooses which bank file to load. A selected file that no longer exists
/// falls back to the bundled bank and reports its file name; the config
/// entry itself is never touched.
pub fn resolve_selection(
    sel: Option<&BankSelectionV1>,
    exists: impl Fn(&Path) -> bool,
    bundled: Option<PathBuf>,
) -> (Option<PathBuf>, Option<String>) {
    match sel {
        Some(s) if exists(&s.path) => (Some(s.path.clone()), None),
        Some(s) => {
            let name = s
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| s.path.to_string_lossy().into_owned());
            (bundled, Some(name))
        }
        None => (bundled, None),
    }
}
