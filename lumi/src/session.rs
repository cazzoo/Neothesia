//! Clock-injected LUMI session: handshake, LED program upload, readiness
//! challenge, key writes and keep-alive. Pure state machine: `poll(now, incoming)`
//! returns the SysEx messages to send.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::codec::{
    DeviceCommand, DeviceMessage, HEAP_SIZE, HostMessage, PIXEL_HEAP_OFFSET, PROGRAM, decode,
    encode, heap_diff_packets, rgb565,
};
use crate::factory::{DEVICE_ID as FACTORY_INDEX, factory_octave};

const BEGIN_RESEND: Duration = Duration::from_millis(200);
const PING_INTERVAL: Duration = Duration::from_millis(400);
const API_LOST_AFTER: Duration = Duration::from_secs(6);
const RETRANSMIT_AFTER: Duration = Duration::from_millis(250);
/// Settle time after the first ACK before the upload starts (end/begin ACK burst).
const UPLOAD_SETTLE: Duration = Duration::from_millis(250);
/// Longest wait after the first ACK for Version/Topology before uploading anyway.
const INFO_WAIT: Duration = Duration::from_millis(500);
/// While Lost: re-send a topology request this often.
const LOST_PROBE_INTERVAL: Duration = Duration::from_secs(1);
/// ACK counters this far ahead of the last seen one are ping/begin/end ACKs
/// advancing the device-wide counter; anything further off is a device reset.
const ACK_FORWARD_WINDOW: u16 = 128;
/// ACK counters up to this far behind the last seen one are stale duplicates.
const ACK_STALE_WINDOW: u16 = 16;
const CHALLENGE_RESEND: Duration = Duration::from_millis(250);
/// 30 writes/s at most (a hair over 1/30 s so a one second window holds <= 30).
const PIXEL_INTERVAL: Duration = Duration::from_millis(34);
const MAX_IN_FLIGHT_BYTES: usize = 200;
const COUNTER_MASK: u16 = 0x3FF;
const CHALLENGE_MAGIC: i32 = 0x424C4544;
const CONFIG_OCTAVE: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Handshaking,
    Uploading,
    Challenging,
    Ready,
    Lost,
    Ended,
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionStats {
    /// Heap (shared data change) packets sent, retransmits included.
    pub packets_sent: u32,
    pub retransmits: u32,
    pub acks: u32,
    /// Full re-uploads forced by an ACK that meant "device heap lost".
    pub reuploads: u32,
    /// Times the session went Lost (no response for 6 s).
    pub lost_count: u32,
    /// ACKs ahead of the last one (no in-flight match) that reseeded the index.
    pub ack_reseeds: u32,
    pub firmware: Option<String>,
}

struct Packet {
    index: u16,
    bytes: Vec<u8>,
    sent_at: Instant,
    /// Set on the last packet of a group: the device heap once it is ACKed.
    completes: Option<Vec<u8>>,
}

impl Packet {
    fn payload_size(&self) -> usize {
        self.bytes.len().saturating_sub(8)
    }
}

pub struct LumiSession {
    topology_index: u8,
    state: SessionState,
    stats: SessionStats,

    keys: [[u8; 3]; 24],
    octave: Option<(i8, i8, i8)>,
    pending_octave: Option<i8>,
    pending_octave_request: bool,
    pending_end: bool,
    pending_factory_sync: bool,

    // handshake
    begin_sent: bool,
    end_sent_this_run: bool,
    last_begin: Option<Instant>,
    last_heard: Option<Instant>,
    api_connected: bool,
    first_ack_at: Option<Instant>,
    /// A Version or Topology reply has been seen since the handshake began.
    info_seen: bool,
    last_lost_probe: Option<Instant>,
    last_ping: Option<Instant>,
    failed_end_sent: bool,

    // heap
    confirmed: Option<Vec<u8>>,
    last_ack: Option<u16>,
    unsent: VecDeque<Packet>,
    in_flight: VecDeque<Packet>,
    last_pixel_write: Option<Instant>,

    // challenge
    nonce: i32,
    nonce_counter: u32,
    last_challenge: Option<Instant>,
}

fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

impl LumiSession {
    pub fn new(topology_index: u8) -> Self {
        Self {
            topology_index,
            state: SessionState::Idle,
            stats: SessionStats::default(),
            keys: [[0; 3]; 24],
            octave: None,
            pending_octave: None,
            pending_octave_request: false,
            pending_end: false,
            pending_factory_sync: false,
            begin_sent: false,
            end_sent_this_run: false,
            last_begin: None,
            last_heard: None,
            api_connected: false,
            first_ack_at: None,
            info_seen: false,
            last_lost_probe: None,
            last_ping: None,
            failed_end_sent: false,
            confirmed: None,
            last_ack: None,
            unsent: VecDeque::new(),
            in_flight: VecDeque::new(),
            last_pixel_write: None,
            nonce: 0,
            nonce_counter: 0,
            last_challenge: None,
        }
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn stats(&self) -> &SessionStats {
        &self.stats
    }

    /// `(value, min, max)` of the octave from the last config update.
    pub fn octave(&self) -> Option<(i8, i8, i8)> {
        self.octave
    }

    /// Idle/Ended/Lost -> Handshaking (full re-upload). No-op otherwise.
    pub fn start(&mut self, now: Instant) {
        if matches!(
            self.state,
            SessionState::Idle | SessionState::Ended | SessionState::Lost
        ) {
            if matches!(self.state, SessionState::Idle | SessionState::Ended) {
                self.end_sent_this_run = false;
                self.stats = SessionStats::default();
            }
            self.restart_handshake(now);
        }
    }

    /// Queue endAPIMode once and stop; pending pixels are dropped.
    pub fn end(&mut self, _now: Instant) {
        match self.state {
            SessionState::Idle | SessionState::Ended | SessionState::Failed(_) => {}
            SessionState::Lost => {
                // The link may be back and the device still in API mode.
                self.pending_end = true;
                self.state = SessionState::Ended;
            }
            _ => {
                self.pending_end = self.begin_sent;
                self.state = SessionState::Ended;
            }
        }
        self.clear_heap_queues();
        self.pending_octave = None;
        self.pending_octave_request = false;
    }

    /// Target frame; written when Ready, at most 30 times a second, changed keys only.
    pub fn set_keys(&mut self, colours: [[u8; 3]; 24]) {
        self.keys = colours;
    }

    /// Factory octave command, sent when not uploading.
    pub fn set_octave(&mut self, octave: i8) {
        self.pending_octave = Some(octave);
    }

    pub fn request_octave(&mut self) {
        self.pending_octave_request = true;
    }

    fn restart_handshake(&mut self, now: Instant) {
        self.state = SessionState::Handshaking;
        self.begin_sent = false;
        self.last_begin = None;
        self.api_connected = false;
        self.first_ack_at = None;
        self.info_seen = false;
        self.last_lost_probe = None;
        self.last_ping = None;
        self.last_heard = Some(now);
        self.last_ack = None;
        self.confirmed = None;
        self.failed_end_sent = false;
        self.last_pixel_write = None;
        self.last_challenge = None;
        self.pending_end = false;
        self.pending_factory_sync = false;
        // Fresh nonce so a stale challenge echo from an earlier run is ignored.
        self.bump_nonce();
        self.clear_heap_queues();
    }

    fn clear_heap_queues(&mut self) {
        self.unsent.clear();
        self.in_flight.clear();
    }

    fn enc(&self, msg: &HostMessage) -> Vec<u8> {
        encode(self.topology_index, msg)
    }

    fn base_heap() -> Vec<u8> {
        let mut h = PROGRAM.to_vec();
        h.resize(HEAP_SIZE, 0);
        h
    }

    fn frame_heap(&self) -> Vec<u8> {
        let mut h = Self::base_heap();
        for (k, c) in self.keys.iter().enumerate() {
            let at = PIXEL_HEAP_OFFSET + 2 * k;
            h[at..at + 2].copy_from_slice(&rgb565(c[0], c[1], c[2]));
        }
        h
    }

    fn next_index(&self) -> u16 {
        if let Some(t) = self.in_flight.back() {
            t.index.wrapping_add(1) & COUNTER_MASK
        } else if let Some(a) = self.last_ack {
            a.wrapping_add(1) & COUNTER_MASK
        } else {
            0
        }
    }

    fn in_flight_bytes(&self) -> usize {
        self.in_flight.iter().map(Packet::payload_size).sum()
    }

    fn bump_nonce(&mut self) {
        self.nonce_counter = self.nonce_counter.wrapping_add(1);
        self.nonce = if self.nonce == 0 {
            (self
                .nonce_counter
                .wrapping_mul(2_654_435_761)
                .wrapping_add(12345)
                % 0x7FFF_FFFF) as i32
                + 1
        } else {
            self.nonce % 0x7FFF_FFFF + 1
        };
    }

    /// Queue the full program upload (device heap unknown).
    fn begin_upload(&mut self, now: Instant) {
        self.state = SessionState::Uploading;
        self.confirmed = None;
        self.clear_heap_queues();
        self.last_challenge = None;
        let target = Self::base_heap();
        let first = self.next_index();
        let mut pk = heap_diff_packets(None, &target, first);
        let n = pk.len();
        for (i, m) in pk.drain(..).enumerate() {
            let HostMessage::SharedDataChange { packet_index, .. } = &m else {
                continue;
            };
            self.unsent.push_back(Packet {
                index: *packet_index,
                bytes: self.enc(&m),
                sent_at: now,
                completes: (i + 1 == n).then(|| target.clone()),
            });
        }
    }

    /// ACK handling, following blocksd's remote_heap rules: the counter is
    /// device-wide, so ACKs of pings/begin/end advance it without touching heap
    /// state. Only an ACK that cannot be explained that way means lost heap.
    fn on_ack(&mut self, counter: u16, now: Instant) {
        self.stats.acks += 1;
        let counter = counter & COUNTER_MASK;
        if self.state == SessionState::Handshaking {
            // end/begin ACK burst: just seed the counter; the upload starts later.
            if !self.api_connected {
                self.api_connected = true;
                self.first_ack_at = Some(now);
                self.last_ping = self.last_heard;
                self.pending_factory_sync = true;
            }
            self.last_ack = Some(counter);
            return;
        }
        if self.last_ack == Some(counter) {
            return; // duplicate
        }
        if let Some(pos) = self.in_flight.iter().position(|p| p.index == counter) {
            self.last_ack = Some(counter);
            for p in self.in_flight.drain(..=pos) {
                if let Some(t) = p.completes {
                    self.confirmed = Some(t);
                }
            }
            return;
        }
        let last = self.last_ack.unwrap_or(counter);
        let delta = counter.wrapping_sub(last) & COUNTER_MASK;
        if (1..=ACK_FORWARD_WINDOW).contains(&delta) {
            // Ping/other ACK advanced the device counter: reseed the next index.
            self.stats.ack_reseeds += 1;
            log::debug!("LUMI: ACK {counter} reseeds index (+{delta}, no in-flight match)");
            self.last_ack = Some(counter);
        } else if delta > COUNTER_MASK + 1 - ACK_STALE_WINDOW {
            // Stale duplicate of an older ACK: ignore.
        } else if matches!(
            self.state,
            SessionState::Uploading | SessionState::Challenging | SessionState::Ready
        ) {
            log::warn!("LUMI: unexpected packet counter {counter}, re-uploading");
            self.last_ack = Some(counter);
            self.stats.reuploads += 1;
            self.bump_nonce();
            self.begin_upload(now);
        }
    }

    fn handle_incoming(&mut self, now: Instant, incoming: &[Vec<u8>]) {
        for raw in incoming {
            let Some((idx, _ts, msgs)) = decode(raw) else {
                continue;
            };
            if idx != self.topology_index && idx != FACTORY_INDEX {
                continue;
            }
            self.last_heard = Some(now);
            for m in msgs {
                match m {
                    DeviceMessage::Topology { .. } => self.info_seen = true,
                    DeviceMessage::PacketAck { counter } => self.on_ack(counter, now),
                    DeviceMessage::Version { index, version } if index == self.topology_index => {
                        self.info_seen = true;
                        self.stats.firmware = Some(version.clone());
                        if parse_version(&version).is_some_and(|v| v < (1, 3, 0)) {
                            log::warn!("LUMI firmware {version} is older than 1.3.0");
                            self.clear_heap_queues();
                            self.state = SessionState::Failed("firmware".into());
                        }
                    }
                    DeviceMessage::ProgramEvent(ev) => {
                        if self.state == SessionState::Challenging
                            && ev == [CHALLENGE_MAGIC, 2, self.nonce]
                        {
                            self.state = SessionState::Ready;
                        }
                    }
                    DeviceMessage::ConfigUpdate {
                        item: CONFIG_OCTAVE,
                        value,
                        min,
                        max,
                    } => {
                        let c = |v: i32| v.clamp(i8::MIN as i32, i8::MAX as i32) as i8;
                        self.octave = Some((c(value), c(min), c(max)));
                    }
                    _ => {}
                }
                if matches!(self.state, SessionState::Failed(_)) {
                    return;
                }
            }
        }
    }

    /// Feed incoming SysEx (already reassembled), return SysEx to send.
    pub fn poll(&mut self, now: Instant, incoming: &[Vec<u8>]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        match self.state {
            SessionState::Idle => return out,
            SessionState::Ended => {
                if std::mem::take(&mut self.pending_end) {
                    out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::EndApiMode)));
                }
                return out;
            }
            SessionState::Failed(_) => {
                if !self.failed_end_sent {
                    self.failed_end_sent = true;
                    out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::EndApiMode)));
                }
                return out;
            }
            SessionState::Lost => {
                let back = incoming
                    .iter()
                    .filter_map(|r| decode(r))
                    .any(|(idx, _, msgs)| {
                        (idx == self.topology_index || idx == FACTORY_INDEX) && !msgs.is_empty()
                    });
                if !back {
                    if self
                        .last_lost_probe
                        .is_none_or(|t| now.saturating_duration_since(t) >= LOST_PROBE_INTERVAL)
                    {
                        self.last_lost_probe = Some(now);
                        out.push(
                            self.enc(&HostMessage::DeviceCommand(DeviceCommand::RequestTopology)),
                        );
                    }
                    return out;
                }
                self.restart_handshake(now);
            }
            _ => self.handle_incoming(now, incoming),
        }

        if let SessionState::Failed(_) = self.state {
            self.failed_end_sent = true;
            out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::EndApiMode)));
            return out;
        }

        if self
            .last_heard
            .is_some_and(|t| now.saturating_duration_since(t) > API_LOST_AFTER)
        {
            log::warn!("LUMI: no response for 6 s, session lost");
            self.state = SessionState::Lost;
            self.stats.lost_count += 1;
            self.last_lost_probe = None;
            self.clear_heap_queues();
            return out;
        }

        // Handshake.
        if self.state == SessionState::Handshaking && !self.api_connected {
            if !self.begin_sent {
                out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::RequestTopology)));
                if !self.end_sent_this_run {
                    self.end_sent_this_run = true;
                    out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::EndApiMode)));
                }
            }
            if self
                .last_begin
                .is_none_or(|t| now.saturating_duration_since(t) >= BEGIN_RESEND)
            {
                self.begin_sent = true;
                self.last_begin = Some(now);
                out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::BeginApiMode)));
            }
            self.flush_settings(&mut out);
            return out;
        }

        // First ACK seen: let the ACK burst settle and the Version/Topology
        // replies arrive (firmware check) before uploading.
        if self.state == SessionState::Handshaking {
            let t0 = self.first_ack_at.unwrap_or(now);
            let waited = now.saturating_duration_since(t0);
            if waited >= UPLOAD_SETTLE && (self.info_seen || waited >= INFO_WAIT) {
                self.begin_upload(now);
            }
        }

        // After the first ACK: learn the factory ranges.
        if std::mem::take(&mut self.pending_factory_sync) {
            out.push(self.enc(&HostMessage::ConfigRequestFactorySync));
        }

        // Upload: send within the in-flight window, retransmit the oldest.
        if self.state == SessionState::Uploading || !self.in_flight.is_empty() {
            self.pump_packets(now, &mut out);
        }
        if self.state == SessionState::Uploading
            && self.unsent.is_empty()
            && self.in_flight.is_empty()
        {
            self.state = SessionState::Challenging;
            if self.nonce == 0 {
                self.bump_nonce();
            }
        }

        if self.state == SessionState::Challenging
            && self
                .last_challenge
                .is_none_or(|t| now.saturating_duration_since(t) >= CHALLENGE_RESEND)
        {
            self.last_challenge = Some(now);
            out.push(self.enc(&HostMessage::ProgramEvent([CHALLENGE_MAGIC, 2, self.nonce])));
        }

        if self.state == SessionState::Ready {
            self.write_pixels(now, &mut out);
        }

        self.flush_settings(&mut out);

        if self.api_connected
            && self
                .last_ping
                .is_none_or(|t| now.saturating_duration_since(t) >= PING_INTERVAL)
        {
            self.last_ping = Some(now);
            out.push(self.enc(&HostMessage::DeviceCommand(DeviceCommand::Ping)));
        }
        out
    }

    fn flush_settings(&mut self, out: &mut Vec<Vec<u8>>) {
        if self.state == SessionState::Uploading {
            return;
        }
        if let Some(o) = self.pending_octave.take() {
            out.push(factory_octave(o));
        }
        if std::mem::take(&mut self.pending_octave_request) {
            out.push(self.enc(&HostMessage::ConfigRequest {
                item: CONFIG_OCTAVE,
            }));
        }
    }

    fn pump_packets(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        while self.in_flight_bytes() < MAX_IN_FLIGHT_BYTES {
            let Some(mut p) = self.unsent.pop_front() else {
                break;
            };
            p.sent_at = now;
            out.push(p.bytes.clone());
            self.stats.packets_sent += 1;
            self.in_flight.push_back(p);
        }
        if let Some(oldest) = self.in_flight.front_mut()
            && now.saturating_duration_since(oldest.sent_at) >= RETRANSMIT_AFTER
        {
            oldest.sent_at = now;
            out.push(oldest.bytes.clone());
            self.stats.packets_sent += 1;
            self.stats.retransmits += 1;
        }
    }

    fn write_pixels(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        if self.in_flight_bytes() >= MAX_IN_FLIGHT_BYTES
            || self
                .last_pixel_write
                .is_some_and(|t| now.saturating_duration_since(t) < PIXEL_INTERVAL)
        {
            return;
        }
        let expected = match self.in_flight.back() {
            Some(p) => p.completes.clone(),
            None => self.confirmed.clone(),
        };
        let Some(expected) = expected else { return };
        let target = self.frame_heap();
        if expected == target {
            return;
        }
        let pk = heap_diff_packets(Some(&expected), &target, self.next_index());
        let n = pk.len();
        for (i, m) in pk.iter().enumerate() {
            let HostMessage::SharedDataChange { packet_index, .. } = m else {
                continue;
            };
            let bytes = self.enc(m);
            out.push(bytes.clone());
            self.stats.packets_sent += 1;
            self.in_flight.push_back(Packet {
                index: *packet_index,
                bytes,
                sent_at: now,
                completes: (i + 1 == n).then(|| target.clone()),
            });
        }
        self.last_pixel_write = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Rx, SimDevice};

    const STEP: Duration = Duration::from_millis(5);

    struct Rig {
        s: LumiSession,
        d: SimDevice,
        now: Instant,
    }

    impl Rig {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                s: LumiSession::new(0),
                d: SimDevice::new(now),
                now,
            }
        }

        fn started() -> Self {
            let mut r = Self::new();
            r.s.start(r.now);
            r
        }

        fn ready() -> Self {
            let mut r = Self::started();
            assert!(r.run_until(
                |r| *r.s.state() == SessionState::Ready,
                Duration::from_secs(2)
            ));
            r
        }

        fn step(&mut self) -> Vec<Vec<u8>> {
            self.now += STEP;
            let inc = self.d.drain(self.now);
            let out = self.s.poll(self.now, &inc);
            self.d.receive(self.now, &out);
            out
        }

        fn run(&mut self, dur: Duration) {
            let end = self.now + dur;
            while self.now < end {
                self.step();
            }
        }

        fn run_until(&mut self, pred: impl Fn(&Rig) -> bool, max: Duration) -> bool {
            let end = self.now + max;
            while self.now < end {
                if pred(self) {
                    return true;
                }
                self.step();
            }
            pred(self)
        }

        fn data_count(&self) -> usize {
            self.d.count(|r| matches!(r, Rx::Data { .. }))
        }
    }

    fn base_heap() -> Vec<u8> {
        LumiSession::base_heap()
    }

    #[test]
    fn happy_path_reaches_ready() {
        let mut r = Rig::ready();
        assert_eq!(r.d.heap, base_heap());
        assert_eq!(r.d.count(|x| *x == Rx::End), 1);
        assert_eq!(r.s.stats().firmware.as_deref(), Some("1.3.9"));
        let before = r.data_count();
        assert_eq!(before, 2);
        r.run(Duration::from_millis(300));
        assert_eq!(
            r.data_count(),
            before,
            "all keys off: first frame writes nothing"
        );
        assert_eq!(r.s.octave(), Some((0, -4, 4)));
    }

    #[test]
    fn pings_every_400ms() {
        let mut r = Rig::ready();
        let before = r.d.count(|x| *x == Rx::Ping);
        r.run(Duration::from_secs(2));
        let n = r.d.count(|x| *x == Rx::Ping) - before;
        assert!((4..=6).contains(&n), "pings: {n}");
    }

    #[test]
    fn lost_ack_retransmits() {
        let mut r = Rig::started();
        r.d.drop_data_acks = 2;
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Ready,
            Duration::from_secs(3)
        ));
        assert!(r.s.stats().retransmits >= 1);
        assert_eq!(r.d.heap, base_heap());
    }

    #[test]
    fn unexpected_ack_forces_reupload() {
        let mut r = Rig::ready();
        let before = r.data_count();
        let challenges = |r: &Rig| -> Vec<i32> {
            r.d.log
                .iter()
                .filter_map(|(_, x)| {
                    if let Rx::Challenge(e) = x {
                        Some(e[2])
                    } else {
                        None
                    }
                })
                .collect()
        };
        let old_nonce = *challenges(&r).last().unwrap();
        r.d.heap = vec![0; 7200]; // the device really did reset under us
        let far = (r.d.ctr + 500) & 0x3FF; // not a ping advance, not stale
        r.d.inject_ack(r.now, far);
        let mut seen_uploading = false;
        let end = r.now + Duration::from_secs(2);
        while r.now < end {
            r.step();
            seen_uploading |= *r.s.state() == SessionState::Uploading;
            if seen_uploading && *r.s.state() == SessionState::Ready {
                break;
            }
        }
        assert!(seen_uploading);
        assert_eq!(r.s.stats().reuploads, 1);
        assert_eq!(*r.s.state(), SessionState::Ready);
        assert!(r.data_count() >= before + 2);
        assert_eq!(r.d.heap, base_heap());
        assert_ne!(*challenges(&r).last().unwrap(), old_nonce);
    }

    #[test]
    fn unplug_goes_lost_then_recovers() {
        let mut r = Rig::ready();
        r.d.unplug();
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Lost,
            Duration::from_secs(7)
        ));
        assert_eq!(r.s.stats().lost_count, 1);
        // While lost: only a read-only topology request about once a second.
        let topo = r.d.count(|x| *x == Rx::Topology);
        let mut sent = 0;
        for _ in 0..800 {
            sent += r.step().len();
        }
        let probes = r.d.count(|x| *x == Rx::Topology) - topo;
        assert_eq!(sent, probes, "only topology requests while lost");
        assert!((3..=5).contains(&probes), "probes in 4 s: {probes}");
        // Device returns (it dropped API mode and the program meanwhile):
        // recovery needs no manual start().
        r.d.silent = false;
        let before = r.data_count();
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Ready,
            Duration::from_secs(4)
        ));
        assert!(r.data_count() >= before + 2);
        assert_eq!(r.d.heap, base_heap());
    }

    #[test]
    fn end_in_lost_sends_end_once() {
        let mut r = Rig::ready();
        r.d.unplug();
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Lost,
            Duration::from_secs(7)
        ));
        r.d.silent = false;
        let ends = r.d.count(|x| *x == Rx::End);
        r.s.end(r.now);
        r.run(Duration::from_secs(1));
        assert_eq!(*r.s.state(), SessionState::Ended);
        assert_eq!(r.d.count(|x| *x == Rx::End), ends + 1);
    }

    #[test]
    fn stays_ready_with_ping_acks() {
        let mut r = Rig::ready();
        let data = r.data_count();
        let ctr = r.d.ctr;
        r.run(Duration::from_secs(10));
        assert_ne!(r.d.ctr, ctr, "pings advanced the device counter");
        assert_eq!(*r.s.state(), SessionState::Ready);
        assert_eq!(r.s.stats().reuploads, 0);
        assert_eq!(r.data_count(), data, "zero re-uploads");
        assert!(r.s.stats().ack_reseeds > 0, "ping ACKs reseed the index");
        // A frame written afterwards still lands (index seeded from ping ACKs).
        let mut keys = [[0u8; 3]; 24];
        keys[3] = [0, 255, 0];
        r.s.set_keys(keys);
        r.run(Duration::from_millis(200));
        assert_eq!(r.s.stats().reuploads, 0);
        let at = PIXEL_HEAP_OFFSET + 6;
        assert_eq!(r.d.heap[at..at + 2], rgb565(0, 255, 0));
    }

    #[test]
    fn duplicate_ack_ignored() {
        let mut r = Rig::ready();
        let data = r.data_count();
        // Duplicate of the last ACK and stale older ones (late Bluetooth ACKs).
        let c = r.d.ctr;
        r.d.inject_ack(r.now, c);
        r.d.inject_ack(r.now, c.wrapping_sub(1) & 0x3FF);
        r.d.inject_ack(r.now, c.wrapping_sub(3) & 0x3FF);
        r.run(Duration::from_secs(1));
        assert_eq!(*r.s.state(), SessionState::Ready);
        assert_eq!(r.s.stats().reuploads, 0);
        assert_eq!(r.data_count(), data);
    }

    #[test]
    fn begin_end_ack_burst_before_upload() {
        let mut r = Rig::started();
        r.d.ack_delay = Duration::from_millis(120);
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Ready,
            Duration::from_secs(4)
        ));
        assert_eq!(r.s.stats().reuploads, 0);
        assert_eq!(r.data_count(), 2, "exactly one upload");
        assert_eq!(r.d.heap, base_heap());
    }

    #[test]
    fn waits_for_firmware_info_before_upload() {
        let mut r = Rig::started();
        r.d.topology_delay = Duration::from_millis(400);
        r.d.version = Some("1.2.0".into());
        r.run(Duration::from_secs(2));
        assert_eq!(*r.s.state(), SessionState::Failed("firmware".into()));
        assert_eq!(r.data_count(), 0, "nothing written to old firmware");
        // Silent device: proceeds after the wait.
        let mut r = Rig::started();
        r.d.topology_delay = Duration::from_secs(60);
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Ready,
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn factory_addressed_replies_count() {
        let mut r = Rig::ready();
        r.d.octave = 3;
        let mut fr = r.d.config_update();
        fr[5] = 0x40 | 0x37; // reply to a factory-addressed (0x37) command
        r.now += STEP;
        r.s.poll(r.now, &[fr]);
        assert_eq!(r.s.octave().map(|o| o.0), Some(3));
    }

    #[test]
    fn restart_bumps_nonce() {
        let mut r = Rig::ready();
        let n = r.s.nonce;
        r.s.end(r.now);
        r.run(Duration::from_millis(50));
        r.s.start(r.now);
        assert_ne!(r.s.nonce, n);
    }

    #[test]
    fn end_during_upload() {
        let mut r = Rig::started();
        r.d.ack_delay = Duration::from_millis(150);
        assert!(r.run_until(|r| r.s.stats().packets_sent >= 1, Duration::from_secs(1)));
        assert_eq!(*r.s.state(), SessionState::Uploading);
        let ends = r.d.count(|x| *x == Rx::End);
        let data = r.data_count();
        let pings = r.d.count(|x| *x == Rx::Ping);
        r.s.end(r.now);
        r.run(Duration::from_secs(2));
        assert_eq!(*r.s.state(), SessionState::Ended);
        assert_eq!(
            r.d.count(|x| *x == Rx::End),
            ends + 1,
            "exactly one endAPIMode"
        );
        assert_eq!(r.data_count(), data, "no pixel/heap writes after end");
        assert_eq!(r.d.count(|x| *x == Rx::Ping), pings, "no pings after end");
    }

    #[test]
    fn old_firmware_fails() {
        let mut r = Rig::started();
        r.d.version = Some("1.2.0".into());
        r.run(Duration::from_secs(1));
        assert_eq!(*r.s.state(), SessionState::Failed("firmware".into()));
        assert_eq!(r.data_count(), 0);
        assert_eq!(r.s.stats().firmware.as_deref(), Some("1.2.0"));
    }

    #[test]
    fn unknown_firmware_proceeds() {
        let mut r = Rig::started();
        r.d.version = None;
        assert!(r.run_until(
            |r| *r.s.state() == SessionState::Ready,
            Duration::from_secs(2)
        ));
    }

    #[test]
    fn slow_acks_bluetooth_like() {
        let mut r = Rig::started();
        r.d.ack_delay = Duration::from_millis(150);
        let end = r.now + Duration::from_secs(5);
        while r.now < end {
            r.step();
            assert_ne!(*r.s.state(), SessionState::Lost);
        }
        assert_eq!(*r.s.state(), SessionState::Ready);
        assert_eq!(r.d.heap, base_heap());
    }

    #[test]
    fn pixel_diff_and_rate_limit() {
        let mut r = Rig::ready();
        let before = r.data_count();
        let mut keys = [[0u8; 3]; 24];
        keys[0] = [255, 0, 0];
        r.s.set_keys(keys);
        r.run(Duration::from_millis(5));
        r.s.set_keys(keys);
        r.run(Duration::from_millis(100));
        assert_eq!(
            r.data_count(),
            before + 1,
            "one write for the same frame set twice"
        );
        let mut want = base_heap();
        want[PIXEL_HEAP_OFFSET..PIXEL_HEAP_OFFSET + 2].copy_from_slice(&rgb565(255, 0, 0));
        assert_eq!(r.d.heap, want, "key 0 only");

        let before = r.data_count();
        for i in 0..100u32 {
            keys[0] = [(i * 2 + 1) as u8, 0, 0];
            keys[1] = [0, (i * 2) as u8, 0];
            r.s.set_keys(keys);
            r.run(Duration::from_millis(10));
        }
        let writes = r.data_count() - before;
        assert!((20..=30).contains(&writes), "writes in 1 s: {writes}");
        r.run(Duration::from_millis(200));
        let mut want = base_heap();
        for (k, c) in keys.iter().enumerate() {
            want[PIXEL_HEAP_OFFSET + 2 * k..PIXEL_HEAP_OFFSET + 2 * k + 2]
                .copy_from_slice(&rgb565(c[0], c[1], c[2]));
        }
        assert_eq!(r.d.heap, want);
    }

    #[test]
    fn octave_commands() {
        let mut r = Rig::ready();
        r.s.set_octave(-2);
        r.run(Duration::from_millis(50));
        assert!(r.d.log.iter().any(|(_, x)| *x == Rx::ConfigSet(4, -2)));
        r.s.request_octave();
        r.run(Duration::from_millis(50));
        assert_eq!(r.s.octave(), Some((-2, -4, 4)));
    }
}
