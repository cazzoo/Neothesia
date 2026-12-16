use std::{error::Error, rc::Rc, sync::mpsc::Receiver};

use crate::output_manager::OutputDescriptor;
use crate::sound::loader::BankPayload;
use crate::sound::tone::ReverbSetting;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use midi_file::midly::{self, num::u4};

#[cfg(all(feature = "fluid-synth", not(feature = "oxi-synth")))]
const SAMPLES_SIZE: usize = 1410;

pub struct SynthBackend {
    _host: cpal::Host,
    device: cpal::Device,

    stream_config: cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    gain: f32,
}

impl SynthBackend {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();

        let device = host
            .default_output_device()
            .ok_or("failed to find a default output device")?;

        let config = device.default_output_config()?;
        let sample_format = config.sample_format();

        let stream_config: cpal::StreamConfig = config.into();

        Ok(Self {
            _host: host,
            device,

            stream_config,
            sample_format,
            gain: 0.2,
        })
    }

    fn run<T: cpal::SizedSample + cpal::FromSample<f32>>(
        &self,
        rx: Receiver<SynthEvent>,
    ) -> cpal::Stream {
        #[cfg(all(feature = "fluid-synth", not(feature = "oxi-synth")))]
        let mut source = FluidSource(fluidsynth_adapter(
            self,
            rx,
            &crate::utils::resources::default_sf2().unwrap_or_default(),
        ));

        #[cfg(all(feature = "oxi-synth", not(feature = "fluid-synth")))]
        let mut source = OxiEngine::new(self.stream_config.sample_rate as f32, self.gain, rx);

        let err_fn = |err| eprintln!("an error occurred on stream: {err}");

        let channels = self.stream_config.channels as usize;

        let stream = self
            .device
            .build_output_stream(
                &self.stream_config,
                move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
                    // Take every pending event once per callback; never block.
                    source.drain();
                    for frame in output.chunks_mut(channels) {
                        let (l, r) = source.next_frame();

                        let l = T::from_sample(l);
                        let r = T::from_sample(r);

                        let channels = [l, r];

                        for (id, sample) in frame.iter_mut().enumerate() {
                            *sample = channels[id % 2];
                        }
                    }
                },
                err_fn,
                None,
            )
            .unwrap();
        stream.play().unwrap();

        stream
    }

    pub fn new_output_connection(&mut self) -> SynthOutputConnection {
        let (tx, rx) = std::sync::mpsc::channel::<SynthEvent>();
        let stream = match self.sample_format {
            cpal::SampleFormat::I8 => self.run::<i8>(rx),
            cpal::SampleFormat::I16 => self.run::<i16>(rx),
            cpal::SampleFormat::I32 => self.run::<i32>(rx),
            cpal::SampleFormat::I64 => self.run::<i64>(rx),

            cpal::SampleFormat::U8 => self.run::<u8>(rx),
            cpal::SampleFormat::U16 => self.run::<u16>(rx),
            cpal::SampleFormat::U32 => self.run::<u32>(rx),
            cpal::SampleFormat::U64 => self.run::<u64>(rx),

            cpal::SampleFormat::F32 => self.run::<f32>(rx),
            cpal::SampleFormat::F64 => self.run::<f64>(rx),
            sample_format => unimplemented!("Unsupported sample format '{sample_format}'"),
        };

        SynthOutputConnection {
            _stream: Rc::new(stream),
            tx,
        }
    }

    pub fn get_outputs(&self) -> Vec<OutputDescriptor> {
        vec![OutputDescriptor::Synth(None)]
    }
}

