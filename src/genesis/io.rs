//! Genesis I/O chip: version register, 3/6-button pads, Mega Mouse, Team Player,
//! 4-Way Play, Sega Activator, XE-1AP and port-B light guns (Menacer, Justifiers).

use crate::state::{StateReader, StateWriter};

/// Pad buttons, set = pressed.
pub mod button {
    pub const UP: u16 = 1;
    pub const DOWN: u16 = 2;
    pub const LEFT: u16 = 4;
    pub const RIGHT: u16 = 8;
    pub const B: u16 = 0x10;
    pub const C: u16 = 0x20;
    pub const A: u16 = 0x40;
    pub const START: u16 = 0x80;
    pub const Z: u16 = 0x100;
    pub const Y: u16 = 0x200;
    pub const X: u16 = 0x400;
    pub const MODE: u16 = 0x800;
}

/// Mega Mouse TH/TR handshake state (GPGX `mouse.c`).
#[derive(Clone, Copy, Debug, Default)]
struct Mouse {
    state: u8,
    counter: u8,
    wait: u8,
}

impl Mouse {
    const RESET: Self = Self {
        state: 0x60,
        counter: 0,
        wait: 0,
    };
}

/// Multitap on a port. 4-Way Play spans both ports (pads on A, select lines on B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tap {
    #[default]
    None,
    TeamPlayer,
    WayPlay,
}

/// Light gun on port B (GPGX `lightgun.c`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gun {
    #[default]
    None,
    Menacer,
    Justifiers,
}

#[derive(Clone, Debug, Default)]
pub struct Io {
    data: [u8; 3],
    ctrl: [u8; 3],
    /// Serial registers $0F-$1F (TxData, RxData, S-Ctrl for each port).
    serial: [u8; 9],
    count: [u8; 2],
    /// Frame-relative master clock at which a 6-button pad forgets its count
    /// of TH's rises (GPGX: the line ends left until then).
    until: [u32; 2],
    /// Frame-relative master clock of the current access.
    pub now: u32,
    /// TH as seen by each pad and the time a 0->1 change via the pull-up
    /// lands (GPGX `Latency`: 172 clocks after TH becomes an input).
    th: [bool; 2],
    latency: [u32; 2],
    pub buttons: [u16; 2],
    /// Nothing plugged in: the console's pull-ups read every line high
    /// (GPGX `NO_SYSTEM`), so games see no pad.
    pub empty: [bool; 2],
    pub six_button: [bool; 2],
    /// Pad type for the automatic setting: six buttons only when the
    /// cartridge header lists `6` among its I/O devices, as in GPGX.
    pub six_default: bool,
    /// Port has a Mega Mouse; `mouse_xy` is this frame's motion (Y up).
    pub mouse: [bool; 2],
    pub mouse_xy: [(i16, i16); 2],
    mice: [Mouse; 2],
    pub tap: [Tap; 2],
    /// Multitap pads (6-button): Team Player port A = 0-3, port B = 4-7; 4-Way Play = 0-3.
    pub tap_pads: [u16; 8],
    /// Extra 3-button pads plugged into a Codemasters J-Cart cartridge.
    pub jcart_pads: [u16; 2],
    /// Team Player TH/TR state and read counter per port (GPGX `teamplayer.c`).
    team: [(u8, u8); 2],
    /// 4-Way Play TH/TR/TL latch from port B and per-pad 6-button state.
    latch: u8,
    way_count: [u8; 4],
    way_until: [u32; 4],
    way_th: [bool; 4],
    way_latency: [u32; 4],
    /// Sega Activator per port: `buttons` holds the 16 IR sensors; (TH/D0 state, step).
    pub activator: [bool; 2],
    act: [(u8, u8); 2],
    /// Dempa XE-1AP per port: `buttons` uses GPGX `INPUT_XE_*` bits; axes are
    /// (stick X, stick Y, throttle); (TH state, cycle, latency).
    pub xe: [bool; 2],
    pub xe_axes: [(u8, u8, u8); 2],
    xe_state: [(u8, u8, u8); 2],
    pub gun: Gun,
    /// Preferred device and beam offsets derived from the loaded game's header.
    pub(crate) gun_profile: Option<(Gun, (i16, i16))>,
    /// Gun aim in screen pixels (off-screen = -1000) and A/B/C/Start buttons, per gun.
    pub gun_xy: [(i16, i16); 2],
    pub gun_buttons: [u16; 2],
    /// Justifier TH/TR latch; TR (bit 5) selects the gun.
    gun_state: u8,
    pub export: bool,
    pub pal: bool,
    /// Sega CD attached: clears the `!DISK` bit (bit 5) of the version register.
    pub scd: bool,
    /// The console's version number, the version register's low bits: 0 before
    /// the models with a boot ROM.
    pub revision: u8,
}

