//! Cheat codes in the formats Genesis Plus GX accepts, so a frontend's GPGX
//! cheat lists keep working (docs/RETROPAL.md):
//!
//! - Mega Drive: Game Genie `ABCD-EFGH`; Pro Action Replay or raw patch
//!   `AAAAAA:DDDD` (up to four data digits).
//! - Master System, Game Gear, SG-1000: Game Genie `DDA-AAA` or `DDA-AAA-CCC`
//!   (with a compare byte); Action Replay `00AA-AADD`; Fusion RAM `AAAA:DD`;
//!   Fusion ROM `CCAAAA:DD`.
//!
//! Several codes can be joined with `+` (or listed with spaces, newlines,
//! commas or semicolons). A code below `$FF0000` patches the
//! cartridge ROM: in place on the Mega Drive, and on the Master System for
//! whatever bank the Z80 reads at that address, only while the compare byte
//! (if any) matches. A work RAM code (`$FF0000` up, or `$C000` up on the
//! Master System) is written every frame, a byte when the data fits in one,
//! otherwise a word. With a Sega CD game running, codes below `$80000` write
//! PRG-RAM, codes at `$200000-$23FFFF` write word RAM (2M layout), and other
//! codes below `$FF0000` do nothing.
//!
//! Unlike GPGX, a byte code writes the byte at the address given (GPGX's
//! little-endian builds write its neighbour), lower-case hex digits are
//! accepted, and a cheat is identified by the frontend's index, so editing a
//! cheat replaces its codes.

use crate::machine::Machine;
use std::collections::BTreeMap;

/// One decoded code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Code {
    pub(crate) address: u32,
    pub(crate) data: u16,
    /// Master System ROM codes: patch only while the ROM holds this byte.
    pub(crate) compare: Option<u8>,
}

const GENIE: &[u8; 32] = b"ABCDEFGHJKLMNPRSTVWXYZ0123456789";

fn genie(c: u8) -> Option<u32> {
    let c = c.to_ascii_uppercase();
    GENIE.iter().position(|&g| g == c).map(|n| n as u32)
}

fn hex(s: &[u8]) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    s.iter()
        .try_fold(0, |v, &c| Some(v << 4 | (c as char).to_digit(16)?))
}

/// Decode one code; `md` selects the Mega Drive formats.
pub(crate) fn decode(code: &str, md: bool) -> Option<Code> {
    let s = code.trim().as_bytes();
    if md {
        return decode_md(s);
    }
    let mut c = decode_sms(s)?;
    // Z80 work RAM: $C000-$FFFF mirrors 8 KiB.
    if (0xc000..0x1_0000).contains(&c.address) {
        c.address = 0xff_0000 | (c.address & 0x1fff);
    }
    Some(c)
}

fn decode_md(s: &[u8]) -> Option<Code> {
    if s.len() == 9 && s[4] == b'-' {
        // Game Genie: eight characters of five bits each, shuffled into a
        // 24-bit address and 16-bit word.
        let mut n = [0u32; 8];
        for (slot, &c) in n.iter_mut().zip(s[..4].iter().chain(&s[5..])) {
            *slot = genie(c)?;
        }
        let data = n[0] << 3
            | n[1] >> 2
            | (n[5] >> 1) << 8
            | (n[4] & 1) << 12
            | (n[6] >> 3) << 13
            | (n[5] & 1) << 15;
        let address = n[7]
            | (n[6] & 7) << 5
            | (n[3] >> 4) << 8
            | n[2] << 9
            | (n[1] & 3) << 14
            | (n[4] >> 1) << 16
            | (n[3] & 15) << 20;
        return Some(Code {
            address,
            data: data as u16,
            compare: None,
        });
    }
    if s.len() >= 8 && s.len() <= 11 && s[6] == b':' {
        return Some(Code {
            address: hex(&s[..6])?,
            data: hex(&s[7..])? as u16,
            compare: None,
        });
    }
    None
}