pub enum SynthEvent {
    SetGain(f32),
    Midi(oxisynth::MidiEvent),
    /// Fallback font (bundled); also used for the chosen bank until one is swapped in.
    SetDefaultBank(Box<BankPayload>),
    /// Replace the chosen bank (`None`: use the default font) and select its preset.
    SwapBank(Option<Box<BankPayload>>, (u16, u16)),
    /// Same bank, different preset.
    SelectPreset(u16, u16),
    /// Preview on channel 15: with a bank it is added temporarily, without one the chosen font is used.
    PreviewStart(Option<Box<BankPayload>>, (u16, u16)),
    /// Silences channel 15, drops the temporary preview bank and restores channel 15.
    PreviewEnd,
    SetTone {
        reverb: ReverbSetting,
        tuning: Box<[f64; 128]>,
        trim: f32,
    },
}

#[derive(Clone)]
pub struct SynthOutputConnection {
    _stream: Rc<cpal::Stream>,
    tx: std::sync::mpsc::Sender<SynthEvent>,
}

impl SynthOutputConnection {
    pub fn midi_event(&self, channel: u4, msg: midly::MidiMessage) {
        let event = libmidi_to_oxisynth_event(channel, msg);
        self.tx.send(SynthEvent::Midi(event)).ok();
    }

    pub fn set_gain(&self, gain: f32) {
        self.tx.send(SynthEvent::SetGain(gain)).ok();
    }

    pub fn set_default_bank(&self, bank: BankPayload) {
        self.tx.send(SynthEvent::SetDefaultBank(Box::new(bank))).ok();
    }

    pub fn swap_bank(&self, bank: Option<BankPayload>, preset: (u16, u16)) {
        self.tx
            .send(SynthEvent::SwapBank(bank.map(Box::new), preset))
            .ok();
    }

    pub fn select_preset(&self, preset: (u16, u16)) {
        self.tx.send(SynthEvent::SelectPreset(preset.0, preset.1)).ok();
    }

    pub fn start_preview(&self, bank: Option<BankPayload>, preset: (u16, u16)) {
        self.tx
            .send(SynthEvent::PreviewStart(bank.map(Box::new), preset))
            .ok();
    }

    pub fn end_preview(&self) {
        self.tx.send(SynthEvent::PreviewEnd).ok();
    }

    pub fn set_tone(&self, reverb: ReverbSetting, tuning: [f64; 128], trim: f32) {
        self.tx
            .send(SynthEvent::SetTone {
                reverb,
                tuning: Box::new(tuning),
                trim,
            })
            .ok();
    }

    pub fn stop_all(&self) {
        for channel in 0..16 {
            self.tx
                .send(SynthEvent::Midi(oxisynth::MidiEvent::AllNotesOff {
                    channel,
                }))
                .ok();
            self.tx
                .send(SynthEvent::Midi(oxisynth::MidiEvent::AllSoundOff {
                    channel,
                }))
                .ok();
        }
    }
}

trait SynthSource {
    /// Applies every pending event.
    fn drain(&mut self);
    fn next_frame(&mut self) -> (f32, f32);
}

#[cfg(all(feature = "fluid-synth", not(feature = "oxi-synth")))]
struct FluidSource<F: FnMut() -> (f32, f32)>(F);

#[cfg(all(feature = "fluid-synth", not(feature = "oxi-synth")))]
impl<F: FnMut() -> (f32, f32)> SynthSource for FluidSource<F> {
    fn drain(&mut self) {}
    fn next_frame(&mut self) -> (f32, f32) {
        (self.0)()
    }
}

fn libmidi_to_oxisynth_event(channel: u4, message: midly::MidiMessage) -> oxisynth::MidiEvent {
    let channel = channel.as_int();
    match message {
        midly::MidiMessage::NoteOff { key, .. } => oxisynth::MidiEvent::NoteOff {
            channel,
            key: key.as_int(),
        },
        midly::MidiMessage::NoteOn { key, vel } => oxisynth::MidiEvent::NoteOn {
            channel,
            key: key.as_int(),
            vel: vel.as_int(),
        },
        midly::MidiMessage::Aftertouch { key, vel } => oxisynth::MidiEvent::PolyphonicKeyPressure {
            channel,
            key: key.as_int(),
            value: vel.as_int(),
        },
        midly::MidiMessage::Controller { controller, value } => {
            oxisynth::MidiEvent::ControlChange {
                channel,
                ctrl: controller.as_int(),
                value: value.as_int(),
            }
        }
        midly::MidiMessage::ProgramChange { program } => oxisynth::MidiEvent::ProgramChange {
            channel,
            program_id: program.as_int(),
        },
        midly::MidiMessage::ChannelAftertouch { vel } => oxisynth::MidiEvent::ChannelPressure {
            channel,
            value: vel.as_int(),
        },
        midly::MidiMessage::PitchBend { bend } => oxisynth::MidiEvent::PitchBend {
            channel,
            value: bend.0.as_int(),
        },
    }
}