/// Power-on serial registers: TxData $FF/$FF/$FB, the rest 0 (GPGX `io_reset`).
const SERIAL_RESET: [u8; 9] = [0xff, 0, 0, 0xff, 0, 0, 0xfb, 0, 0];

/// A 6-button pad of GPGX keeps its count for 27 line ends after the last of
/// the four rises of TH.
const GPGX_PAD: bool = cfg!(feature = "gpgx-parity");

/// How long a 6-button pad keeps its count from the first rise of TH, in
/// ninths of a line, so that what is left of it fits in a state's byte. A
/// capacitor runs down in 1.6-1.8 ms (measured by Ein Terakawa, "Interface
/// Protocol of SEGA MegaDrive's 6-Button-Controller"). This is 1.73 ms, the
/// middle of what the Joystick Test Program (PD) prints for a Genesis.
const PAD_TIME: u32 = if GPGX_PAD { 27 } else { 245 };
const PAD_TICK: u32 = if GPGX_PAD { 1 } else { super::LINE_MCLK / 9 };

/// What is left of the pads' times at the end of a frame, for a state.
fn ticks_left<const N: usize>(until: [u32; N]) -> [u8; N] {
    until.map(|t| (t / PAD_TICK).min(255) as u8)
}

fn read_ticks<const N: usize>(r: &mut StateReader) -> [u32; N] {
    let mut left = [0; N];
    r.bytes_into(&mut left);
    left.map(|t| u32::from(t) * PAD_TICK)
}

impl Io {
    pub fn new(export: bool, pal: bool) -> Self {
        Self {
            data: [0; 3],
            serial: SERIAL_RESET,
            th: [true; 2],
            way_th: [true; 4],
            six_button: [true; 2],
            mice: [Mouse::RESET; 2],
            gun_state: 0x40,
            export,
            pal,
            scd: false,
            revision: 0,
            ..Self::default()
        }
    }

    pub fn reset(&mut self) {
        self.data = [0; 3];
        self.ctrl = [0; 3];
        self.serial = SERIAL_RESET;
        self.count = [0; 2];
        self.until = [0; 2];
        self.th = [true; 2];
        self.latency = [0; 2];
        self.mice = [Mouse::RESET; 2];
        self.team = [(0x60, 0); 2];
        self.latch = 0;
        self.way_count = [0; 4];
        self.way_until = [0; 4];
        self.way_th = [true; 4];
        self.way_latency = [0; 4];
        self.act = [(0x40, 0); 2];
        self.xe_state = [(0x40, 11, 0); 2];
        self.gun_state = 0x40;
    }

    pub fn frame(&mut self) {}

    pub fn end_frame(&mut self, mclk: u32) {
        for l in self.latency.iter_mut().chain(&mut self.way_latency) {
            *l = l.saturating_sub(mclk);
        }
        if !GPGX_PAD {
            for t in self.until.iter_mut().chain(&mut self.way_until) {
                *t = t.saturating_sub(mclk);
            }
        }
    }

    fn plain_pad(&self, p: usize) -> bool {
        !self.empty[p]
            && self.tap[p] == Tap::None
            && !(p == 1 && self.gun != Gun::None)
            && !self.activator[p]
            && !self.xe[p]
            && !self.mouse[p]
    }

    /// TH driven high as an output while the pad still sees it low; after
    /// four rises the pad stays in 3-button mode.
    fn pad_rise(&mut self, p: usize) {
        if self.ctrl[p] & 0x40 != 0 && self.data[p] & 0x40 != 0 && !self.th[p] {
            (self.count[p], self.until[p]) = self.count_rise(self.count[p], self.until[p]);
        }
    }

    /// A 6-button pad's count as it is now: none once its time is over.
    fn counted(&self, count: u8, until: u32) -> u8 {
        if GPGX_PAD || self.now < until {
            count
        } else {
            0
        }
    }

    /// Counts a rise of TH, up to four. The first starts the pad's time.
    fn count_rise(&self, count: u8, until: u32) -> (u8, u32) {
        match self.counted(count, until) {
            n @ 0..4 if GPGX_PAD => (n + 1, PAD_TIME),
            0 => (1, (self.now / PAD_TICK + PAD_TIME) * PAD_TICK),
            n @ 1..4 => (n + 1, until),
            n => (n, until),
        }
    }

    fn th_update(&mut self, p: usize) {
        if self.ctrl[p] & 0x40 != 0 {
            self.latency[p] = 0;
            self.th[p] = self.data[p] & 0x40 != 0;
        } else {
            if !self.th[p] {
                self.latency[p] = self.now + 172;
            }
            self.th[p] = true;
        }
    }

    /// Once per line, GPGX `gamepad_refresh`: its pads forget their counts
    /// at the end of a line.
    pub fn line(&mut self) {
        if GPGX_PAD {
            let pads = self.count.iter_mut().chain(&mut self.way_count);
            for (n, t) in pads.zip(self.until.iter_mut().chain(&mut self.way_until)) {
                *t = t.saturating_sub(1);
                if *t == 0 {
                    *n = 0;
                }
            }
        }
    }

