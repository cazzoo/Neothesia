//! BLOCKS SysEx codec: 7-bit bit-packing, framing, host/device messages and
//! the shared-heap diff encoder. Bytes are verified against `golden.txt`.

/// LED program uploaded to the device (144 bytes, see `assets/BLOCKSD-LICENSE`).
pub const PROGRAM: &[u8] = include_bytes!("../assets/lumi_led_program.bin");
/// Heap offset of the pixel area (= program length).
pub const PIXEL_HEAP_OFFSET: usize = 144;
/// Total heap size of a LUMI (7200 bytes).
pub const HEAP_SIZE: usize = 7200;

const HEADER: [u8; 5] = [0xF0, 0x00, 0x21, 0x10, 0x77];
const COUNTER_MASK: u16 = 0x3FF;

/// Packet checksum over payload bytes: `c = len; c = 3c + b`, masked to 7 bits.
pub fn checksum(bytes: &[u8]) -> u8 {
    let mut c = (bytes.len() & 0xFF) as u8;
    for &b in bytes {
        c = c.wrapping_mul(3).wrapping_add(b);
    }
    c & 0x7F
}

/// 5-6-5 little-endian pixel: `r>>3 | (g>>2)<<5 | (b>>3)<<11`.
pub fn rgb565(r: u8, g: u8, b: u8) -> [u8; 2] {
    let v = (r as u16 >> 3) | ((g as u16 >> 2) << 5) | ((b as u16 >> 3) << 11);
    v.to_le_bytes()
}