#[cfg(all(feature = "oxi-synth", not(feature = "fluid-synth")))]
pub use oxi_engine::OxiEngine;

#[cfg(all(feature = "oxi-synth", not(feature = "fluid-synth")))]
mod oxi_engine {
    use std::collections::HashSet;
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::Arc;

    use super::{SynthEvent, SynthSource};
    use crate::sound::engine::{swap_sequence, SynthCmd};
    use crate::sound::loader::BankPayload;
    use crate::sound::router::{ChannelRouter, FontPick, ProgramTarget};
    use crate::sound::tone::ReverbSetting;

    type Presets = Arc<HashSet<(u16, u16)>>;

    /// The synth plus everything the audio callback needs to route and swap banks.
    pub struct OxiEngine {
        synth: oxisynth::Synth,
        rx: Receiver<SynthEvent>,
        /// Dropped fonts are freed on another thread, never in the callback.
        trash: Sender<oxisynth::SoundFont>,
        base_gain: f32,
        trim: f32,
        default: Option<(oxisynth::SoundFontId, Presets)>,
        chosen: Option<(oxisynth::SoundFontId, Presets)>,
        chosen_preset: (u16, u16),
        /// Font added only for a preview of a bank that is not the chosen one.
        preview_font: Option<oxisynth::SoundFontId>,
        router: ChannelRouter,
        held: Vec<(u8, u8)>,
        tuning: Option<[f64; 128]>,
    }

    impl OxiEngine {
        pub fn new(sample_rate: f32, gain: f32, rx: Receiver<SynthEvent>) -> Self {
            let mut synth = oxisynth::Synth::new(oxisynth::SynthDescriptor {
                sample_rate,
                gain,
                ..Default::default()
            })
            .expect("synth settings are valid");

            synth.set_reverb_params(&oxisynth::ReverbParams {
                roomsize: 0.5,
                damp: 0.3,
                width: 0.8,
                level: 0.7,
            });
            synth.set_chorus_params(&oxisynth::ChorusParams {
                nr: 4,
                level: 0.55,
                speed: 0.36,
                depth: 3.6,
                mode: Default::default(),
            });

            let (trash, trash_rx) = std::sync::mpsc::channel::<oxisynth::SoundFont>();
            std::thread::Builder::new()
                .name("bank-trash".into())
                .spawn(move || while trash_rx.recv().is_ok() {})
                .ok();

            Self {
                synth,
                rx,
                trash,
                base_gain: gain,
                trim: 1.0,
                default: None,
                chosen: None,
                chosen_preset: (0, 0),
                preview_font: None,
                router: ChannelRouter::new((0, 0), Box::new(|_, _| false)),
                held: Vec::new(),
                tuning: None,
            }
        }

        fn apply_gain(&mut self) {
            self.synth.set_gain(self.base_gain * self.trim);
        }

        fn font_id(&self, pick: FontPick) -> Option<oxisynth::SoundFontId> {
            let d = self.default.as_ref().map(|d| d.0);
            let c = self.chosen.as_ref().map(|c| c.0);
            match pick {
                FontPick::Chosen => c.or(d),
                FontPick::Default => d.or(c),
            }
        }