    pub fn set_tap(&mut self, p: usize, tap: Tap) {
        if tap == Tap::WayPlay || self.tap[p] == Tap::WayPlay {
            let other = if tap == Tap::WayPlay { tap } else { Tap::None };
            self.tap[p ^ 1] = other;
        }
        self.tap[p] = tap;
        self.team = [(0x60, 0); 2];
        self.latch = 0;
        self.way_count = [0; 4];
        self.way_until = [0; 4];
        self.way_th = [true; 4];
        self.way_latency = [0; 4];
    }

    pub fn set_activator(&mut self, p: usize, on: bool) {
        self.activator[p] = on;
        self.act[p] = (0x40, 0);
    }

    /// GPGX `activator.c`: D0 edges step through ID and four sensor nibbles; D1 echoes D0.
    fn activator_read(&self, p: usize) -> u8 {
        let data = !self.buttons[p];
        let (state, n) = self.act[p];
        let nibble = match n {
            0 => 0x04,
            1 => (data << 2) & 0x3c,
            2 => (data >> 2) & 0x3c,
            3 => (data >> 6) & 0x3c,
            _ => (data >> 10) & 0x3c,
        };
        (state & 1) << 1 | nibble as u8
    }

    fn activator_write(&mut self, p: usize) {
        let (s, n) = &mut self.act[p];
        let d = (*s & !self.ctrl[p]) | (self.data[p] & self.ctrl[p]);
        if (*s ^ d) & 0x40 != 0 {
            *n = 0;
        } else if (*s ^ d) & 1 != 0 && *n < 4 {
            *n += 1;
        }
        *s = d;
    }

    pub fn set_xe(&mut self, p: usize, on: bool) {
        self.xe[p] = on;
        self.xe_axes[p] = (128, 128, 128);
        self.xe_state[p] = (0x40, 11, 0);
    }

    /// GPGX `xe_1ap.c`: TH falling restarts 12 nibble cycles; TL = cycle parity, TR = busy.
    fn xe_read(&mut self, p: usize) -> u8 {
        let pad = self.buttons[p];
        let n = !pad;
        let (x, y, t) = self.xe_axes[p];
        let (_, c, lat) = &mut self.xe_state[p];
        let mut d = match *c {
            0 => (n >> 10) as u8 & 15,
            1 => (n >> 4) as u8 & 15 & !((pad >> 6) as u8 & 0x0c),
            2 => x >> 4,
            3 => y >> 4,
            5 => t >> 4,
            6 => x & 15,
            7 => y & 15,
            9 => t & 15,
            4 | 8 => 0,
            11 => (n >> 6) as u8 & 15,
            _ => 15,
        } | (*c & 1) << 4;
        if *lat > 0 {
            if *lat > 1 {
                d |= 0x20;
            }
            *lat -= 1;
        } else if *c <= 10 {
            *c += 1;
            *lat = 3;
        }
        d
    }

    fn xe_write(&mut self, p: usize) {
        let (s, c, lat) = &mut self.xe_state[p];
        let d = (*s & !self.ctrl[p]) | (self.data[p] & self.ctrl[p]);
        if d & 0x40 == 0 && *s & 0x40 != 0 {
            (*c, *lat) = (0, 3);
        }
        *s = d;
    }

    pub(crate) fn read_gun_profile(&mut self, header: &[u8]) {
        let field = header.get(0x150..0x180).unwrap_or_default();
        // Titles can be padded with spaces between words in this fixed-width field.
        let title = String::from_utf8_lossy(field);
        let title = title.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        let menacer = [
            ("MENACER", (82, 0)),
            ("T2 ; THE ARCADE GAME", (133, -8)),
            ("BODY COUNT", (68, -24)),
            ("CORPSE KILLER", (64, -8)),
            ("CRIME PATROL", (61, 0)),
            ("MAD DOG II THE LOST GOLD", (70, 18)),
            ("MAD DOG MCCREE", (49, 0)),
            ("WHO SHOT JOHNNY ROCK?", (60, 30)),
        ];
        self.gun_profile = if title.contains("LETHAL ENFORCERS") || title.contains("SNATCHER") {
            let x = if title.contains("GUN FIGHTERS") {
                24
            } else {
                0
            };
            Some((Gun::Justifiers, (x, 0)))
        } else {
            menacer
                .into_iter()
                .find(|(name, _)| title.contains(name))
                .map(|(_, offset)| (Gun::Menacer, offset))
        };
    }

    pub fn set_gun(&mut self, gun: Gun) {
        self.gun = gun;
        self.gun_state = 0x40;
    }

    /// Gun whose spot can trigger the HV latch: the Justifier selected by TR, else the Menacer.
    pub fn gun_index(&self) -> usize {
        match self.gun {
            Gun::Justifiers => (self.gun_state >> 5) as usize & 1,
            _ => 0,
        }
    }

