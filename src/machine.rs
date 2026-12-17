//! Frontend-neutral machine selection shared by the libretro core and the
//! threaded player: content loading by extension, per-frame stepping, memory
//! and RetroAchievements address translation.

use crate::genesis::{
    Genesis,
    io::{Tap, button},
    vdp::MAX_W,
};
use crate::scd::cd::{Disc, Image};
use crate::sms::{self, Console, Device, Model, Sms};
use std::path::Path;

/// libretro memory ids, also used by the player.
pub(crate) const SYSTEM_RAM: u32 = 2;
pub(crate) const SAVE_RAM: u32 = 0;

/// A CUE sheet and the files it names, opened beside it.
fn read_cue(path: &Path) -> Option<Disc> {
    let text = std::fs::read_to_string(path).ok()?;
    let dir = path.parent()?;
    Disc::cue(&text, |name| Image::open(&dir.join(name)))
}

pub(crate) fn is_cd_image(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, e)| matches!(e.to_ascii_lowercase().as_str(), "cue" | "iso"))
}

/// Resolve a single image, never another playlist.
pub(crate) fn read_disc(path: &Path) -> Option<Disc> {
    let ext = path.extension()?;
    if ext.eq_ignore_ascii_case("cue") {
        read_cue(path)
    } else if ext.eq_ignore_ascii_case("iso") {
        Disc::iso(Image::open(path)?)
    } else {
        None
    }
}

/// Most players a machine can take: two Team Players on a Genesis.
pub(crate) const USERS: usize = 8;

/// Multiplayer controller choices per port, for frontends without libretro's
/// device model.
#[cfg_attr(not(feature = "player"), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PortDevice {
    /// Standard pad; six buttons on Genesis when the header lists them.
    Pad,
    Pad3,
    /// Sega Team Player (Genesis, four pads per port).
    TeamPlayer,
    /// EA 4-Way Play (Genesis, uses both ports for four pads).
    WayPlay,
    /// Master System Master Tap (four pads per port).
    MasterTap,
}

#[cfg_attr(not(feature = "player"), allow(dead_code))]
impl PortDevice {
    const ALL: [Self; 5] = [
        Self::Pad,
        Self::Pad3,
        Self::TeamPlayer,
        Self::WayPlay,
        Self::MasterTap,
    ];

    /// Stable code (the player's `DEVICE_*` values).
    pub(crate) fn code(self) -> u8 {
        Self::ALL.iter().position(|&d| d == self).unwrap_or(0) as u8
    }

    pub(crate) fn from_code(code: u32) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }
}

pub(crate) enum Machine {
    Md(Box<Genesis>),
    Ms(Box<Sms>),
}

/// Console model and region a frontend forces (the libretro core options);
/// `None` keeps the choice made from the file name and header.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Setup {
    /// Console for Master System-family content. Mega Drive content always
    /// runs on a Mega Drive.
    pub(crate) console: Option<Console>,
    /// Japanese (`true`) or export (`false`) console.
    pub(crate) japan: Option<bool>,
    /// 50 Hz (`true`) or 60 Hz (`false`) video timing.
    pub(crate) pal: Option<bool>,
}

impl Machine {
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn load(rom: &[u8], path: Option<&str>) -> Option<Self> {
        Self::load_with(rom, path, Setup::default())
    }