        fn select(&mut self, channel: u8, target: ProgramTarget) {
            let Some(id) = self.font_id(target.font) else {
                return;
            };
            if self
                .synth
                .select_program(channel, id, target.bank, target.program as u8)
                .is_err()
            {
                // Missing preset: stay audible on the first preset of the font.
                self.synth.select_program(channel, id, 0, 0).ok();
            }
        }

        /// Rebuilds the router and points every channel at its preset.
        fn rebuild(&mut self) {
            let presets: Presets = self
                .chosen
                .as_ref()
                .or(self.default.as_ref())
                .map(|c| c.1.clone())
                .unwrap_or_default();
            // Per-channel programs survive a swap; they resolve against the new font.
            self.router.reconfigure(
                self.chosen_preset,
                Box::new(move |bank, program| presets.contains(&(bank, program))),
            );
            for (channel, target) in self.router.targets() {
                self.select(channel, target);
            }
            self.apply_tuning();
        }

        fn apply_tuning(&mut self) {
            if let Some(table) = self.tuning {
                for channel in 0..16u8 {
                    self.synth
                        .set_tuning(channel, Some(oxisynth::Tuning::new_key_tuning(table)))
                        .ok();
                }
            }
        }

        fn run_cmds(&mut self, cmds: &[SynthCmd]) {
            for cmd in cmds {
                let event = match *cmd {
                    SynthCmd::ReleaseKey { channel, key } => {
                        oxisynth::MidiEvent::NoteOff { channel, key }
                    }
                    SynthCmd::ReleaseAll(channel) => oxisynth::MidiEvent::AllNotesOff { channel },
                    SynthCmd::Mute(channel) => oxisynth::MidiEvent::AllSoundOff { channel },
                };
                self.synth.send_event(event).ok();
            }
        }

        fn discard(&mut self, id: oxisynth::SoundFontId) {
            if let Some(font) = self.synth.remove_font(id, false) {
                self.trash.send(font).ok();
            }
        }

        fn set_default(&mut self, bank: BankPayload) {
            let cmds = swap_sequence(&self.held);
            self.run_cmds(&cmds);
            self.held.clear();
            if let Some((old, _)) = self.default.take() {
                self.discard(old);
            }
            let id = self.synth.add_font(bank.font, false);
            self.default = Some((id, bank.presets));
            self.rebuild();
        }

        fn swap_bank(&mut self, bank: Option<Box<BankPayload>>, preset: (u16, u16)) {
            // Release held notes first, then replace the font on the running synth.
            let cmds = swap_sequence(&self.held);
            self.run_cmds(&cmds);
            self.held.clear();
            if let Some((old, _)) = self.chosen.take() {
                self.discard(old);
            }
            if let Some(bank) = bank {
                let bank = *bank;
                let id = self.synth.add_font(bank.font, false);
                self.chosen = Some((id, bank.presets));
            }
            self.chosen_preset = preset;
            self.rebuild();
        }

        fn end_preview(&mut self) {
            self.synth
                .send_event(oxisynth::MidiEvent::AllSoundOff {
                    channel: crate::sound::router::PREVIEW_CHANNEL,
                })
                .ok();
            if let Some(id) = self.preview_font.take() {
                self.discard(id);
            }
            let target = self.router.targets()[crate::sound::router::PREVIEW_CHANNEL as usize].1;
            self.select(crate::sound::router::PREVIEW_CHANNEL, target);
        }

        fn start_preview(&mut self, bank: Option<Box<BankPayload>>, preset: (u16, u16)) {
            self.end_preview();
            let id = match bank {
                Some(bank) => {
                    let id = self.synth.add_font(bank.font, false);
                    self.preview_font = Some(id);
                    Some(id)
                }
                None => self.font_id(FontPick::Chosen),
            };
            let Some(id) = id else { return };
            let ch = crate::sound::router::PREVIEW_CHANNEL;
            if self
                .synth
                .select_program(ch, id, preset.0 as u32, preset.1 as u8)
                .is_err()
            {
                self.synth.select_program(ch, id, 0, 0).ok();
            }
        }