    /// Port B control bit 7 enables TH-driven light-gun interrupts.
    pub fn gun_hl(&self) -> bool {
        self.ctrl[1] & 0x80 != 0
    }

    fn gun_read(&self) -> u8 {
        match self.gun {
            // D0-D3 = B, A (trigger), C, Start, active high; TH reads 1.
            Gun::Menacer => {
                let d = (self.gun_buttons[0] >> 4) as u8;
                (d & 9) | ((d >> 1) & 2) | ((d << 1) & 4) | 0x40
            }
            Gun::Justifiers if self.gun_state & 0x40 != 0 => 0x30,
            // D0 = trigger (A), D1 = Start, active low.
            _ => ((!self.gun_buttons[self.gun_index()] >> 6) & 3) as u8 | 0x70,
        }
    }

    fn pad(&self, p: usize) -> u8 {
        let (b, six) = (self.buttons[p], self.six_button[p]);
        let n = self.counted(self.count[p], self.until[p]);
        self.pad_lines(self.th[p], self.latency[p], b, six, n)
    }

    fn way_write(&mut self, i: usize, v: u8, mask: u8) {
        if mask & 0x40 != 0 {
            self.way_latency[i] = 0;
            let hi = v & 0x40 != 0;
            if hi && !self.way_th[i] {
                (self.way_count[i], self.way_until[i]) =
                    self.count_rise(self.way_count[i], self.way_until[i]);
            }
            self.way_th[i] = hi;
        } else {
            if !self.way_th[i] {
                self.way_latency[i] = self.now + 172;
            }
            self.way_th[i] = true;
        }
    }

    /// Team Player sequence: handshake, four pad IDs (6B), then RLDU/SACB/MXYZ per pad.
    fn team_read(&self, p: usize) -> u8 {
        let (state, n) = self.team[p];
        let tl = (state & 0x20) >> 1;
        tl | match n {
            0 => 0x03,
            1 => 0x0f,
            2 | 3 => 0,
            4..=7 => 1,
            _ if n < 20 => {
                let k = n as usize - 8;
                0x0f & !(self.tap_pads[p * 4 + k / 3] >> (k % 3 * 4)) as u8
            }
            _ => 0x0f,
        }
    }

    fn team_write(&mut self, p: usize, v: u8, mask: u8) {
        let (old, n) = &mut self.team[p];
        let state = (*old & !mask) | (v & mask);
        if state & 0x40 != 0 {
            *n = 0;
        } else if (*old ^ state) & 0x60 != 0 {
            *n = n.saturating_add(1);
        }
        *old = state;
    }

    fn pad_lines(&self, line: bool, latency: u32, b: u16, six: bool, n: u8) -> u8 {
        let th = line && self.now >= latency;
        let bit = |m: u16, s: u8| if b & m != 0 { 1u8 << s } else { 0 };
        let pressed = if th {
            let low = if six && n == 3 {
                bit(button::Z, 0) | bit(button::Y, 1) | bit(button::X, 2) | bit(button::MODE, 3)
            } else {
                bit(button::UP, 0)
                    | bit(button::DOWN, 1)
                    | bit(button::LEFT, 2)
                    | bit(button::RIGHT, 3)
            };
            low | bit(button::B, 4) | bit(button::C, 5)
        } else {
            let low = if six && n == 2 {
                0x0f
            } else if six && n == 3 {
                0
            } else {
                bit(button::UP, 0) | bit(button::DOWN, 1) | 0x0c
            };
            low | bit(button::A, 4) | bit(button::START, 5)
        };
        (!pressed & 0x3f) | if line { 0x40 } else { 0 }
    }

    pub fn set_mouse(&mut self, p: usize, on: bool) {
        self.mouse[p] = on;
        self.mice[p] = Mouse::RESET;
    }

    /// Mouse nibble sequence: id, sign bits, buttons, X and Y bytes; bit 4 is TL.
    fn mouse_read(&mut self, p: usize) -> u8 {
        let (x, y) = (self.mouse_xy[p].0 as i32, self.mouse_xy[p].1 as i32);
        let m = &mut self.mice[p];
        let data = match m.counter {
            1 => 0x0b,
            2 | 3 => 0x0f,
            4 => u8::from(x < 0) | u8::from(y < 0) << 1,
            5 => ((self.buttons[p] >> 4) & 15) as u8,
            6 => ((x >> 4) & 15) as u8,
            7 => (x & 15) as u8,
            8 => ((y >> 4) & 15) as u8,
            9 => (y & 15) as u8,
            _ => 0,
        };
        let tl = if m.wait > 0 {
            m.wait -= 1;
            !m.state & 0x20
        } else {
            m.state & 0x20
        };
        data | tl >> 1
    }