fn decode_sms(s: &[u8]) -> Option<Code> {
    match s.len() {
        // Game Genie: DDA-AAA[-CCC]. The fourth address digit is the high
        // nibble, inverted; the compare byte is digits 1 and 3 of the last
        // group, rotated right by two and XORed with $BA.
        7 | 11 if s[3] == b'-' && (s.len() == 7 || s[7] == b'-') => {
            let data = hex(&s[..2])?;
            let low = hex(&[s[2], s[4], s[5]])?;
            let address = (hex(&s[6..7])? ^ 0xf) << 12 | low;
            let compare = if s.len() == 11 {
                let c = hex(&[s[8], s[10]])? as u8;
                Some(c.rotate_right(2) ^ 0xba)
            } else {
                None
            };
            Some(Code {
                address,
                data: data as u16,
                compare,
            })
        }
        // Action Replay: 00AA-AADD.
        9 if s[4] == b'-' => Some(Code {
            address: hex(&[s[2], s[3], s[5], s[6]])?,
            data: hex(&s[7..9])? as u16,
            compare: None,
        }),
        // Fusion RAM: AAAA:DD.
        7 if s[4] == b':' => Some(Code {
            address: hex(&s[..4])?,
            data: hex(&s[5..7])? as u16,
            compare: None,
        }),
        // Fusion ROM: CCAAAA:DD.
        9 if s[6] == b':' => Some(Code {
            address: hex(&s[2..6])?,
            data: hex(&s[7..9])? as u16,
            compare: Some(hex(&s[..2])? as u8),
        }),
        _ => None,
    }
}

/// The frontend's cheats, by index.
#[derive(Default)]
pub(crate) struct Cheats {
    list: BTreeMap<u32, (bool, Vec<Code>)>,
    /// Mega Drive ROM bytes replaced in place: offset and original value.
    patched: Vec<(usize, u8)>,
}

impl Cheats {
    /// Set cheat `index` from `text`: codes joined with `+` (as GPGX and
    /// RetroArch's cheat files do), or with spaces, newlines, commas or
    /// semicolons from a pasted list. Pieces that are not codes are skipped.
    /// Returns false when no code in it is valid, which removes the cheat.
    pub(crate) fn set(&mut self, index: u32, enabled: bool, text: &str, md: bool) -> bool {
        let codes: Vec<Code> = text
            .split(|c: char| c == '+' || c == ',' || c == ';' || c.is_whitespace())
            .filter_map(|c| decode(c, md))
            .collect();
        if codes.is_empty() {
            self.list.remove(&index);
            return false;
        }
        self.list.insert(index, (enabled, codes));
        true
    }

    pub(crate) fn clear(&mut self) {
        self.list.clear();
    }

    fn active(&self) -> impl Iterator<Item = &Code> {
        self.list
            .values()
            .filter(|(on, _)| *on)
            .flat_map(|(_, codes)| codes)
    }

    /// Whether `c` writes RAM every frame rather than patching ROM.
    fn is_ram(c: &Code, cd: bool) -> bool {
        c.address >= 0xff_0000
            || (cd && (c.address < 0x8_0000 || (0x20_0000..0x24_0000).contains(&c.address)))
    }

    /// Restore the ROM, then patch it with the active ROM codes. Call after
    /// any change and after the machine is rebuilt.
    pub(crate) fn apply_rom(&mut self, machine: &mut Machine) {
        match machine {
            Machine::Md(g) => {
                let rom = &mut g.hw.cart.rom;
                for &(i, v) in self.patched.iter().rev() {
                    if let Some(b) = rom.get_mut(i) {
                        *b = v;
                    }
                }
                self.patched.clear();
                // A disc game has no cartridge ROM to patch (Mode 1 has one).
                if g.hw.scd.as_ref().is_some_and(|s| !s.mode1) {
                    return;
                }
                let codes: Vec<Code> = self
                    .active()
                    .filter(|c| !Self::is_ram(c, false))
                    .copied()
                    .collect();
                for c in codes {
                    let i = (c.address & 0xff_fffe) as usize;
                    if i + 1 < rom.len() {
                        self.patched.extend([(i, rom[i]), (i + 1, rom[i + 1])]);
                        rom[i..i + 2].copy_from_slice(&c.data.to_be_bytes());
                    }
                }
            }
            Machine::Ms(m) => m.hw.set_rom_patches(
                self.active()
                    .filter(|c| !Self::is_ram(c, false) && c.address < 0x1_0000)
                    .map(|c| (c.address as u16, c.data as u8, c.compare))
                    .collect(),
            ),
        }
    }