        fn track(&mut self, event: &oxisynth::MidiEvent) {
            use oxisynth::MidiEvent as E;
            match *event {
                E::NoteOn { channel, key, vel } if vel > 0 => {
                    if !self.held.contains(&(channel, key)) {
                        self.held.push((channel, key));
                    }
                }
                E::NoteOn { channel, key, .. } | E::NoteOff { channel, key } => {
                    self.held.retain(|&h| h != (channel, key));
                }
                E::AllNotesOff { channel } | E::AllSoundOff { channel } => {
                    self.held.retain(|h| h.0 != channel);
                }
                _ => {}
            }
        }

        fn midi(&mut self, event: oxisynth::MidiEvent) {
            match event {
                oxisynth::MidiEvent::ProgramChange {
                    channel,
                    program_id,
                } => {
                    let target = self.router.program_change(channel, program_id);
                    self.select(channel, target);
                }
                oxisynth::MidiEvent::SystemReset => {
                    self.held.clear();
                    self.synth.send_event(event).ok();
                    self.router.reset();
                    self.rebuild();
                }
                event => {
                    self.track(&event);
                    self.synth.send_event(event).ok();
                }
            }
        }

        fn handle(&mut self, event: SynthEvent) {
            match event {
                SynthEvent::SetGain(gain) => {
                    self.base_gain = gain;
                    self.apply_gain();
                }
                SynthEvent::Midi(event) => self.midi(event),
                SynthEvent::SetDefaultBank(bank) => self.set_default(*bank),
                SynthEvent::SwapBank(bank, preset) => self.swap_bank(bank, preset),
                SynthEvent::SelectPreset(bank, program) => {
                    self.chosen_preset = (bank, program);
                    self.rebuild();
                }
                SynthEvent::PreviewStart(bank, preset) => self.start_preview(bank, preset),
                SynthEvent::PreviewEnd => self.end_preview(),
                SynthEvent::SetTone {
                    reverb: ReverbSetting { roomsize, damp, width, level },
                    tuning,
                    trim,
                } => {
                    self.synth.set_reverb_params(&oxisynth::ReverbParams {
                        roomsize,
                        damp,
                        width,
                        level,
                    });
                    self.tuning = Some(*tuning);
                    self.apply_tuning();
                    self.trim = trim;
                    self.apply_gain();
                }
            }
        }
    }

    impl SynthSource for OxiEngine {
        fn drain(&mut self) {
            while let Ok(event) = self.rx.try_recv() {
                self.handle(event);
            }
        }