    fn mouse_write(&mut self, p: usize, v: u8, mask: u8) {
        let m = &mut self.mice[p];
        let data = (m.state & !mask) | (v & mask);
        if (m.state ^ data) & 0x20 != 0 {
            if (1..9).contains(&m.counter) {
                m.counter += 1;
            }
            m.wait = 2;
        }
        if (m.state ^ data) & 0x40 != 0 {
            m.counter = (m.state >> 6) & 1;
        }
        m.state = data;
    }

    pub fn version(&self) -> u8 {
        let disk = if self.scd { 0 } else { 0x20 };
        (self.export as u8) << 7 | (self.pal as u8) << 6 | disk | self.revision
    }

    /// Register index = (address >> 1) & 15.
    pub fn read(&mut self, reg: u32) -> u8 {
        match reg {
            0 => self.version(),
            1..=3 => {
                let p = reg as usize - 1;
                let c = self.ctrl[p];
                let input = match p {
                    0 if self.tap[0] == Tap::WayPlay && self.latch & 4 != 0 => 0x7c,
                    0 if self.tap[0] == Tap::WayPlay => {
                        let i = self.latch as usize & 3;
                        self.pad_lines(
                            self.way_th[i],
                            self.way_latency[i],
                            self.tap_pads[i],
                            true,
                            self.counted(self.way_count[i], self.way_until[i]),
                        )
                    }
                    1 if self.tap[1] == Tap::WayPlay => 0x7f,
                    1 if self.gun != Gun::None => self.gun_read(),
                    0 | 1 if self.tap[p] == Tap::TeamPlayer => self.team_read(p),
                    0 | 1 if self.activator[p] => self.activator_read(p),
                    0 | 1 if self.xe[p] => self.xe_read(p),
                    0 | 1 if self.mouse[p] => self.mouse_read(p),
                    0 | 1 if self.empty[p] => 0x7f,
                    0 | 1 => self.pad(p),
                    _ => 0x7f,
                };
                (self.data[p] & (c | 0x80)) | (input & !c & 0x7f)
            }
            4..=6 => self.ctrl[reg as usize - 4],
            7..=15 => self.serial[reg as usize - 7],
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u32, v: u8) {
        match reg {
            1..=3 => {
                let p = reg as usize - 1;
                self.data[p] = v;
                match p {
                    1 if self.gun == Gun::Justifiers => self.gun_state = v & self.ctrl[1],
                    0 | 1 if self.tap[p] != Tap::None => self.tap_write(p),
                    0 | 1 if self.activator[p] => self.activator_write(p),
                    0 | 1 if self.xe[p] => self.xe_write(p),
                    0 | 1 if self.mouse[p] => self.mouse_write(p, v, self.ctrl[p]),
                    0 | 1 => self.pad_rise(p),
                    _ => {}
                }
                if p < 2 {
                    self.th_update(p);
                }
            }
            7 | 10 | 13 => self.serial[reg as usize - 7] = v,
            9 | 12 | 15 => self.serial[reg as usize - 7] = v & 0xf8,
            4..=6 => {
                let p = reg as usize - 4;
                // GPGX only notifies the port device when the direction changes.
                if p < 2 && v == self.ctrl[p] {
                    return;
                }
                self.ctrl[p] = v;
                if p < 2 && self.plain_pad(p) {
                    self.pad_rise(p);
                }
                if p < 2 {
                    self.th_update(p);
                }
                if p == 1 && self.gun == Gun::Justifiers {
                    self.gun_state = self.data[1] & v;
                } else if p < 2 && self.tap[p] != Tap::None {
                    self.tap_write(p);
                } else if p < 2 && self.activator[p] {
                    self.activator_write(p);
                } else if p < 2 && self.xe[p] {
                    self.xe_write(p);
                } else if p < 2 && self.mouse[p] {
                    self.mouse_write(p, self.data[p], v);
                }
            }
            _ => {}
        }
    }

    fn tap_write(&mut self, p: usize) {
        let (v, mask) = (self.data[p], self.ctrl[p]);
        match self.tap[p] {
            Tap::TeamPlayer => self.team_write(p, v, mask),
            Tap::WayPlay if p == 0 => self.way_write(self.latch as usize & 3, v, mask),
            // Undriven lines float high; UP and DOWN both low latch TH/TR/TL.
            Tap::WayPlay if p == 1 && (v | !mask) & 3 == 0 => self.latch = (v >> 4) & 7,
            _ => {}
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.data);
        w.bytes(&self.ctrl);
        w.bytes(&self.count);
        w.bytes(&ticks_left(self.until));
        for m in self.mice {
            w.bytes(&[m.state, m.counter, m.wait]);
        }
        for (state, n) in self.team {
            w.bytes(&[state, n]);
        }
        w.bytes(&[self.latch]);
        w.bytes(&self.way_count);
        w.bytes(&[self.gun_state]);
        let [(s0, n0), (s1, n1)] = self.act;
        w.bytes(&[s0, n0, s1, n1]);
        for (s, c, l) in self.xe_state {
            w.bytes(&[s, c, l]);
        }
        for p in 0..2 {
            w.bool(self.th[p]);
            w.u32(self.latency[p]);
        }
        w.bytes(&self.serial);
        w.bytes(&ticks_left(self.way_until));
        for i in 0..4 {
            w.bool(self.way_th[i]);
            w.u32(self.way_latency[i]);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_legacy(r);
        self.way_until = read_ticks(r);
        for i in 0..4 {
            self.way_th[i] = r.bool();
            self.way_latency[i] = r.u32();
        }
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.data);
        r.bytes_into(&mut self.ctrl);
        r.bytes_into(&mut self.count);
        self.until = read_ticks(r);
        for m in &mut self.mice {
            let mut b = [0; 3];
            r.bytes_into(&mut b);
            [m.state, m.counter, m.wait] = b;
            m.counter = m.counter.min(9);
        }
        for t in &mut self.team {
            let mut b = [0; 2];
            r.bytes_into(&mut b);
            *t = (b[0], b[1]);
        }
        let mut b = [0; 1];
        r.bytes_into(&mut b);
        self.latch = b[0] & 7;
        r.bytes_into(&mut self.way_count);
        self.way_count = self.way_count.map(|n| n.min(4));
        r.bytes_into(&mut b);
        self.gun_state = b[0];
        let mut a = [0; 4];
        r.bytes_into(&mut a);
        self.act = [(a[0], a[1].min(4)), (a[2], a[3].min(4))];
        for x in &mut self.xe_state {
            let mut b = [0; 3];
            r.bytes_into(&mut b);
            *x = (b[0], b[1].min(11), b[2].min(3));
        }
        for p in 0..2 {
            self.th[p] = r.bool();
            self.latency[p] = r.u32();
        }
        r.bytes_into(&mut self.serial);
        self.way_until = [0; 4];
        self.way_th = [true; 4];
        self.way_latency = [0; 4];
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "gpgx-parity")]
    #[test]
    fn a_gpgx_pad_counts_line_ends_from_its_last_pulse() {
        let mut io = Io::new(true, false);
        (io.count, io.until) = ([1, 2], [2, 1]);
        (io.way_count, io.way_until) = ([3, 4, 1, 2], [1, 27, 255, 0]);
        io.line();
        assert_eq!((io.count, io.until), ([1, 0], [1, 0]));
        assert_eq!(
            (io.way_count, io.way_until),
            ([0, 4, 1, 0], [0, 26, 254, 0])
        );
        assert_eq!(io.count_rise(1, 1), (2, 27));
    }

