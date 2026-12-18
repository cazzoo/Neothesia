//! Audio capture for the microphone device. The `AudioCapture` trait keeps the device
//! manager testable without an audio stack; `CpalCapture` is the real implementation.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// Receives mono samples and the sample rate they were captured at.
pub type AudioSink = Box<dyn FnMut(&[f32], u32) + Send>;

/// How long `CpalCapture` waits for the capture thread to open the stream.
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub struct MicSettings {
    /// Input device name; `None` = system default.
    pub input_device: Option<String>,
    /// Calibrated round-trip delay, applied by the game when scoring.
    pub latency_ms: f32,
    /// Calibrated background level in dBFS.
    pub noise_floor_db: f32,
    /// -12..=12 dB added to the detection threshold (positive = needs louder notes).
    pub sensitivity_db: f32,
}

impl Default for MicSettings {
    fn default() -> Self {
        Self {
            input_device: None,
            latency_ms: 0.0,
            noise_floor_db: -60.0,
            sensitivity_db: 0.0,
        }
    }
}

impl MicSettings {
    /// Level a note must exceed to register: noise floor + 12 dB + `sensitivity_db`.
    pub fn threshold_db(&self) -> f32 {
        self.noise_floor_db + 12.0 + self.sensitivity_db
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicStatus {
    Off,
    /// The capture is being opened (it can block on a permission prompt).
    Starting,
    Running,
    Unavailable(String),
}

pub trait AudioCapture: Send {
    /// Begins capturing from `device` (`None` = default input). `sink` is called from the
    /// audio thread with mono samples and their sample rate. Must not block: opening may
    /// finish later, see `poll_start`.
    fn start(&mut self, device: Option<&str>, sink: AudioSink) -> Result<(), String>;
    /// Result of the latest `start`: `None` while it is still opening.
    fn poll_start(&mut self) -> Option<Result<(), String>> {
        Some(Ok(()))
    }
    fn stop(&mut self);
    fn list_inputs(&self) -> Result<Vec<String>, String>;
}

/// A capture thread that has not reported yet.
struct Pending {
    stop: Sender<()>,
    thread: JoinHandle<()>,
    ready: Receiver<Result<(), String>>,
    since: Instant,
}

/// Capture through the platform's audio host. The stream lives on its own thread because
/// `cpal::Stream` is not `Send` everywhere; opening happens there too, so `start` never
/// blocks the caller.
#[derive(Default)]
pub struct CpalCapture {
    pending: Option<Pending>,
    running: Option<(Sender<()>, JoinHandle<()>)>,
}

impl CpalCapture {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for CpalCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AudioCapture for CpalCapture {
    fn start(&mut self, device: Option<&str>, sink: AudioSink) -> Result<(), String> {
        self.stop();
        let device = device.map(str::to_owned);
        let (stop_tx, stop_rx) = channel::<()>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        let thread = std::thread::Builder::new()
            .name("mic-capture".into())
            .spawn(move || match open_stream(device.as_deref(), sink) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    // Hold the stream until asked to stop (or the owner is dropped).
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| format!("cannot start capture thread: {e}"))?;
        self.pending = Some(Pending {
            stop: stop_tx,
            thread,
            ready: ready_rx,
            since: Instant::now(),
        });
        Ok(())
    }

    fn poll_start(&mut self) -> Option<Result<(), String>> {
        let p = self.pending.as_ref()?;
        match p.ready.try_recv() {
            Ok(Ok(())) => {
                let p = self.pending.take()?;
                self.running = Some((p.stop, p.thread));
                Some(Ok(()))
            }
            Ok(Err(e)) => {
                let p = self.pending.take()?;
                let _ = p.thread.join();
                Some(Err(e))
            }
            Err(TryRecvError::Empty) if p.since.elapsed() < START_TIMEOUT => None,
            Err(TryRecvError::Empty) => {
                // Dropping the sender lets the thread exit by itself if it ever gets that far.
                self.pending = None;
                Some(Err("timed out opening the audio input".into()))
            }
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                Some(Err("the capture thread ended unexpectedly".into()))
            }
        }
    }

    fn stop(&mut self) {
        // A still-opening thread is detached: it sees the stop request and closes by itself.
        if let Some(p) = self.pending.take() {
            let _ = p.stop.send(());
        }
        if let Some((stop, thread)) = self.running.take() {
            let _ = stop.send(());
            let _ = thread.join();
        }
    }

    fn list_inputs(&self) -> Result<Vec<String>, String> {
        let host = cpal::default_host();
        let devices = host.input_devices().map_err(|e| e.to_string())?;
        Ok(devices
            .filter_map(|d| d.description().ok().map(|d| d.name().to_string()))
            .collect())
    }
}

fn open_stream(name: Option<&str>, mut sink: AudioSink) -> Result<cpal::Stream, String> {
    use cpal::Sample;
    let host = cpal::default_host();
    let device = match name {
        Some(name) => host
            .input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.description().is_ok_and(|d| d.name() == name))
            .ok_or_else(|| format!("input device '{name}' not found"))?,
        None => host
            .default_input_device()
            .ok_or_else(|| "no audio input device".to_string())?,
    };
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let rate = config.sample_rate;

    macro_rules! build {
        ($t:ty) => {{
            let mut mono: Vec<f32> = Vec::new();
            device.build_input_stream(
                &config,
                move |data: &[$t], _: &cpal::InputCallbackInfo| {
                    mono.clear();
                    mono.extend(data.chunks(channels).map(|frame| {
                        let sum: f32 = frame.iter().map(|&s| s.to_sample::<f32>()).sum();
                        sum / frame.len() as f32
                    }));
                    sink(&mono, rate);
                },
                |err| log::error!("microphone stream error: {err}"),
                None,
            )
        }};
    }
    let stream = match format {
        cpal::SampleFormat::F32 => build!(f32),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::U16 => build!(u16),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::I8 => build!(i8),
        cpal::SampleFormat::U8 => build!(u8),
        cpal::SampleFormat::F64 => build!(f64),
        other => return Err(format!("unsupported sample format {other}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_follows_floor_and_sensitivity() {
        let mut s = MicSettings::default();
        assert_eq!(s.threshold_db(), -48.0);
        s.sensitivity_db = 12.0;
        assert_eq!(s.threshold_db(), -36.0);
        s.sensitivity_db = -12.0;
        assert_eq!(s.threshold_db(), -60.0);
    }

    #[test]
    fn cpal_capture_fails_gracefully_without_device() {
        // Containers and CI have no audio input: this must be an Err, never a panic.
        let mut c = CpalCapture::new();
        assert!(c.start(Some("definitely not a device"), Box::new(|_, _| {})).is_ok());
        let t0 = Instant::now();
        let r = loop {
            if let Some(r) = c.poll_start() {
                break r;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "never finished");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(r.is_err());
        c.stop();
        let _ = c.list_inputs();
    }
}
