//! Simulated LUMI for session tests: decodes host SysEx, keeps a heap, ACKs
//! with the device-wide packet counter (which ping/begin/end packets advance too), echoes the readiness challenge and can
//! drop/delay replies or be "unplugged".

use std::time::{Duration, Instant};

use crate::codec::{BitReader, BitWriter, PROGRAM, checksum};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rx {
    Topology,
    Begin,
    End,
    Ping,
    Data { index: u16, last: bool },
    Challenge([i32; 3]),
    FactorySync,
    ConfigRequest(u8),
    ConfigSet(u8, i32),
    Other,
}

pub struct SimDevice {
    pub heap: Vec<u8>,
    pub api: bool,
    /// Device-wide packet counter reported in ACKs.
    pub ctr: u16,
    pub version: Option<String>,
    /// Unplugged: ignores everything and says nothing.
    pub silent: bool,
    pub ack_delay: Duration,
    /// Number of upcoming heap-packet ACKs to swallow.
    pub drop_data_acks: u32,
    pub octave: i32,
    /// When false the device never sends config updates (octave unreported).
    pub report_octave: bool,
    /// When false a factory octave *command* is applied silently (no config
    /// update), but a config request / factory sync still reports the real value.
    pub echo_octave_set: bool,
    /// Delay of the topology/version reply.
    pub topology_delay: Duration,
    /// Everything the host sent (even while silent), with arrival time.
    pub log: Vec<(Instant, Rx)>,
    outbox: Vec<(Instant, Vec<u8>)>,
    last_host: Instant,
}

impl SimDevice {
    pub fn new(now: Instant) -> Self {
        Self {
            heap: vec![0; 7200],
            api: false,
            ctr: 0,
            version: Some("1.3.9".into()),
            silent: false,
            ack_delay: Duration::ZERO,
            drop_data_acks: 0,
            octave: 0,
            report_octave: true,
            echo_octave_set: true,
            topology_delay: Duration::ZERO,
            log: Vec::new(),
            outbox: Vec::new(),
            last_host: now,
        }
    }

    pub fn count(&self, f: impl Fn(&Rx) -> bool) -> usize {
        self.log.iter().filter(|(_, r)| f(r)).count()
    }

    pub fn unplug(&mut self) {
        self.silent = true;
        self.outbox.clear();
    }

    pub(crate) fn dev_frame(body: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.write_bits(0x1234, 32);
        body(&mut w);
        let pl = w.into_bytes();
        let mut v = vec![0xF0, 0, 0x21, 0x10, 0x77, 0x40];
        v.extend(&pl);
        v.push(checksum(&pl));
        v.push(0xF7);
        v
    }

    fn ack_frame(counter: u16) -> Vec<u8> {
        Self::dev_frame(|w| {
            w.write_bits(2, 7);
            w.write_bits(counter as u32, 10);
        })
    }

    /// Queue a bogus/extra ACK as if the device had sent it.
    pub fn inject_ack(&mut self, now: Instant, counter: u16) {
        self.outbox.push((now, Self::ack_frame(counter)));
    }

    /// Ping/begin/end: they consume a packet counter value like heap packets.
    fn advance_ack(&mut self, now: Instant) {
        self.ctr = (self.ctr + 1) & 0x3FF;
        let c = self.ctr;
        self.queue_ack(now, c);
    }

    fn queue_ack(&mut self, now: Instant, counter: u16) {
        self.outbox
            .push((now + self.ack_delay, Self::ack_frame(counter)));
    }

    pub(crate) fn config_update(&self) -> Vec<u8> {
        Self::dev_frame(|w| {
            w.write_bits(0x18, 7);
            w.write_bits(4, 4);
            w.write_bits(4, 8);
            w.write_bits(self.octave as u32, 32);
            w.write_bits((-4i32) as u32, 32);
            w.write_bits(4, 32);
        })
    }

    fn tick(&mut self, now: Instant) {
        if self.api && now.saturating_duration_since(self.last_host) > Duration::from_secs(5) {
            // Firmware leaves API mode after 5 s without a ping and drops the program.
            self.api = false;
            self.heap = vec![0; 7200];
            self.ctr = 0;
        }
    }

    /// Replies that are due.
    pub fn drain(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.tick(now);
        if self.silent {
            return Vec::new();
        }
        let (due, later): (Vec<_>, Vec<_>) = self.outbox.drain(..).partition(|(t, _)| *t <= now);
        self.outbox = later;
        due.into_iter().map(|(_, f)| f).collect()
    }

    pub fn receive(&mut self, now: Instant, frames: &[Vec<u8>]) {
        for f in frames {
            let Some(msg) = parse_host(f) else { continue };
            self.log.push((now, msg.clone()));
            if self.silent {
                continue;
            }
            self.tick(now);
            self.last_host = now;
            self.react(now, msg, f);
        }
    }