    /// Two pads marked near the end of a frame keep the mark into the next,
    /// each for its own time, and a state keeps what is left to the clock.
    #[cfg(not(feature = "gpgx-parity"))]
    #[test]
    fn a_pads_time_runs_on_through_a_new_frame_and_a_state() {
        let frame = 262 * super::super::LINE_MCLK;
        let mut io = Io::new(true, false);
        for p in 0..2 {
            io.write(4 + p, 0x40);
            for (k, th) in [0, 0x40, 0, 0x40, 0].into_iter().enumerate() {
                io.now = frame - 5000 + p * 2000 + k as u32 * 500;
                io.write(1 + p, th);
            }
        }
        io.end_frame(frame);
        let mut w = StateWriter::new();
        io.save(&mut w);
        let mut copy = Io::new(true, false);
        copy.load(&mut StateReader::new(&w.buf));
        for p in 0..2 {
            let end = |io: &mut Io| {
                (0..frame).find(|&now| {
                    io.now = now;
                    io.read(1 + p) & 15 != 0
                })
            };
            let first_rise = 4500 - p * 2000;
            let time = end(&mut io).unwrap() + first_rise;
            assert!((92_720..=93_100).contains(&time), "pad {p}: {time}");
            assert_eq!(end(&mut copy), end(&mut io), "pad {p}");
        }
    }

    #[test]
    fn a_damaged_timeout_cannot_overflow() {
        let mut io = Io::new(true, false);
        let mut w = StateWriter::new();
        io.save(&mut w);
        // The 6-button timeouts follow the data, control and count bytes.
        let mut head = StateWriter::new();
        head.bytes(&io.data);
        head.bytes(&io.ctrl);
        head.bytes(&io.count);
        let at = head.buf.len() + 4; // past their length
        w.buf[at..at + 2].fill(255);
        let mut r = StateReader::new(&w.buf);
        io.load(&mut r);
        assert!(!r.bad && r.at_end());
        assert_eq!(io.until, [255 * PAD_TICK; 2]);
        io.line();
        io.end_frame(262 * super::super::LINE_MCLK);
        assert_eq!(io.count_rise(255, 0).0, if GPGX_PAD { 255 } else { 1 });
    }