    pub(crate) fn load_with(rom: &[u8], path: Option<&str>, setup: Setup) -> Option<Self> {
        let ext = path
            .and_then(|p| p.rsplit_once('.'))
            .map(|(_, e)| e.to_ascii_lowercase());
        let md_header =
            rom.get(0x100..0x104) == Some(b"SEGA") || rom.get(0x101..0x105) == Some(b"SEGA");
        let model = match ext.as_deref() {
            Some("sms") => Model::MasterSystem,
            Some("gg") => Model::GameGear,
            Some("sg" | "sc") => Model::Sg1000,
            None | Some("bin") if !md_header && setup.console.is_some() => {
                match setup.console.unwrap() {
                    Console::Sg1000 | Console::Sg1000II | Console::Sg1000IIRam => Model::Sg1000,
                    Console::GameGear | Console::GameGearSms => Model::GameGear,
                    _ => Model::MasterSystem,
                }
            }
            _ => {
                let g = Genesis::new(rom, None).ok()?;
                let auto = (g.hw.io.export, g.pal());
                let region = (
                    setup.japan.map_or(auto.0, |j| !j),
                    setup.pal.unwrap_or(auto.1),
                );
                let region = (region != auto).then_some(region);
                // A Mega-CD boot ROM (header type "BR") boots the console with
                // no disc and shows its menu, as in GPGX.
                let cart = &g.hw.cart.rom;
                if g.hw.pico.is_none() && cart.get(0x180..0x182) == Some(b"BR") {
                    let bios = &cart[..cart.len().min(0x2_0000)];
                    return Some(Self::Md(Box::new(Genesis::new_cd(bios, region).ok()?)));
                }
                let g = match region {
                    None => g,
                    Some(region) => Genesis::new(rom, Some(region)).ok()?,
                };
                return Some(Self::Md(Box::new(g)));
            }
        };
        let force = sms::Overrides {
            model: None,
            console: setup.console,
            japan: setup.japan,
            pal: setup.pal,
        };
        Sms::new_with(model, rom, force)
            .ok()
            .map(|m| Self::Ms(Box::new(m)))
    }