    fn react(&mut self, now: Instant, msg: Rx, raw: &[u8]) {
        match msg {
            Rx::Topology => {
                let version = self.version.clone();
                let fr = Self::dev_frame(|w| {
                    w.write_bits(1, 7);
                    w.write_bits(1, 8);
                    w.write_bits(1, 7);
                    w.write_bits(0, 8);
                    for c in b"LKB0123456789ABC" {
                        w.write_bits(*c as u32, 7);
                    }
                    w.write_bits(0, 7);
                    w.write_bits(31, 5);
                    w.write_bits(0, 1);
                    if let Some(v) = version {
                        w.write_bits(6, 7);
                        w.write_bits(0, 7);
                        w.write_bits(v.len() as u32, 7);
                        for c in v.bytes() {
                            w.write_bits(c as u32, 7);
                        }
                    }
                });
                self.outbox.push((now + self.topology_delay, fr));
            }
            Rx::Begin => {
                self.api = true;
                self.advance_ack(now);
            }
            Rx::End => {
                self.api = false;
                self.advance_ack(now);
            }
            Rx::Ping => {
                if self.api {
                    self.advance_ack(now);
                }
            }
            Rx::Data { index, .. } => {
                if self.api {
                    apply_data_change(raw, &mut self.heap);
                    self.ctr = index;
                    if self.drop_data_acks > 0 {
                        self.drop_data_acks -= 1;
                    } else {
                        self.queue_ack(now, index);
                    }
                }
            }
            Rx::Challenge(ev) => {
                // The program only answers once it is actually in the heap.
                if self.api
                    && ev[0] == 0x424C4544
                    && ev[1] == 2
                    && self.heap[..PROGRAM.len()] == *PROGRAM
                {
                    let fr = Self::dev_frame(|w| {
                        w.write_bits(0x28, 7);
                        for v in ev {
                            w.write_bits(v as u32, 32);
                        }
                    });
                    self.outbox.push((now, fr));
                }
            }
            Rx::FactorySync | Rx::ConfigRequest(4) if self.report_octave => {
                let fr = self.config_update();
                self.outbox.push((now, fr));
            }
            Rx::ConfigSet(4, v) => {
                self.octave = v;
                if self.report_octave && self.echo_octave_set {
                    let fr = self.config_update();
                    self.outbox.push((now, fr));
                }
            }
            _ => {}
        }
    }
}

fn payload_of(f: &[u8]) -> Option<&[u8]> {
    if f.len() < 9 || f[..5] != [0xF0, 0, 0x21, 0x10, 0x77] || *f.last()? != 0xF7 {
        return None;
    }
    let pl = &f[6..f.len() - 2];
    (checksum(pl) == f[f.len() - 2]).then_some(pl)
}

fn parse_host(f: &[u8]) -> Option<Rx> {
    let pl = payload_of(f)?;
    let mut r = BitReader::new(pl);
    Some(match r.read_bits(7) {
        1 => match r.read_bits(9) {
            0 => Rx::Begin,
            1 => Rx::Topology,
            2 => Rx::End,
            3 => Rx::Ping,
            _ => Rx::Other,
        },
        2 => {
            let index = r.read_bits(16) as u16;
            Rx::Data { index, last: false }
        }
        3 => Rx::Challenge([
            r.read_bits(32) as i32,
            r.read_bits(32) as i32,
            r.read_bits(32) as i32,
        ]),
        0x10 => match r.read_bits(4) {
            0 => {
                let item = r.read_bits(8) as u8;
                Rx::ConfigSet(item, r.read_bits(32) as i32)
            }
            1 => {
                r.read_bits(32);
                Rx::ConfigRequest(r.read_bits(8) as u8)
            }
            2 => Rx::FactorySync,
            _ => Rx::Other,
        },
        _ => Rx::Other,
    })
}

/// Apply a shared-data-change packet; the offset cursor restarts at 0 for every packet.
fn apply_data_change(f: &[u8], heap: &mut [u8]) {
    let Some(pl) = payload_of(f) else { return };
    let mut r = BitReader::new(pl);
    r.read_bits(7);
    r.read_bits(16);
    let mut at = 0usize;
    let mut last = 0u8;
    let put = |heap: &mut [u8], at: &mut usize, n: usize, v: u8| {
        for _ in 0..n {
            heap[*at] = v;
            *at += 1;
        }
    };
    while r.remaining_bits() >= 3 {
        match r.read_bits(3) {
            0 | 1 => break,
            2 => at += r.read_bits(4) as usize,
            3 => at += r.read_bits(8) as usize,
            4 => loop {
                last = r.read_bits(8) as u8;
                put(heap, &mut at, 1, last);
                if r.read_bits(1) == 0 {
                    break;
                }
            },
            5 => {
                let n = r.read_bits(4) as usize;
                last = r.read_bits(8) as u8;
                put(heap, &mut at, n, last);
            }
            6 => {
                let n = r.read_bits(4) as usize;
                put(heap, &mut at, n, last);
            }
            _ => {
                let n = r.read_bits(8) as usize;
                last = r.read_bits(8) as u8;
                put(heap, &mut at, n, last);
            }
        }
    }
}