    #[test]
    fn team_player_reports_ids_then_each_pad_in_nibbles() {
        let mut io = Io::new(true, false);
        io.set_tap(0, Tap::TeamPlayer);
        io.tap_pads[0] = button::UP | button::A | button::X;
        io.write(4, 0x60);
        io.write(1, 0x60);
        assert_eq!(io.read(1) & 0x1f, 0x13, "idle: TL = TR, 0011");
        let mut tr = 0x20;
        io.write(1, tr);
        let mut seq = vec![];
        for _ in 0..11 {
            let v = io.read(1);
            assert_eq!(v & 0x10, (tr & 0x20) >> 1, "TL follows TR");
            seq.push(v & 15);
            tr ^= 0x20;
            io.write(1, tr);
        }
        assert_eq!(seq, [15, 0, 0, 1, 1, 1, 1, 0x0e, 0x0b, 0x0b, 0x0f]);
    }

    #[test]
    fn an_empty_port_reads_every_input_line_high() {
        let mut io = Io::new(true, false);
        io.buttons[1] = button::A | button::LEFT;
        // TH output low: a pad answers with its ID (left and right low).
        io.write(5, 0x40);
        io.write(2, 0x00);
        assert_eq!(io.read(2), 0x23);
        io.empty[1] = true;
        assert_eq!(io.read(2), 0x3f, "no pad ID, no buttons");
        io.write(2, 0x80);
        assert_eq!(io.read(2), 0xbf, "bit 7 and outputs read the data register");
        io.write(5, 0x00);
        assert_eq!(io.read(2), 0xff, "TH input pulled up");
    }

    #[test]
    fn serial_registers_reset_and_mask_like_gpgx() {
        let mut io = Io::new(true, false);
        let regs: Vec<u8> = (7..=15).map(|r| io.read(r)).collect();
        assert_eq!(regs, [0xff, 0, 0, 0xff, 0, 0, 0xfb, 0, 0]);
        io.write(7, 0x5a);
        io.write(8, 0x12);
        io.write(9, 0xff);
        assert_eq!((io.read(7), io.read(8), io.read(9)), (0x5a, 0, 0xf8));
    }

    #[test]
    fn xe_1ap_cycles_with_latency() {
        let mut io = Io::new(true, false);
        io.set_xe(0, true);
        io.buttons[0] = 0x2200;
        io.xe_axes[0] = (0x12, 0x34, 0x56);
        io.write(4, 0x40);
        io.write(1, 0x40);
        io.write(1, 0x00);
        let seq: Vec<u8> = (0..9).map(|_| io.read(1) & 0x3f).collect();
        assert_eq!(seq, [0x27, 0x27, 0x07, 0x07, 0x37, 0x37, 0x17, 0x17, 0x21]);
    }

    #[test]
    fn activator_steps_sensor_nibbles_on_d0_edges() {
        let mut io = Io::new(true, false);
        io.set_activator(1, true);
        io.buttons[1] = 0x0201;
        io.write(2, 0x40);
        io.write(5, 0x41);
        let mut seq = vec![];
        for v in [0x40, 0x41, 0x40, 0x41, 0x40, 0x41] {
            io.write(2, v);
            seq.push(io.read(2) & 0x3e);
        }
        assert_eq!(seq, [0x04, 0x3a, 0x3c, 0x36, 0x3c, 0x3e]);
        io.write(2, 0x01);
        assert_eq!(io.read(2) & 0x3e, 0x06, "TH edge restarts with the ID");
    }

    #[test]
    fn menacer_and_justifier_button_lines() {
        let mut io = Io::new(true, false);
        io.set_gun(Gun::Menacer);
        io.gun_buttons[0] = button::A | button::START;
        assert_eq!(io.read(2) & 0x7f, 0x4a, "trigger D1, Start D3, TH high");
        io.set_gun(Gun::Justifiers);
        assert_eq!(io.read(2) & 0x7f, 0x30, "detection while TH is high");
        io.gun_buttons = [0, button::A];
        io.write(5, 0x60);
        io.write(2, 0x20);
        assert_eq!(
            (io.gun_index(), io.read(2) & 0x1f),
            (1, 0x12),
            "gun 2 trigger low"
        );
        io.write(2, 0x00);
        assert_eq!((io.gun_index(), io.read(2) & 0x1f), (0, 0x13));
    }

    #[test]
    fn four_way_play_selects_pad_through_port_b() {
        let mut io = Io::new(true, false);
        io.set_tap(1, Tap::WayPlay);
        assert_eq!(io.tap, [Tap::WayPlay; 2]);
        io.tap_pads[2] = button::START;
        io.write(4, 0x40);
        io.write(5, 0x7f);
        io.write(2, 0x7c);
        io.write(1, 0x40);
        assert_eq!(io.read(1) & 0x3f, 0x3c, "detection id");
        assert_eq!(io.read(2) & 0x7f, 0x7c);
        io.write(2, 0x2c);
        io.write(1, 0x00);
        assert_eq!(
            io.read(1) & 0x3f,
            0x13,
            "pad 3: Start low, TH-low LEFT/RIGHT read 0"
        );
        io.set_tap(0, Tap::None);
        assert_eq!(io.tap, [Tap::None; 2]);
    }