        fn next_frame(&mut self) -> (f32, f32) {
            self.synth.read_next()
        }
    }
}
#[cfg(all(feature = "fluid-synth", not(feature = "oxi-synth")))]
fn fluidsynth_adapter<'a>(
    this: &SynthBackend,
    rx: Receiver<SynthEvent>,
    path: &std::path::Path,
) -> impl FnMut() -> (f32, f32) + 'a {
    use fluidlite::{IsSettings, Settings};

    let synth = {
        let sample_rate = this.stream_config.sample_rate.0;

        let settings = Settings::new().unwrap();

        let rate = settings.pick::<_, f64>("synth.sample-rate").unwrap();
        rate.set(sample_rate as f64);

        let synth = fluidlite::Synth::new(settings).unwrap();
        synth.sfload(path, true).unwrap();

        synth
    };

    let mut sample_clock = 0;
    let mut buff: [f32; SAMPLES_SIZE] = [0.0f32; SAMPLES_SIZE];

    move || {
        let l = buff[sample_clock];
        let r = buff[sample_clock + 1];

        sample_clock += 2;

        if sample_clock == SAMPLES_SIZE {
            let buff: &mut [f32] = buff.as_mut();
            synth.write(buff).unwrap();
            sample_clock = 0;
        }

        if let Ok(e) = rx.try_recv() {
            match e {
                SynthEvent::SetGain(_g) => {
                    // TODO
                }
                SynthEvent::SetDefaultBank(_)
                | SynthEvent::SwapBank(..)
                | SynthEvent::SelectPreset(..)
                | SynthEvent::PreviewStart(..)
                | SynthEvent::PreviewEnd
                | SynthEvent::SetTone { .. } => {}
                SynthEvent::Midi(e) => match e {
                    oxisynth::MidiEvent::NoteOn { channel, key, vel } => {
                        synth.note_on(channel as u32, key as u32, vel as u32).ok();
                    }
                    oxisynth::MidiEvent::NoteOff { channel, key } => {
                        synth.note_off(channel as u32, key as u32).ok();
                    }
                    oxisynth::MidiEvent::PitchBend { channel, value } => {
                        synth.pitch_bend(channel as u32, value as u32).ok();
                    }
                    oxisynth::MidiEvent::ProgramChange {
                        channel,
                        program_id,
                    } => {
                        synth.program_change(channel as u32, program_id as u32).ok();
                    }
                    oxisynth::MidiEvent::ChannelPressure { channel, value } => {
                        synth.channel_pressure(channel as u32, value as u32).ok();
                    }
                    oxisynth::MidiEvent::PolyphonicKeyPressure {
                        channel,
                        key,
                        value,
                    } => {
                        synth
                            .key_pressure(channel as u32, key as u32, value as u32)
                            .ok();
                    }
                    oxisynth::MidiEvent::SystemReset => {
                        synth.system_reset().ok();
                    }
                    oxisynth::MidiEvent::ControlChange {
                        channel,
                        ctrl,
                        value,
                    } => {
                        synth.cc(channel as u32, ctrl as u32, value as u32).ok();
                    }
                    // TODO: Where are those for fluidsynth?
                    oxisynth::MidiEvent::AllNotesOff { .. } => {}
                    oxisynth::MidiEvent::AllSoundOff { .. } => {}
                },
            }
        }

        (l, r)
    }
}

#[cfg(all(test, feature = "oxi-synth", not(feature = "fluid-synth")))]
mod tests {
    use super::*;
    use crate::sound::loader::load_bank;

    fn sin_wave() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sin_wave.sf2")
    }

    fn energy(engine: &mut OxiEngine, frames: usize) -> f32 {
        (0..frames)
            .map(|_| {
                let (l, r) = engine.next_frame();
                l.abs() + r.abs()
            })
            .sum()
    }

    #[test]
    fn swap_while_key_held_leaves_no_stuck_note() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut engine = OxiEngine::new(44100.0, 0.5, rx);
        tx.send(SynthEvent::SetDefaultBank(Box::new(load_bank(&sin_wave()).unwrap().song)))
            .unwrap();
        tx.send(SynthEvent::SetTone {
            reverb: crate::sound::tone::reverb_for(neothesia_core::config::RoomV1::Dry),
            tuning: Box::new(crate::sound::tone::tuning_table(440.0)),
            trim: 1.0,
        })
        .unwrap();
        tx.send(SynthEvent::Midi(oxisynth::MidiEvent::NoteOn { channel: 0, key: 60, vel: 100 }))
            .unwrap();
        engine.drain();
        assert!(energy(&mut engine, 2000) > 0.0, "note sounds");

        let bank = load_bank(&sin_wave()).unwrap().song;
        tx.send(SynthEvent::SwapBank(Some(Box::new(bank)), (0, 0))).unwrap();
        engine.drain();
        energy(&mut engine, 4000); // effect tails
        assert!(energy(&mut engine, 4000) < 0.01, "held note released by the swap");
    }

    #[test]
    fn missing_default_and_chosen_does_not_panic() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut engine = OxiEngine::new(44100.0, 0.5, rx);
        tx.send(SynthEvent::Midi(oxisynth::MidiEvent::NoteOn { channel: 0, key: 60, vel: 100 }))
            .unwrap();
        tx.send(SynthEvent::SwapBank(None, (0, 0))).unwrap();
        engine.drain();
        assert!(energy(&mut engine, 500) < 0.01);
    }
}
