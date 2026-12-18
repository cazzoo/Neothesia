//! Factory-firmware SysEx commands, as used by ROLI Dashboard.
//!
//! Frame: `F0 00 21 10 77 <dev> <8 command bytes> <checksum> F7`, device id
//! 0x37 for a LUMI. The 8 command bytes are a BLOCKS config-set message
//! (`0x10`, cmd 0, 8-bit item, 32-bit value); items follow the documented
//! layout of benob/LUMI-lights SYSEX.txt (not copied here).

use crate::codec::{config_set_payload, frame};

/// Device byte of factory-addressed frames; replies carry it back masked to 0x37.
pub const DEVICE_ID: u8 = 0x37;

mod item {
    pub const OCTAVE: u8 = 4;
    pub const STRIKE_SENSITIVITY: u8 = 10;
    pub const PRESSURE_SENSITIVITY: u8 = 13;
    pub const FIXED_VELOCITY_ENABLE: u8 = 15;
    pub const FIXED_VELOCITY_VALUE: u8 = 16;
    pub const COLOUR_MODE: u8 = 20;
    pub const BRIGHTNESS: u8 = 36;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourMode {
    Rainbow,
    Single,
    Piano,
    Night,
}

fn cmd(item: u8, value: i32) -> Vec<u8> {
    frame(DEVICE_ID, &config_set_payload(item, value))
}

pub fn factory_colour_mode(m: ColourMode) -> Vec<u8> {
    cmd(item::COLOUR_MODE, m as i32)
}

/// Brightness 0..=100 (clamped).
pub fn factory_brightness(percent: u8) -> Vec<u8> {
    cmd(item::BRIGHTNESS, percent.min(100) as i32)
}

/// Octave shift; the document lists -4..=5. Not clamped here (device limits
/// are learned at runtime), the device ignores out-of-range values.
pub fn factory_octave(octave: i8) -> Vec<u8> {
    cmd(item::OCTAVE, octave as i32)
}

/// Strike sensitivity 0..=127 (clamped).
pub fn factory_strike_sensitivity(v: u8) -> Vec<u8> {
    cmd(item::STRIKE_SENSITIVITY, v.min(127) as i32)
}

/// Pressure sensitivity 0..=127 (clamped).
pub fn factory_pressure_sensitivity(v: u8) -> Vec<u8> {
    cmd(item::PRESSURE_SENSITIVITY, v.min(127) as i32)
}

/// Two SysEx messages, each to be sent on its own: the enable flag, then the
/// velocity value (0..=127, clamped).
pub fn factory_fixed_velocity(enabled: bool, value: u8) -> [Vec<u8>; 2] {
    [
        cmd(item::FIXED_VELOCITY_ENABLE, enabled as i32),
        cmd(item::FIXED_VELOCITY_VALUE, value.min(127) as i32),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum;

    /// Build `F0 00 21 10 77 37 <8 bytes> ck F7` from the SYSEX.txt command bytes.
    fn f(cmd8: [u8; 8]) -> Vec<u8> {
        let mut v = vec![0xF0, 0x00, 0x21, 0x10, 0x77, 0x37];
        v.extend(cmd8);
        v.push(checksum(&cmd8));
        v.push(0xF7);
        v
    }

    #[test]
    fn octave() {
        // SYSEX.txt:97 "10 40 00 7F 7F 7F 7F 03 // -4", :100 "... 60 ... // -1",
        // :101 "10 40 00 00 00 00 00 00 // 0", :103 "10 40 40 00 .. // 2"
        assert_eq!(
            factory_octave(-4),
            f([0x10, 0x40, 0x00, 0x7F, 0x7F, 0x7F, 0x7F, 0x03])
        );
        assert_eq!(
            factory_octave(-1),
            f([0x10, 0x40, 0x60, 0x7F, 0x7F, 0x7F, 0x7F, 0x03])
        );
        assert_eq!(factory_octave(0), f([0x10, 0x40, 0x00, 0, 0, 0, 0, 0]));
        assert_eq!(factory_octave(2), f([0x10, 0x40, 0x40, 0, 0, 0, 0, 0]));
        // :105-106 "10 40 00 01 .." (4), "10 40 20 01 .." (5). Line 104 lists
        // "10 40 60 01" for 3, which by the surrounding pattern encodes 7: a
        // typo in the source; value 3 is derived as "10 40 60 00 ..".
        assert_eq!(factory_octave(3), f([0x10, 0x40, 0x60, 0x00, 0, 0, 0, 0]));
        assert_eq!(factory_octave(4), f([0x10, 0x40, 0x00, 0x01, 0, 0, 0, 0]));
        assert_eq!(factory_octave(5), f([0x10, 0x40, 0x20, 0x01, 0, 0, 0, 0]));
    }

    #[test]
    fn brightness() {
        // SYSEX.txt:77 0% "10 40 04 00 ..", :79 50% "10 40 44 0C ..", :81 100% "10 40 04 19 .."
        assert_eq!(
            factory_brightness(0),
            f([0x10, 0x40, 0x04, 0x00, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_brightness(50),
            f([0x10, 0x40, 0x44, 0x0C, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_brightness(100),
            f([0x10, 0x40, 0x04, 0x19, 0, 0, 0, 0])
        );
    }

    #[test]
    fn colour_mode() {
        // SYSEX.txt:144-147
        assert_eq!(
            factory_colour_mode(ColourMode::Rainbow),
            f([0x10, 0x40, 0x02, 0, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_colour_mode(ColourMode::Single),
            f([0x10, 0x40, 0x22, 0, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_colour_mode(ColourMode::Piano),
            f([0x10, 0x40, 0x42, 0, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_colour_mode(ColourMode::Night),
            f([0x10, 0x40, 0x62, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn strike_sensitivity() {
        // SYSEX.txt:126 min "10 20 01 00 .." (0), :127 max "10 20 61 1F .." (127)
        // :124 low "10 20 01 06" decodes to 24, :125 high "10 20 41 1B" to 110
        // (value = byte2 bits5-6 | byte3<<2).
        assert_eq!(
            factory_strike_sensitivity(0),
            f([0x10, 0x20, 0x01, 0x00, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_strike_sensitivity(127),
            f([0x10, 0x20, 0x61, 0x1F, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_strike_sensitivity(24),
            f([0x10, 0x20, 0x01, 0x06, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_strike_sensitivity(110),
            f([0x10, 0x20, 0x41, 0x1B, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_strike_sensitivity(200),
            factory_strike_sensitivity(127)
        );
    }

    #[test]
    fn pressure_sensitivity() {
        // SYSEX.txt:132 min "10 50 01 00 ..", :133 max "10 50 61 1F ..", :130 high "10 50 01 19" (100)
        assert_eq!(
            factory_pressure_sensitivity(0),
            f([0x10, 0x50, 0x01, 0x00, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_pressure_sensitivity(127),
            f([0x10, 0x50, 0x61, 0x1F, 0, 0, 0, 0])
        );
        assert_eq!(
            factory_pressure_sensitivity(100),
            f([0x10, 0x50, 0x01, 0x19, 0, 0, 0, 0])
        );
    }

    #[test]
    fn fixed_velocity() {
        // SYSEX.txt:136 on "10 70 21 00 ..", :137 off "10 70 01 00 ..",
        // :140 value 123 "10 00 62 1E ..", :141 value 127 "10 00 62 1F ..".
        // The function returns the enable message and the value message, each a
        // single SysEx.
        let on = [
            f([0x10, 0x70, 0x21, 0, 0, 0, 0, 0]),
            f([0x10, 0x00, 0x62, 0x1F, 0, 0, 0, 0]),
        ];
        assert_eq!(factory_fixed_velocity(true, 127), on);
        let off = [
            f([0x10, 0x70, 0x01, 0, 0, 0, 0, 0]),
            f([0x10, 0x00, 0x62, 0x1E, 0, 0, 0, 0]),
        ];
        assert_eq!(factory_fixed_velocity(false, 123), off);
        for m in factory_fixed_velocity(true, 1) {
            assert_eq!(m.iter().filter(|b| **b == 0xF7).count(), 1);
        }
    }
}