    #[test]
    fn mega_mouse_handshake_returns_id_buttons_and_motion() {
        let mut io = super::Io::new(true, false);
        io.set_mouse(0, true);
        io.mouse_xy[0] = (5, -3);
        io.buttons[0] = super::button::B;
        io.write(4, 0x60);
        io.write(1, 0x60);
        let mut nibbles = vec![];
        let mut tr = 0x20;
        io.write(1, tr); // TH low starts a read
        for i in 0..9 {
            let first = io.read(1);
            if i > 0 {
                assert_eq!(first & 0x10, (!tr & 0x20) >> 1, "TL busy right after TR");
            }
            io.read(1);
            let v = io.read(1);
            assert_eq!(v & 0x10, (tr & 0x20) >> 1, "TL acknowledges TR");
            nibbles.push(v & 15);
            tr ^= 0x20;
            io.write(1, tr);
        }
        assert_eq!(
            nibbles,
            [0x0b, 0x0f, 0x0f, 0x02, 0x01, 0x00, 0x05, 0x0f, 0x0d]
        );
        io.write(1, 0x60);
        io.write(1, 0x20);
        assert_eq!(io.read(1) & 15, 0x0b, "TH high resets the sequence");
    }

    use super::*;

    #[test]
    fn six_button_protocol() {
        let mut io = Io::new(true, false);
        io.write(1, 0x40);
        io.write(4, 0x40);
        io.buttons[0] = button::X | button::START | button::UP;
        let mut reads = Vec::new();
        for _ in 0..4 {
            io.write(1, 0x40);
            reads.push(io.read(1));
            io.write(1, 0x00);
            reads.push(io.read(1));
        }
        assert_eq!(reads[0] & 0x3f, 0x3e, "TH=1: UP pressed");
        assert_eq!(reads[1] & 0x3f, 0x12, "TH=0: START+UP");
        assert_eq!(reads[5] & 0x0f, 0, "third TH=0 identifies 6 buttons");
        assert_eq!(reads[6] & 0x0f, 0x0b, "fourth TH=1 returns X");
        assert_eq!(io.read(0), 0xa0);
    }

    /// The Joystick Test Program (PD, 1999) prints what it read "on a real
    /// Genesis": with 1492 cycles between the edges of TH, five pulses that
    /// repeat for all of its 19 rows.
    #[test]
    fn six_button_count_ends_a_time_after_its_first_pulse() {
        let mut io = Io::new(true, false);
        io.write(4, 0x40);
        io.write(1, 0x40);
        // TH is high for 100 lines first.
        let mut lines = 0;
        let mut row = |io: &mut Io, n: u32| -> Vec<u8> {
            (n * 10..n * 10 + 10)
                .map(|step| {
                    io.now = 100 * 3420 + step * 1492 * 7;
                    while lines < io.now / 3420 {
                        io.line();
                        lines += 1;
                    }
                    io.write(1, if step % 2 == 0 { 0x40 } else { 0 });
                    io.read(1)
                })
                .collect()
        };
        let console = [0x7f, 0x33, 0x7f, 0x33, 0x7f, 0x30, 0x7f, 0x3f, 0x7f, 0x33];
        let same = (0..19).filter(|&n| row(&mut io, n) == console).count();
        assert_eq!(same == 19, !cfg!(feature = "gpgx-parity"), "{same} rows");
    }

    /// Its second test holds TH low after the third fall, and counts how
    /// often a loop of 46 cycles still reads the pad's mark: between $110 and
    /// $120 times.
    #[test]
    fn six_button_mark_lasts_as_long_as_on_a_console() {
        for phase in (0..3420).step_by(171) {
            let mut io = Io::new(true, false);
            io.write(4, 0x40);
            let (mut time, mut line) = (phase, 0);
            let mut wait = |io: &mut Io, clocks: u32| {
                time += clocks;
                io.now = time;
                while line < time / 3420 {
                    io.line();
                    line += 1;
                }
            };
            // The edges come 62 and 70 cycles apart, the loop 36 after the
            // last. The memory refresh adds 2 cycles to every 128 of the loop.
            for (th, cycles) in [(0, 62), (0x40, 70), (0, 62), (0x40, 70), (0, 36)] {
                io.write(1, th);
                wait(&mut io, cycles * 7);
            }
            let mut loops = 0;
            while io.read(1) == 0x30 {
                loops += 1;
                wait(&mut io, 46 * 7 * 130 / 128);
            }
            let console = (0x110..=0x120).contains(&loops);
            assert!(console || cfg!(feature = "gpgx-parity"), "{loops:#x}");
        }
    }
}