    /// Keep the frontend-visible RAM buffers of `old` (same sizes only) and
    /// its battery save, so pointers a frontend holds stay valid across a
    /// machine rebuilt for new options. Buffers whose size changed or vanished
    /// are parked in `retired` until unload/deinit so cached pointers cannot dangle.
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn adopt(&mut self, old: &mut Machine, retired: &mut Vec<Vec<u8>>) {
        for id in [SYSTEM_RAM, SAVE_RAM] {
            match (self.memory(id), old.memory(id)) {
                (Some(new), Some(prev)) if new.len() == prev.len() => {
                    if id == SYSTEM_RAM {
                        prev.copy_from_slice(new);
                    }
                    std::mem::swap(new, prev);
                }
                (_, Some(prev)) => retired.push(std::mem::take(prev)),
                _ => {}
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        match self {
            Self::Md(g) => g.reset(),
            Self::Ms(m) => m.reset(),
        }
    }

    /// Keep (`true`, the hardware) or lift the per-line sprite limits.
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn set_sprite_limit(&mut self, on: bool) {
        match self {
            Self::Md(g) => g.hw.vdp.sprite_limit = on,
            Self::Ms(m) => m.hw.vdp.sprite_limit = on,
        }
    }

    /// Draw the frames that follow (`true`), or only run them, for frames a
    /// frontend skips. A frame run without drawing leaves the machine exactly
    /// as a drawn one would; only the picture keeps the last drawn frame.
    pub(crate) fn set_draw(&mut self, draw: bool) {
        match self {
            Self::Md(g) => g.hw.vdp.skip_render = !draw,
            // A 3-D glasses game shows the previous picture on its left-lens
            // frames, so it draws every frame it runs (those frames
            // themselves are never drawn).
            Self::Ms(m) => m.hw.vdp.skip_render = !draw && !m.hw.glasses,
        }
    }

    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn pal(&self) -> bool {
        match self {
            Self::Md(g) => g.pal(),
            Self::Ms(m) => m.pal(),
        }
    }

    pub(crate) fn timing(&self) -> (f64, f64) {
        match self {
            Self::Md(g) => (g.fps(), g.sample_rate()),
            Self::Ms(m) => (m.fps(), m.sample_rate()),
        }
    }

    /// Visible frame: rows of `MAX_W` pixels starting at the returned slice.
    pub(crate) fn video(&self) -> (&[u32], usize, usize) {
        match self {
            Self::Md(g) => (&g.hw.vdp.frame, g.hw.vdp.width, g.hw.vdp.height),
            Self::Ms(m) => {
                let (x, y, w, h) = m.hw.vdp.view();
                (&m.hw.vdp.frame[y * MAX_W + x..], w, h)
            }
        }
    }

    /// Return a consumed frame's audio storage for the next frame. Audio
    /// leaves the machine while callbacks run or the player holds its queue.
    pub(crate) fn recycle_audio(&mut self, mut samples: Vec<i16>) {
        let audio = match self {
            Self::Md(g) => &mut g.audio,
            Self::Ms(m) => &mut m.audio,
        };
        if samples.capacity() > audio.capacity() {
            samples.clear();
            *audio = samples;
        }
    }

    /// `pointer` is the RetroPad pointer (X, Y, pressed), used as the Pico pen
    /// and the Terebi Oekaki tablet. Inline: its callers run it once a
    /// frame, and whether LLVM could inline it otherwise moved with code
    /// elsewhere in the crate.
    #[inline]
    pub(crate) fn run(&mut self, mut pads: [u16; 2], pointer: (i16, i16, bool)) -> Vec<i16> {
        match self {
            Self::Md(g) => {
                if let Some(p) = &mut g.hw.pico {
                    let scale = |v: i16, lo: i32, hi: i32| {
                        (lo + (v as i32 + 0x7fff) * (hi - lo) / 0xfffe) as u16
                    };
                    p.pen_x = scale(pointer.0, 0x3c, 0x17c);
                    p.pen_y = scale(pointer.1, 0x1fc, 0x2f7);
                    if pointer.2 {
                        pads[0] |= button::START;
                    }
                }
                g.hw.io.buttons = pads;
                g.run_frame();
                std::mem::take(&mut g.audio)
            }
            Self::Ms(m) => {
                if m.hw.tablet.is_some() {
                    let scale = |v: i16, n: i32| ((v as i32 + 0x7fff) * n / 0xfffe) as u8;
                    m.hw.analog[0] = (scale(pointer.0, 255), scale(pointer.1, 191));
                    if pointer.2 {
                        pads[0] |= button::B;
                    }
                }
                m.hw.buttons = pads;
                m.run_frame();
                std::mem::take(&mut m.audio)
            }
        }
    }

    /// Selects a pad or multitap; false if this system has no such device.
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn set_port_device(&mut self, port: usize, d: PortDevice) -> bool {
        if port > 1 {
            return false;
        }
        match self {
            Self::Md(g) if g.hw.pico.is_none() => {
                let tap = match d {
                    PortDevice::TeamPlayer => Tap::TeamPlayer,
                    PortDevice::WayPlay => Tap::WayPlay,
                    PortDevice::Pad | PortDevice::Pad3 => Tap::None,
                    PortDevice::MasterTap => return false,
                };
                let io = &mut g.hw.io;
                io.six_button[port] = d != PortDevice::Pad3 && io.six_default;
                if io.tap[port] != tap {
                    io.set_tap(port, tap);
                }
                true
            }
            Self::Ms(m) if m.hw.model != Model::GameGear => {
                let dev = match d {
                    PortDevice::Pad | PortDevice::Pad3 => Device::Pad,
                    PortDevice::MasterTap => Device::MasterTap,
                    _ => return false,
                };
                if m.hw.devices[port] != dev {
                    m.hw.set_device(port, dev);
                }
                true
            }
            _ => d == PortDevice::Pad,
        }
    }

    /// Current device per port, for netplay guests to mirror the host.
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn port_devices(&self) -> [PortDevice; 2] {
        std::array::from_fn(|p| match self {
            Self::Md(g) => match g.hw.io.tap[p] {
                Tap::TeamPlayer => PortDevice::TeamPlayer,
                Tap::WayPlay => PortDevice::WayPlay,
                Tap::None if g.hw.io.six_button[p] => PortDevice::Pad,
                Tap::None => PortDevice::Pad3,
            },
            Self::Ms(m) if m.hw.devices[p] == Device::MasterTap => PortDevice::MasterTap,
            Self::Ms(_) => PortDevice::Pad,
        })
    }

    /// Players the current port devices take (libretro user order).
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn user_count(&self) -> usize {
        (0..2)
            .map(|p| match self {
                Self::Md(g) => match g.hw.io.tap[p] {
                    Tap::None => 1,
                    Tap::TeamPlayer => 4,
                    Tap::WayPlay if p == 0 => 4,
                    Tap::WayPlay => 0,
                },
                Self::Ms(m) if m.hw.devices[p] == Device::MasterTap => 4,
                Self::Ms(_) => 1,
            })
            .sum()
    }

    /// Routes per-player pad masks to the ports and multitaps, in the same
    /// user order as the libretro core; returns the direct port pads.
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn route_users(&mut self, users: &[u16; USERS]) -> [u16; 2] {
        let mut slots = [0u16; USERS];
        let mut pads = [0u16; 2];
        let mut next = users.iter().copied();
        let mut take = || next.next().unwrap_or(0);
        match self {
            Self::Md(g) => {
                let io = &mut g.hw.io;
                for p in 0..2 {
                    match io.tap[p] {
                        Tap::None => pads[p] = take(),
                        Tap::TeamPlayer => slots[p * 4..p * 4 + 4].fill_with(&mut take),
                        Tap::WayPlay if p == 0 => slots[..4].fill_with(&mut take),
                        Tap::WayPlay => {}
                    }
                }
                io.tap_pads = slots;
            }
            Self::Ms(m) => {
                for p in 0..2 {
                    if m.hw.devices[p] == Device::MasterTap {
                        slots[p * 4..p * 4 + 4].fill_with(&mut take);
                    } else {
                        pads[p] = take();
                    }
                }
                m.hw.tap_pads = slots;
            }
        }
        pads
    }

    pub(crate) fn memory(&mut self, id: u32) -> Option<&mut Vec<u8>> {
        match (self, id) {
            (Self::Md(g), SYSTEM_RAM) => Some(&mut g.hw.ram),
            // A Mode 1 cartridge keeps its own battery RAM.
            (Self::Md(g), SAVE_RAM) => match &mut g.hw.scd {
                Some(s) if !(s.mode1 && g.hw.cart.has_sram) => Some(&mut s.hw.bram),
                _ if g.hw.cart.has_sram => Some(&mut g.hw.cart.sram),
                _ => None,
            },
            (Self::Ms(m), SYSTEM_RAM) => Some(&mut m.hw.ram),
            (Self::Ms(m), SAVE_RAM) if !m.hw.sram.is_empty() => Some(&mut m.hw.sram),
            _ => None,
        }
    }

    /// A fingerprint of the content as loaded, which netplay devices
    /// compare: the console, the cartridge ROM (or Sega CD boot ROM), and for
    /// Sega CD the boot ROM and a sample of the disc ([`Disc::fingerprint`]).
    /// A copier header or SMD interleaving does not change it. Never 0, which
    /// netplay reads as "do not check".
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn content_hash(&self) -> u64 {
        // FNV-1a: the same on every device and Rust release.
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut feed = |bytes: &[u8]| {
            for &b in bytes {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        };
        match self {
            Self::Md(g) => {
                feed(b"md");
                feed(&g.hw.cart.rom);
                if let Some(scd) = &g.hw.scd {
                    feed(&scd.hw.bios);
                    if let Some(disc) = &scd.hw.cd.disc {
                        disc.fingerprint(&mut feed);
                    }
                }
            }
            Self::Ms(m) => {
                feed(&[b'm', b's', m.hw.model as u8]);
                feed(m.rom());
            }
        }
        h.max(1)
    }

    pub(crate) fn save_state(&self) -> Vec<u8> {
        match self {
            Self::Md(g) => g.save_state(),
            Self::Ms(m) => m.save_state(),
        }
    }

    pub(crate) fn save_state_into(&self, out: &mut Vec<u8>) {
        match self {
            Self::Md(g) => g.save_state_into(out),
            Self::Ms(m) => m.save_state_into(out),
        }
    }

    pub(crate) fn load_state(&mut self, data: &[u8]) -> bool {
        match self {
            Self::Md(g) => g.load_state(data),
            Self::Ms(m) => m.load_state(data),
        }
    }

    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn load_state_padded(&mut self, data: &[u8]) -> bool {
        match self {
            Self::Md(g) => g.load_state_padded(data),
            Self::Ms(m) => m.load_state_padded(data),
        }
    }
}

/// Sega CD PRG-RAM and word RAM as GPGX exposes them to RetroAchievements:
/// 68000 byte order on a little-endian host (each 16-bit word byte-swapped).
#[cfg_attr(not(feature = "libretro"), allow(dead_code))]
pub(crate) struct CdMaps {
    pub(crate) prg: Vec<u8>,
    pub(crate) word: Vec<u8>,
}

#[cfg_attr(not(feature = "libretro"), allow(dead_code))]
impl CdMaps {
    pub(crate) fn refresh(&mut self, machine: &Machine) {
        let scd = match machine {
            Machine::Md(g) => g.hw.scd.as_ref(),
            _ => None,
        };
        if let Some(s) = scd {
            for (dst, src) in [(&mut self.prg, &s.hw.prg), (&mut self.word, &s.hw.word)] {
                let (src, _) = src.as_chunks::<2>();
                for (d, &[a, b]) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src) {
                    *d = [b, a];
                }
            }
        }
    }
}

#[cfg_attr(not(feature = "player"), allow(dead_code))]
impl Machine {
    /// Sega CD: read the CUE/ISO image at `path` and boot the user's BIOS for
    /// the disc region from `bios_dir` (GPGX file names).
    pub(crate) fn load_cd(path: &str, bios_dir: &Path) -> Option<Self> {
        Self::load_cd_with(path, bios_dir, Setup::default())
    }

    pub(crate) fn load_cd_with(path: &str, bios_dir: &Path, setup: Setup) -> Option<Self> {
        Self::boot_disc(Some(read_disc(Path::new(path))?), bios_dir, setup)
    }

    pub(crate) fn boot_disc(disc: Option<Disc>, bios_dir: &Path, setup: Setup) -> Option<Self> {
        let region = disc.as_ref().and_then(Disc::region);
        let names = match (setup.japan, setup.pal, region) {
            (Some(true), _, _) => ["bios_CD_J.bin", "bios_CD_U.bin", "bios_CD_E.bin"],
            (Some(false), Some(true), _) => ["bios_CD_E.bin", "bios_CD_U.bin", "bios_CD_J.bin"],
            (Some(false), Some(false), _) => ["bios_CD_U.bin", "bios_CD_E.bin", "bios_CD_J.bin"],
            (_, _, Some(b'E')) => ["bios_CD_E.bin", "bios_CD_U.bin", "bios_CD_J.bin"],
            (_, _, Some(b'J')) => ["bios_CD_J.bin", "bios_CD_U.bin", "bios_CD_E.bin"],
            _ => ["bios_CD_U.bin", "bios_CD_E.bin", "bios_CD_J.bin"],
        };
        let bios = names
            .iter()
            .find_map(|name| std::fs::read(bios_dir.join(name)).ok())?;
        let mut g = Genesis::new_cd(&bios, None).ok()?;
        let auto = (g.hw.io.export, g.pal());
        let region = (
            setup.japan.map_or(auto.0, |j| !j),
            setup.pal.unwrap_or(auto.1),
        );
        if region != auto {
            g = Genesis::new_cd(&bios, Some(region)).ok()?;
        }
        if let Some(d) = &disc {
            let mut header = [0; 0x200];
            d.read(0, &mut header);
            g.hw.io.read_gun_profile(&header);
        }
        g.hw.scd.as_mut()?.insert(disc);
        Some(Self::Md(Box::new(g)))
    }

    /// Mode 1, as GPGX's "auto" add-on setting: a Mega Drive cartridge gets
    /// the Mega-CD when a CUE sheet with its name sits beside it (MSU-MD
    /// hacks play its CD-DA tracks), or when its header asks for the unit
    /// ('C' among its devices, or "FLUX" in its name; `<name>.iso` is then
    /// its disc if present). The boot ROM is the console region's from
    /// `bios_dir`, else another region's (GPGX runs the cartridge alone);
    /// without one, or for a MegaSD sheet (`REM LOOP`), the cartridge does.
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn attach_cd(&mut self, path: Option<&str>, bios_dir: &Path) {
        let Self::Md(g) = self else {
            return;
        };
        let rom = &g.hw.cart.rom;
        if g.hw.scd.is_some() || rom.len() > 0x80_0000 {
            return;
        }
        let field = |r: std::ops::Range<usize>| rom.get(r).unwrap_or_default();
        let wants = field(0x190..0x19e).contains(&b'C')
            || field(0x120..0x150).windows(4).any(|w| w == b"FLUX");
        let path = path.map(Path::new);
        let cue = path.map(|p| p.with_extension("cue")).filter(|cue| {
            std::fs::read_to_string(cue).is_ok_and(|t| {
                !t.to_ascii_uppercase().contains("REM LOOP")
                    && !t.to_ascii_uppercase().contains("REM NOLOOP")
            })
        });
        let disc = cue.as_deref().and_then(read_cue);
        if disc.is_none() && !wants {
            return;
        }
        let disc = disc.or_else(|| Disc::iso(Image::open(&path?.with_extension("iso"))?));
        let names = match (g.hw.io.export, g.pal()) {
            (false, _) => ["bios_CD_J.bin", "bios_CD_U.bin", "bios_CD_E.bin"],
            (true, true) => ["bios_CD_E.bin", "bios_CD_U.bin", "bios_CD_J.bin"],
            (true, false) => ["bios_CD_U.bin", "bios_CD_E.bin", "bios_CD_J.bin"],
        };
        if let Some(bios) = names
            .iter()
            .find_map(|n| std::fs::read(bios_dir.join(n)).ok())
        {
            let _ = g.attach_cd(&bios[..bios.len().min(0x2_0000)], disc);
        }
    }

    /// rcheevos console id (`rc_consoles.h`).
    pub(crate) fn console_id(&self) -> u32 {
        match self {
            // A Mode 1 cartridge is a Mega Drive game.
            Self::Md(g) if g.hw.scd.as_ref().is_some_and(|s| !s.mode1) => 9,
            Self::Md(g) if g.hw.pico.is_some() => 68,
            Self::Md(_) => 1,
            Self::Ms(m) => match m.hw.model {
                Model::MasterSystem => 11,
                Model::GameGear => 15,
                Model::Sg1000 => 33,
            },
        }
    }

    /// Read `buf.len()` bytes at RetroAchievements address `addr`, using the
    /// rcheevos memory regions and GPGX byte order. Returns bytes read before
    /// the first unmapped address.
    pub(crate) fn ra_read(&self, addr: u32, buf: &mut [u8]) -> usize {
        for (i, out) in buf.iter_mut().enumerate() {
            match self.ra_byte(addr.wrapping_add(i as u32) as usize) {
                Some(v) => *out = v,
                None => return i,
            }
        }
        buf.len()
    }

    fn ra_byte(&self, a: usize) -> Option<u8> {
        match self {
            Self::Md(g) => {
                if a < 0x1_0000 {
                    return g.hw.ram.get(a).copied();
                }
                if let Some(s) = g.hw.scd.as_ref().filter(|s| !s.mode1) {
                    // PRG-RAM (512 KiB) and 2M word RAM (256 KiB) in 68000 byte order.
                    return match a {
                        0x1_0000..0x9_0000 => s.hw.prg.get((a - 0x1_0000) ^ 1).copied(),
                        0x9_0000..0xd_0000 => s.hw.word.get((a - 0x9_0000) ^ 1).copied(),
                        _ => None,
                    };
                }
                let c = &g.hw.cart;
                (c.has_sram && a < 0x2_0000)
                    .then(|| c.sram.get(a - 0x1_0000).copied())
                    .flatten()
            }
            Self::Ms(m) => {
                let ram = &m.hw.ram;
                match (m.hw.model, a) {
                    (_, a) if a < ram.len() => Some(ram[a]),
                    (Model::Sg1000, _) => None,
                    (_, 0x2000..0xa000) => m.hw.sram.get(a - 0x2000).copied(),
                    _ => None,
                }
            }
        }
    }
}