    /// Write the active RAM codes (once per frame, before it runs).
    pub(crate) fn apply_ram(&self, machine: &mut Machine) {
        match machine {
            Machine::Md(g) => {
                let cd = g.hw.scd.as_ref().is_some_and(|s| !s.mode1);
                for c in self.active().filter(|c| Self::is_ram(c, cd)) {
                    let write_byte = |g: &mut crate::genesis::Genesis, a: u32, v: u8| match a {
                        0xff_0000.. => {
                            if let Some(b) = g.hw.ram.get_mut(((a & 0xffff) ^ 1) as usize) {
                                *b = v;
                            }
                        }
                        0x20_0000.. => {
                            if let Some(s) = g.hw.scd.as_mut() {
                                let i = s.hw.word_main(a).unwrap_or((a & 0x3_ffff) as usize);
                                if let Some(b) = s.hw.word.get_mut(i) {
                                    *b = v;
                                }
                            }
                        }
                        _ => {
                            if let Some(s) = g.hw.scd.as_mut()
                                && let Some(b) = s.hw.prg.get_mut((a & 0x7_ffff) as usize)
                            {
                                *b = v;
                            }
                        }
                    };
                    if c.data > 0xff {
                        let [hi, lo] = c.data.to_be_bytes();
                        write_byte(g, c.address & !1, hi);
                        write_byte(g, c.address | 1, lo);
                    } else {
                        write_byte(g, c.address, c.data as u8);
                    }
                }
            }
            Machine::Ms(m) => {
                let mask = m.hw.ram_mask;
                for c in self.active().filter(|c| c.address >= 0xff_0000) {
                    m.hw.ram[c.address as usize & mask] = c.data as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::z80::Z80Bus;

    fn code(address: u32, data: u16, compare: Option<u8>) -> Option<Code> {
        Some(Code {
            address,
            data,
            compare,
        })
    }

    #[test]
    fn mega_drive_formats() {
        assert_eq!(decode("AAAA-AAAA", true), code(0, 0, None));
        // One character at a time lands in its documented bits.
        assert_eq!(decode("BAAA-AAAA", true), code(0, 0x0008, None));
        assert_eq!(decode("AAAA-AAAB", true), code(0x00_0001, 0, None));
        assert_eq!(decode("AAA9-AAAA", true), code(0xf0_0100, 0, None));
        assert_eq!(decode("AAAA-9AAA", true), code(0x0f_0000, 0x1000, None));
        assert_eq!(decode("aaaa-aaab", true), decode("AAAA-AAAB", true));
        assert_eq!(decode("FF0123:00A5", true), code(0xff_0123, 0x00a5, None));
        assert_eq!(decode("01F2A4:4E71", true), code(0x01_f2a4, 0x4e71, None));
        assert_eq!(
            decode("AAAA-AAAI", true),
            None,
            "I is not a Game Genie letter"
        );
        assert_eq!(decode("01F2A4-4E71", true), None);
    }

    #[test]
    fn master_system_formats() {
        // Game Genie: data $3A, address $1234 (high digit inverted).
        assert_eq!(decode("3A2-34E", false), code(0x1234, 0x3a, None));
        // Compare digits 1 and 3 ($5D) rotate right by two and XOR $BA.
        let compare = 0x5du8.rotate_right(2) ^ 0xba;
        assert_eq!(
            decode("3A2-34E-5FD", false),
            code(0x1234, 0x3a, Some(compare))
        );
        assert_eq!(decode("3a2-34e-5fd", false), decode("3A2-34E-5FD", false));
        assert_eq!(
            decode("3A2-34E-5F", false),
            None,
            "the compare group has three digits"
        );
        // Codes in the Z80 work RAM range become per-frame RAM writes.
        assert_eq!(decode("3A2-343", false), code(0xff_0234, 0x3a, None));
        assert_eq!(decode("00C0-1263", false), code(0xff_0012, 0x63, None));
        assert_eq!(decode("C012:63", false), code(0xff_0012, 0x63, None));
        assert_eq!(decode("A51234:00", false), code(0x1234, 0, Some(0xa5)));
    }

    const MD: &[u8] = include_bytes!("../tests/roms/genesis_smoke.bin");
    const SMS: &[u8] = include_bytes!("../tests/roms/sms_smoke.bin");

    fn md(m: &Machine) -> &crate::genesis::Genesis {
        match m {
            Machine::Md(g) => g,
            Machine::Ms(_) => unreachable!("Mega Drive fixture"),
        }
    }

    #[test]
    fn mega_drive_rom_codes_patch_words_and_undo_in_reverse() {
        let mut m = Machine::load(MD, None).unwrap();
        let original = md(&m).hw.cart.rom.clone();
        let mut c = Cheats::default();
        // Two codes on one word: the later one wins, and both undo cleanly.
        c.set(0, true, "000120:4E71+000121:1234", true);
        c.apply_rom(&mut m);
        assert_eq!(&md(&m).hw.cart.rom[0x120..0x122], &[0x12, 0x34]);
        assert_eq!(md(&m).hw.cart.read8(0x121), 0x34);
        // Past the end of the ROM: ignored.
        c.set(1, true, "3FFFFE:FFFF", true);
        c.apply_rom(&mut m);
        assert_eq!(md(&m).hw.cart.rom.len(), original.len());
        c.set(0, false, "000120:4E71+000121:1234", true);
        c.apply_rom(&mut m);
        assert_eq!(md(&m).hw.cart.rom, original);
    }

    #[test]
    fn ram_codes_write_words_and_the_exact_byte() {
        let mut m = Machine::load(MD, None).unwrap();
        let neighbour = md(&m).hw.ram[0x13];
        let mut c = Cheats::default();
        c.set(0, true, "FF0010:1234+FF0013:0056", true);
        c.apply_ram(&mut m);
        let ram = &md(&m).hw.ram;
        // Work RAM keeps each 68000 word byte-swapped: byte A is at A ^ 1.
        assert_eq!([ram[0x11], ram[0x10]], [0x12, 0x34]);
        assert_eq!(ram[0x13 ^ 1], 0x56, "the byte at $FF0013");
        assert_eq!(ram[0x13], neighbour, "not the byte next to it");

        let mut m = Machine::load(SMS, Some("smoke.sms")).unwrap();
        c.set(0, true, "C012:63+00E0-1364", false);
        c.apply_ram(&mut m);
        let Machine::Ms(s) = &mut m else {
            unreachable!("Master System fixture")
        };
        assert_eq!((s.hw.ram[0x12], s.hw.ram[0x13]), (0x63, 0x64));
        assert_eq!(s.hw.read(0xe012), 0x63, "mirrored at $E000");
    }

    #[test]
    fn master_system_rom_codes_follow_the_compare_byte() {
        let mut m = Machine::load(SMS, Some("smoke.sms")).unwrap();
        let Machine::Ms(s) = &mut m else {
            unreachable!("Master System fixture")
        };
        let (b0, b1, b2) = (s.hw.read(0x100), s.hw.read(0x101), s.hw.read(0x102));
        let mut c = Cheats::default();
        c.set(0, true, &format!("{b0:02X}0100:5A"), false);
        c.set(1, true, &format!("{:02X}0101:5B", !b1), false);
        // Game Genie without a compare byte: always applies.
        c.set(2, true, "A51-02F", false);
        c.apply_rom(&mut m);
        let Machine::Ms(s) = &mut m else {
            unreachable!()
        };
        assert_eq!(s.hw.read(0x100), 0x5a, "compare byte matches");
        assert_eq!(s.hw.read(0x101), b1, "compare byte differs");
        assert_eq!(s.hw.read(0x102), 0xa5);
        c.clear();
        c.apply_rom(&mut m);
        let Machine::Ms(s) = &mut m else {
            unreachable!()
        };
        assert_eq!((s.hw.read(0x100), s.hw.read(0x102)), (b0, b2));
    }

    /// Differential against GPGX's own decoder (`scripts/check-gpgx-cheats.sh`
    /// writes its output): one line per code, `M|S <code> <address> <data>
    /// <compare>` or `M|S <code> invalid`.
    #[test]
    #[ignore = "needs GPGX output from scripts/check-gpgx-cheats.sh"]
    fn decodes_like_gpgx() {
        let path = std::env::var("BLASTCORE_GPGX_CHEATS").expect("BLASTCORE_GPGX_CHEATS");
        let text = std::fs::read_to_string(path).expect("GPGX output");
        let mut differ = Vec::new();
        let mut n = 0;
        for line in text.lines() {
            let f: Vec<&str> = line.split(' ').collect();
            let ours = decode(f[1], f[0] == "M").map(|c| {
                let compare = c.compare.unwrap_or(0);
                format!("{:06X} {:04X} {compare:02X}", c.address, c.data)
            });
            let gpgx = (f[2] != "invalid").then(|| f[2..].join(" "));
            if ours != gpgx {
                differ.push(format!("{line} / blastcore {ours:?}"));
            }
            n += 1;
        }
        assert!(n > 0, "no codes");
        let first = &differ[..differ.len().min(5)];
        assert!(
            differ.is_empty(),
            "{} of {n} codes differ: {first:?}",
            differ.len()
        );
        println!("{n} codes decode as GPGX decodes them");
    }

    #[test]
    fn cheats_are_keyed_by_index_and_joined_codes_split() {
        let mut c = Cheats::default();
        assert!(c.set(0, true, "FF0000:0012+FF0002:1234", true));
        assert_eq!(c.active().count(), 2);
        assert!(c.set(
            0,
            true,
            " FF0000:0012\nFF0002:1234, AAAA-AAAA; infinite lives",
            true
        ));
        assert_eq!(
            c.active().count(),
            3,
            "pasted lists split; words are skipped"
        );
        assert!(c.set(0, false, "FF0000:0012", true));
        assert_eq!(c.active().count(), 0);
        assert!(!c.set(1, true, "nonsense", true));
        assert!(!c.list.contains_key(&1));
        c.clear();
        assert!(c.list.is_empty());
    }

    #[test]
    fn sms_ram_mask_last_rom_patch_and_scd_1m_word_ram_cheats() {
        // SG-1000 has 1 KiB work RAM (ram_mask = 0x3ff); codes above $C3FF wrap safely.
        let sg = include_bytes!("../tests/roms/sg_smoke.bin");
        let mut m = Machine::load(sg, Some("smoke.sg")).unwrap();
        let mut c = Cheats::default();
        c.set(0, true, "C405:77", false);
        c.apply_ram(&mut m);
        let Machine::Ms(s) = &m else { unreachable!() };
        assert_eq!(s.hw.ram[5], 0x77);

        // Overlapping SMS ROM codes: later index wins (matching Mega Drive).
        let mut m = Machine::load(SMS, Some("smoke.sms")).unwrap();
        let mut c = Cheats::default();
        c.set(0, true, "111-00F", false);
        c.set(1, true, "221-00F", false);
        c.apply_rom(&mut m);
        let Machine::Ms(s) = &mut m else {
            unreachable!()
        };
        assert_eq!(s.hw.read(0x100), 0x22);

        // Sega CD 1M Word RAM cheat writes through word_main(a), not flat 2M index.
        let boot = include_bytes!("../tests/roms/scd_boot.bin");
        let mut g = crate::genesis::Genesis::new_cd(boot, None).unwrap();
        {
            let scd = g.hw.scd.as_mut().unwrap();
            scd.hw.mode1m = true;
            scd.hw.ret = true;
        }
        let mut m = Machine::Md(Box::new(g));
        let mut c = Cheats::default();
        c.set(0, true, "200002:00AB", true);
        c.apply_ram(&mut m);
        let Machine::Md(g) = &m else { unreachable!() };
        let scd = g.hw.scd.as_ref().unwrap();
        assert_eq!(scd.hw.main_peek8(0x20_0002), 0xab);
    }
}