/// 7-bit-per-byte, LSB-first bit stream writer.
#[derive(Default, Debug, Clone)]
pub struct BitWriter {
    data: Vec<u8>,
    bits_in_cur: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Write the low `num_bits` (<= 32) bits of `value`.
    pub fn write_bits(&mut self, value: u32, num_bits: u32) {
        let mut value = value as u64;
        let mut left = num_bits;
        while left > 0 {
            if self.bits_in_cur == 0 {
                self.data.push(0);
            }
            let avail = 7 - self.bits_in_cur;
            let n = avail.min(left);
            let mask = (1u64 << n) - 1;
            let last = self.data.len() - 1;
            self.data[last] |= ((value & mask) as u8) << self.bits_in_cur;
            value >>= n;
            left -= n;
            self.bits_in_cur = (self.bits_in_cur + n) % 7;
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }
}

/// Reader counterpart of [`BitWriter`].
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit: 0,
        }
    }

    pub fn remaining_bits(&self) -> usize {
        (self.data.len() - self.pos) * 7 - self.bit as usize
    }

    /// Read `num_bits`; the low 32 bits are returned (wider reads, used to skip
    /// touch fields, consume the bits but drop the excess). Bits past the end
    /// read as zero.
    pub fn read_bits(&mut self, num_bits: u32) -> u32 {
        let mut value = 0u64;
        let mut got = 0;
        let mut left = num_bits;
        while left > 0 && self.pos < self.data.len() {
            let n = (7 - self.bit).min(left);
            let mask = (1u64 << n) - 1;
            if got < 32 {
                value |= (((self.data[self.pos] >> self.bit) as u64) & mask) << got;
            }
            got += n;
            left -= n;
            self.bit += n;
            if self.bit >= 7 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        value as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceCommand {
    BeginApiMode,
    RequestTopology,
    EndApiMode,
    Ping,
}

impl DeviceCommand {
    fn code(self) -> u32 {
        match self {
            Self::BeginApiMode => 0,
            Self::RequestTopology => 1,
            Self::EndApiMode => 2,
            Self::Ping => 3,
        }
    }
}

/// One shared-heap change command (3-bit id plus operands).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataChange {
    SkipFew(u8),
    SkipMany(u8),
    Sequence(Vec<u8>),
    FewWithValue { count: u8, value: u8 },
    FewWithLast(u8),
    ManyWithValue { count: u8, value: u8 },
}

impl DataChange {
    fn write(&self, w: &mut BitWriter) {
        match self {
            Self::SkipFew(n) => {
                w.write_bits(2, 3);
                w.write_bits(*n as u32, 4);
            }
            Self::SkipMany(n) => {
                w.write_bits(3, 3);
                w.write_bits(*n as u32, 8);
            }
            Self::Sequence(v) => {
                w.write_bits(4, 3);
                for (i, b) in v.iter().enumerate() {
                    w.write_bits(*b as u32, 8);
                    w.write_bits((i + 1 < v.len()) as u32, 1);
                }
            }
            Self::FewWithValue { count, value } => {
                w.write_bits(5, 3);
                w.write_bits(*count as u32, 4);
                w.write_bits(*value as u32, 8);
            }
            Self::FewWithLast(n) => {
                w.write_bits(6, 3);
                w.write_bits(*n as u32, 4);
            }
            Self::ManyWithValue { count, value } => {
                w.write_bits(7, 3);
                w.write_bits(*count as u32, 8);
                w.write_bits(*value as u32, 8);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostMessage {
    DeviceCommand(DeviceCommand),
    SharedDataChange {
        packet_index: u16,
        data: Vec<DataChange>,
        last: bool,
    },
    ProgramEvent([i32; 3]),
    ConfigSet {
        item: u8,
        value: i32,
    },
    ConfigRequest {
        item: u8,
    },
    ConfigRequestFactorySync,
}

/// Serial-number dump request (product byte 0x78).
pub fn serial_request() -> Vec<u8> {
    vec![0xF0, 0x00, 0x21, 0x10, 0x78, 0x3F, 0xF7]
}

/// Payload bits of a config-set message (type, cmd 0, item, value); also the
/// body of factory commands (see `factory.rs`).
pub(crate) fn config_set_payload(item: u8, value: i32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(0x10, 7);
    w.write_bits(0, 4);
    w.write_bits(item as u32, 8);
    w.write_bits(value as u32, 32);
    w.into_bytes()
}

pub(crate) fn frame(dev_byte: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&HEADER);
    out.push(dev_byte);
    out.extend_from_slice(payload);
    out.push(checksum(payload));
    out.push(0xF7);
    out
}

/// Frame a host message for the device with the given topology index.
pub fn encode(topology_index: u8, msg: &HostMessage) -> Vec<u8> {
    let mut w = BitWriter::new();
    match msg {
        HostMessage::DeviceCommand(c) => {
            w.write_bits(0x01, 7);
            w.write_bits(c.code(), 9);
        }
        HostMessage::SharedDataChange {
            packet_index,
            data,
            last,
        } => {
            w.write_bits(0x02, 7);
            w.write_bits(*packet_index as u32, 16);
            for d in data {
                d.write(&mut w);
            }
            w.write_bits(if *last { 1 } else { 0 }, 3);
        }
        HostMessage::ProgramEvent(v) => {
            w.write_bits(0x03, 7);
            for x in v {
                w.write_bits(*x as u32, 32);
            }
        }
        HostMessage::ConfigSet { item, value } => {
            return frame(topology_index & 0x3F, &config_set_payload(*item, *value));
        }
        HostMessage::ConfigRequest { item } => {
            w.write_bits(0x10, 7);
            w.write_bits(1, 4);
            w.write_bits(0, 32);
            w.write_bits(*item as u32, 8);
        }
        HostMessage::ConfigRequestFactorySync => {
            w.write_bits(0x10, 7);
            w.write_bits(2, 4);
        }
    }
    frame(topology_index & 0x3F, &w.into_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyDevice {
    pub serial: String,
    pub index: u8,
    pub battery: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMessage {
    Topology {
        devices: Vec<TopologyDevice>,
    },
    PacketAck {
        counter: u16,
    },
    Version {
        index: u8,
        version: String,
    },
    ProgramEvent([i32; 3]),
    ConfigUpdate {
        item: u8,
        value: i32,
        min: i32,
        max: i32,
    },
    Other,
}

/// Decode a device->host packet: `(topology index, timestamp, messages)`.
/// Returns `None` if the framing, checksum or timestamp is invalid.
pub fn decode(bytes: &[u8]) -> Option<(u8, u32, Vec<DeviceMessage>)> {
    if bytes.len() < HEADER.len() + 3 || bytes[..5] != HEADER || *bytes.last()? != 0xF7 {
        return None;
    }
    let idx = bytes[5] & 0x3F;
    let payload = &bytes[6..bytes.len() - 2];
    if checksum(payload) != bytes[bytes.len() - 2] {
        return None;
    }
    let mut r = BitReader::new(payload);
    if r.remaining_bits() < 32 {
        return None;
    }
    let ts = r.read_bits(32);
    let mut msgs = Vec::new();
    while r.remaining_bits() >= 7 {
        let t = r.read_bits(7);
        if t == 0 {
            break;
        }
        match decode_message(&mut r, t) {
            Some(m) => msgs.push(m),
            None => break,
        }
    }
    Some((idx, ts, msgs))
}

fn signed(v: u32) -> i32 {
    v as i32
}

fn decode_message(r: &mut BitReader, t: u32) -> Option<DeviceMessage> {
    match t {
        0x01 | 0x04 => {
            if r.remaining_bits() < 8 + 7 + 8 {
                return None;
            }
            let ver = r.read_bits(8);
            if ver > 1 {
                return None;
            }
            let nd = r.read_bits(7) as usize;
            let nc = r.read_bits(8) as usize;
            if r.remaining_bits() < nd * (16 * 7 + 13) + nc * 24 {
                return None;
            }
            let mut devices = Vec::new();
            for _ in 0..nd {
                let serial: String = (0..16)
                    .map(|_| r.read_bits(7) as u8)
                    .filter(|c| *c != 0)
                    .map(|c| c as char)
                    .collect();
                let index = r.read_bits(7) as u8;
                let battery = r.read_bits(5) as u8;
                r.read_bits(1);
                devices.push(TopologyDevice {
                    serial,
                    index,
                    battery,
                });
            }
            for _ in 0..nc {
                r.read_bits(7);
                r.read_bits(5);
                r.read_bits(7);
                r.read_bits(5);
            }
            Some(DeviceMessage::Topology { devices })
        }
        0x05 => {
            r.read_bits(8);
            Some(DeviceMessage::Other)
        }
        0x02 => {
            if r.remaining_bits() < 10 {
                return None;
            }
            Some(DeviceMessage::PacketAck {
                counter: r.read_bits(10) as u16,
            })
        }
        0x03 => {
            r.read_bits(7);
            r.read_bits(32);
            Some(DeviceMessage::Other)
        }
        0x06 | 0x07 => {
            if r.remaining_bits() < 14 {
                return None;
            }
            let index = r.read_bits(7) as u8;
            let len = r.read_bits(7) as usize;
            if r.remaining_bits() < len * 7 {
                return None;
            }
            let s: String = (0..len).map(|_| r.read_bits(7) as u8 as char).collect();
            Some(if t == 0x06 {
                DeviceMessage::Version { index, version: s }
            } else {
                DeviceMessage::Other
            })
        }
        0x10..=0x12 => {
            r.read_bits(5 + 5 + 12 + 12 + 8);
            Some(DeviceMessage::Other)
        }
        0x13..=0x15 => {
            r.read_bits(5 + 5 + 12 + 12 + 8 + 24);
            Some(DeviceMessage::Other)
        }
        0x20 | 0x21 => {
            r.read_bits(5 + 12);
            Some(DeviceMessage::Other)
        }
        0x28 => {
            if r.remaining_bits() < 96 {
                return None;
            }
            Some(DeviceMessage::ProgramEvent([
                signed(r.read_bits(32)),
                signed(r.read_bits(32)),
                signed(r.read_bits(32)),
            ]))
        }
        0x18 => {
            if r.remaining_bits() < 4 {
                return None;
            }
            match r.read_bits(4) {
                4 => {
                    if r.remaining_bits() < 104 {
                        return None;
                    }
                    let item = r.read_bits(8) as u8;
                    let value = signed(r.read_bits(32));
                    let min = signed(r.read_bits(32));
                    let max = signed(r.read_bits(32));
                    Some(DeviceMessage::ConfigUpdate {
                        item,
                        value,
                        min,
                        max,
                    })
                }
                0 => {
                    r.read_bits(8);
                    r.read_bits(32);
                    Some(DeviceMessage::Other)
                }
                7 | 9 => Some(DeviceMessage::Other),
                _ => None,
            }
        }
        0x30 => {
            while r.remaining_bits() >= 7 {
                r.read_bits(7);
            }
            Some(DeviceMessage::Other)
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Heap diff
// ---------------------------------------------------------------------------

const FEW_MAX: usize = 15;
const MANY_MAX: usize = 255;
const COALESCE_BELOW: usize = 32;
const MIN_RUN: usize = 3;
/// Writer budget: 194 payload bytes, minus checksum + F7 reservation.
const CAPACITY_BITS: usize = 194 * 7;
const END_BITS: usize = 3;
/// type(7) + packet index(16).
const HEADER_BITS: usize = 23;

struct Region {
    skip: bool,
    offset: usize,
    count: usize,
}

fn compute_diff(current: &[u8], target: &[u8]) -> Vec<Region> {
    let size = target.len();
    let mut regions: Vec<Region> = Vec::new();
    let mut i = 0;
    while i < size {
        let start = i;
        if current[i] == target[i] {
            while i < size && current[i] == target[i] {
                i += 1;
            }
            regions.push(Region {
                skip: true,
                offset: start,
                count: i - start,
            });
        } else {
            while i < size && current[i] != target[i] {
                i += 1;
            }
            regions.push(Region {
                skip: false,
                offset: start,
                count: i - start,
            });
        }
    }
    // Merge [set, small skip, set] when the total is short, right to left.
    let mut i = regions.len();
    while i > 2 {
        i -= 1;
        let (r, s, l) = (&regions[i], &regions[i - 1], &regions[i - 2]);
        if !r.skip && s.skip && !l.skip {
            let total = l.count + s.count + r.count;
            if total < COALESCE_BELOW {
                regions[i - 2].count = total;
                regions.drain(i - 1..=i);
                i = i.saturating_sub(1);
            }
        }
    }
    if regions.last().is_some_and(|r| r.skip) {
        regions.pop();
    }
    regions
}

/// Packet under construction, tracking the bit budget and last written value.
struct PacketBuilder {
    cmds: Vec<DataChange>,
    bits: usize,
    last_value: Option<u8>,
}

impl PacketBuilder {
    fn new() -> Self {
        Self {
            cmds: Vec::new(),
            bits: HEADER_BITS,
            last_value: None,
        }
    }

    fn has_capacity(&self, need: usize) -> bool {
        self.bits + 14 + need <= CAPACITY_BITS
    }

    fn push(&mut self, cmd: DataChange, bits: usize) {
        self.cmds.push(cmd);
        self.bits += bits;
    }

    fn skip(&mut self, mut count: usize) {
        while count > 0 {
            if count > FEW_MAX {
                let chunk = count.min(MANY_MAX);
                self.push(DataChange::SkipMany(chunk as u8), 11);
                count -= chunk;
            } else {
                self.push(DataChange::SkipFew(count as u8), 7);
                count = 0;
            }
        }
    }

    fn sequence(&mut self, values: &[u8]) {
        self.push(DataChange::Sequence(values.to_vec()), 3 + 9 * values.len());
        self.last_value = values.last().copied();
    }

    fn repeated(&mut self, value: u8, mut count: usize) {
        while count > 0 {
            if count > FEW_MAX {
                let chunk = count.min(MANY_MAX);
                self.push(
                    DataChange::ManyWithValue {
                        count: chunk as u8,
                        value,
                    },
                    19,
                );
                count -= chunk;
            } else if self.last_value == Some(value) {
                self.push(DataChange::FewWithLast(count as u8), 7);
                count = 0;
            } else {
                self.push(
                    DataChange::FewWithValue {
                        count: count as u8,
                        value,
                    },
                    15,
                );
                count = 0;
            }
        }
        self.last_value = Some(value);
    }

    fn max_repeated_chunk(&self, value: u8, count: usize) -> usize {
        if count > FEW_MAX && self.has_capacity(19 + END_BITS) {
            return count.min(MANY_MAX);
        }
        if self.last_value == Some(value) && self.has_capacity(7 + END_BITS) {
            return count.min(FEW_MAX);
        }
        if self.has_capacity(15 + END_BITS) {
            return count.min(FEW_MAX);
        }
        0
    }

    fn max_sequence_chunk(&self, count: usize) -> usize {
        let (mut low, mut high) = (0usize, count);
        while low < high {
            let mid = (low + high).div_ceil(2);
            if self.has_capacity(3 + 9 * mid + END_BITS) {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        low
    }
}

/// Encode as many regions as fit; returns true if all fit. `result` receives
/// the bytes actually encoded.
fn encode_limited(
    pb: &mut PacketBuilder,
    regions: &[Region],
    target: &[u8],
    result: &mut [u8],
) -> bool {
    for region in regions {
        if region.skip {
            let (many, rem) = (region.count / MANY_MAX, region.count % MANY_MAX);
            let mut bits = many * 11;
            if rem > 0 {
                bits += if rem <= FEW_MAX { 7 } else { 11 };
            }
            if !pb.has_capacity(bits + END_BITS) {
                return false;
            }
            pb.skip(region.count);
            continue;
        }
        let data = &target[region.offset..region.offset + region.count];
        let mut i = 0;
        while i < data.len() {
            let mut run = 1;
            while i + run < data.len() && data[i + run] == data[i] {
                run += 1;
            }
            let remaining = data.len() - i;
            let chunk;
            if run >= MIN_RUN || remaining <= MIN_RUN {
                chunk = pb.max_repeated_chunk(data[i], run);
                if chunk == 0 {
                    break;
                }
                pb.repeated(data[i], chunk);
            } else {
                let mut j = i + 1;
                while j < data.len() {
                    if j + 2 < data.len() && data[j] == data[j + 1] && data[j] == data[j + 2] {
                        break;
                    }
                    j += 1;
                }
                chunk = pb.max_sequence_chunk(j - i);
                if chunk == 0 {
                    break;
                }
                pb.sequence(&data[i..i + chunk]);
            }
            let at = region.offset + i;
            result[at..at + chunk].copy_from_slice(&data[i..i + chunk]);
            i += chunk;
        }
        if i < data.len() {
            return false;
        }
    }
    true
}

/// Packets that bring a device whose heap is `known` (or entirely unknown, when
/// `None`) to `target`. Every packet is diffed against the optimistic result of
/// the previous one, as the SDK's remote-heap does. Packet indices count up
/// (mod 1024) from `first_packet_index`; the last packet carries `last`.
pub fn heap_diff_packets(
    known: Option<&[u8]>,
    target: &[u8],
    first_packet_index: u16,
) -> Vec<HostMessage> {
    let mut expected: Vec<u8> = match known {
        Some(k) => {
            assert_eq!(k.len(), target.len(), "heap sizes differ");
            k.to_vec()
        }
        // Unknown bytes always differ from the target.
        None => target.iter().map(|b| b ^ 0xFF).collect(),
    };
    let mut out = Vec::new();
    let mut index = first_packet_index;
    loop {
        let regions = compute_diff(&expected, target);
        if regions.is_empty() {
            break;
        }
        let mut result = expected.clone();
        let mut pb = PacketBuilder::new();
        let complete = encode_limited(&mut pb, &regions, target, &mut result);
        if result == expected {
            break;
        }
        out.push(HostMessage::SharedDataChange {
            packet_index: index,
            data: pb.cmds,
            last: complete,
        });
        expected = result;
        index = index.wrapping_add(1) & COUNTER_MASK;
        if complete {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = include_str!("../../docs/hardware/lumi/golden.txt");

    /// Bytes of the golden line whose label starts with `label`.
    fn golden(label: &str) -> Vec<u8> {
        let line = GOLDEN
            .lines()
            .map(str::trim_start)
            .find(|l| l.starts_with(label))
            .unwrap_or_else(|| panic!("no golden line {label}"));
        let (_, hex) = line.split_once("  ").unwrap();
        hex.split(' ')
            .map(|h| u8::from_str_radix(h, 16).unwrap())
            .collect()
    }

    fn dc(c: DeviceCommand, idx: u8) -> Vec<u8> {
        encode(idx, &HostMessage::DeviceCommand(c))
    }

    #[test]
    fn device_commands() {
        assert_eq!(serial_request(), golden("serial_request"));
        for (idx, s) in [(0u8, "idx=0"), (1, "idx=1")] {
            assert_eq!(
                dc(DeviceCommand::BeginApiMode, idx),
                golden(&format!("begin_api {s}"))
            );
            assert_eq!(
                dc(DeviceCommand::EndApiMode, idx),
                golden(&format!("end_api {s}"))
            );
            assert_eq!(dc(DeviceCommand::Ping, idx), golden(&format!("ping {s}")));
            assert_eq!(
                dc(DeviceCommand::RequestTopology, idx),
                golden(&format!("request_topology {s}"))
            );
        }
    }

    #[test]
    fn config_messages() {
        assert_eq!(
            encode(0, &HostMessage::ConfigSet { item: 4, value: -1 }),
            golden("config_set idx=0 item=4(octave)")
        );
        assert_eq!(
            encode(0, &HostMessage::ConfigSet { item: 4, value: 2 }),
            golden("config_set idx=0 item=4 value=2")
        );
        assert_eq!(
            encode(0, &HostMessage::ConfigRequestFactorySync),
            golden("config_request_factory_sync")
        );
        assert_eq!(
            encode(0, &HostMessage::ConfigRequest { item: 4 }),
            golden("config_request item=4")
        );
    }

    #[test]
    fn challenge() {
        assert_eq!(
            encode(0, &HostMessage::ProgramEvent([0x424C4544, 2, 12345])),
            golden("challenge program_event")
        );
    }

    fn full_heap() -> Vec<u8> {
        let mut h = PROGRAM.to_vec();
        h.resize(HEAP_SIZE, 0);
        h
    }

    #[test]
    fn upload_packets() {
        let pk = heap_diff_packets(None, &full_heap(), 0);
        assert_eq!(pk.len(), 2);
        assert_eq!(encode(0, &pk[0]), golden("upload_packet[0]"));
        assert_eq!(encode(0, &pk[1]), golden("upload_packet[1]"));
    }

    fn confirmed() -> Vec<u8> {
        full_heap()
    }

    fn with_keys(keys: &[usize]) -> Vec<u8> {
        let mut t = confirmed();
        for &k in keys {
            t[PIXEL_HEAP_OFFSET + 2 * k..PIXEL_HEAP_OFFSET + 2 * k + 2]
                .copy_from_slice(&rgb565(255, 0, 0));
        }
        t
    }

    #[test]
    fn heap_writes() {
        let c = confirmed();
        let one = heap_diff_packets(Some(&c), &with_keys(&[0]), 5);
        assert_eq!(one.len(), 1);
        assert_eq!(encode(0, &one[0]), golden("heap_write key0 red (diff"));
        let one0 = heap_diff_packets(Some(&c), &with_keys(&[0]), 0);
        assert_eq!(encode(0, &one0[0]), golden("heap_write key0 red pkt idx 0"));
        let all: Vec<usize> = (0..24).collect();
        let all_p = heap_diff_packets(Some(&c), &with_keys(&all), 6);
        assert_eq!(all_p.len(), 1);
        assert_eq!(encode(0, &all_p[0]), golden("heap_write all24 red"));
    }

    #[test]
    fn identical_heaps_need_no_packets() {
        let c = confirmed();
        assert!(heap_diff_packets(Some(&c), &c, 0).is_empty());
    }

    #[test]
    fn decode_ack() {
        let (idx, ts, msgs) = decode(&golden("sample device->host packetACK")).unwrap();
        assert_eq!((idx, ts), (0, 0x12345678));
        assert_eq!(msgs, vec![DeviceMessage::PacketAck { counter: 5 }]);
    }

    /// Frame a device->host payload (idx byte has direction bit 0x40 set).
    fn dev_frame(idx: u8, body: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.write_bits(0xDEADBEE, 32);
        body(&mut w);
        let pl = w.into_bytes();
        let mut v = vec![0xF0, 0, 0x21, 0x10, 0x77, 0x40 | idx];
        v.extend(&pl);
        v.push(checksum(&pl));
        v.push(0xF7);
        v
    }

    #[test]
    fn decode_topology_and_version() {
        let pkt = dev_frame(0, |w| {
            w.write_bits(1, 7); // topology
            w.write_bits(1, 8); // protocol version
            w.write_bits(1, 7); // devices
            w.write_bits(0, 8); // connections
            for c in b"LKB0123456789ABC" {
                w.write_bits(*c as u32, 7);
            }
            w.write_bits(0, 7);
            w.write_bits(17, 5);
            w.write_bits(1, 1);
            w.write_bits(6, 7); // version
            w.write_bits(0, 7);
            w.write_bits(5, 7);
            for c in b"1.3.9" {
                w.write_bits(*c as u32, 7);
            }
        });
        let (idx, ts, msgs) = decode(&pkt).unwrap();
        assert_eq!((idx, ts), (0, 0xDEADBEE));
        assert_eq!(
            msgs,
            vec![
                DeviceMessage::Topology {
                    devices: vec![TopologyDevice {
                        serial: "LKB0123456789ABC".into(),
                        index: 0,
                        battery: 17
                    }]
                },
                DeviceMessage::Version {
                    index: 0,
                    version: "1.3.9".into()
                },
            ]
        );
    }

    #[test]
    fn decode_program_event_and_config_update() {
        let pkt = dev_frame(0, |w| {
            w.write_bits(0x28, 7);
            for v in [0x424C4544u32, 2, 777] {
                w.write_bits(v, 32);
            }
            w.write_bits(0x18, 7);
            w.write_bits(4, 4);
            w.write_bits(4, 8);
            w.write_bits((-1i32) as u32, 32);
            w.write_bits((-4i32) as u32, 32);
            w.write_bits(4, 32);
        });
        let (_, _, msgs) = decode(&pkt).unwrap();
        assert_eq!(
            msgs,
            vec![
                DeviceMessage::ProgramEvent([0x424C4544, 2, 777]),
                DeviceMessage::ConfigUpdate {
                    item: 4,
                    value: -1,
                    min: -4,
                    max: 4
                },
            ]
        );
    }

    #[test]
    fn decode_rejects_bad_frames() {
        let mut good = golden("sample device->host packetACK");
        assert!(decode(&good).is_some());
        let n = good.len();
        good[n - 2] ^= 1;
        assert!(decode(&good).is_none());
        assert!(decode(&[0xF0, 0xF7]).is_none());
    }

    #[test]
    fn bit_writer_reader_roundtrip() {
        let mut w = BitWriter::new();
        w.write_bits(1, 7);
        w.write_bits(0, 9);
        assert_eq!(w.clone().into_bytes(), vec![1, 0, 0]);
        w.write_bits(0xABCDEF01, 32);
        let b = w.into_bytes();
        let mut r = BitReader::new(&b);
        assert_eq!(r.read_bits(7), 1);
        assert_eq!(r.read_bits(9), 0);
        assert_eq!(r.read_bits(32), 0xABCDEF01);
    }

    #[test]
    fn wide_read_does_not_overflow() {
        let data = [0x55u8; 20];
        let mut r = BitReader::new(&data);
        // 66 bits (touch decode) must not panic in debug builds.
        let _ = r.read_bits(66);
        let _ = r.read_bits(42);
        assert_eq!(r.remaining_bits(), 20 * 7 - 108);
    }

    #[test]
    fn misc() {
        assert_eq!(checksum(&[0x01, 0x00, 0x00]), 0x5A);
        assert_eq!(rgb565(255, 0, 0), [0x1f, 0]);
        assert_eq!(rgb565(255, 255, 255), [0xff, 0xff]);
        assert_eq!(PROGRAM.len(), 144);
        assert_eq!(PROGRAM.len(), PIXEL_HEAP_OFFSET);
    }
}
