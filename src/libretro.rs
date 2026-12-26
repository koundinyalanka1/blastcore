//! libretro core for the Mega Drive/Genesis, Sega CD, Pico, Master System,
//! Game Gear and SG-1000.
//!
//! Video is XRGB8888 (RGB565, then 0RGB1555, if the frontend refuses it) and
//! audio is the console's mix at its native rate. Mega Drive pads use the
//! Genesis Plus GX RetroPad layout (Y/B/A = A/B/C, L/X/R = X/Y/Z, Select =
//! Mode). Save states are the machine's own. Memory for RetroAchievements
//! follows Genesis Plus GX: on a Mega Drive, `SYSTEM_RAM` is the 64 KiB work RAM
//! with each 16-bit word stored little-endian and `SAVE_RAM` is the cartridge
//! RAM, which rcheevos maps to RA addresses `$000000` and `$010000`; only a
//! Sega CD also publishes memory maps, for its PRG and word RAM (`cd_maps`).
//!
//! # Frontend safety/lifetime contract
//! All calls and raw memory accesses must be serialized on the frontend core
//! thread. Callbacks may reenter queries; mutating lifecycle reentry (including
//! callback setters) is ignored. No callback runs with the state mutex held.
//! Callback pointers must remain callable until replaced or deinit returns and
//! must not unwind/longjmp across Rust. Non-null foreign pointers must be valid
//! for their declared C object/buffer. Memory pointers expire on unload, load,
//! init or deinit. Video/audio buffers are read-only and callback-scoped.

mod abi;
mod disk;
mod ntsc;
mod options;
#[cfg(test)]
mod tests;

use self::abi::*;
use self::options::{Aspect, Frameskip, Settings};
use crate::cheats::Cheats;
use crate::genesis::io::{Gun, Tap};
use crate::genesis::{io::button, vdp::MAX_W};
#[cfg(test)]
use crate::machine::SAVE_RAM;
use crate::machine::{CdMaps, Machine, SYSTEM_RAM, USERS, is_cd_image};
use crate::sms::{Device, Model};
use std::{
    ffi::{c_char, c_int, c_uint, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

pub const MAX_ROM_BYTES: usize = 0xa0_0000;
const NTSC_FPS: f64 = 53_693_175.0 / (3420.0 * 262.0);
const NTSC_RATE: f64 = 53_693_175.0 / 1008.0;

/// RetroPad id -> Genesis button.
const PAD_MAP: [(c_uint, u16); 12] = [
    (4, button::UP),
    (5, button::DOWN),
    (6, button::LEFT),
    (7, button::RIGHT),
    (1, button::A),
    (0, button::B),
    (8, button::C),
    (3, button::START),
    (10, button::X),
    (9, button::Y),
    (11, button::Z),
    (2, button::MODE),
];

#[derive(Clone, Copy, Default)]
struct Callbacks {
    environment: Option<Environment>,
    video: Option<Video>,
    audio: Option<Audio>,
    audio_batch: Option<AudioBatch>,
    input_poll: Option<InputPoll>,
    input_state: Option<InputState>,
    input_bitmasks: bool,
}

struct Session {
    machine: Machine,
    halted: bool,
    state_size: usize,
    /// Only allocate on the first save, then reuse for rewind snapshots.
    state_scratch: Vec<u8>,
    cd: Option<Box<CdMaps>>,
    disks: Option<disk::List>,
    /// Cartridge bytes and path, to rebuild the machine when the model or
    /// region option changes (empty for Sega CD).
    rom: Vec<u8>,
    path: Option<String>,
    /// Frontend system directory captured when loading Sega CD, for option rebuilds.
    sys_dir: Option<std::path::PathBuf>,
    /// Previous RAM buffers whose size changed during an option rebuild, kept
    /// alive until unload/deinit so frontend-cached memory pointers stay valid.
    retired_mem: Vec<Vec<u8>>,
    settings: Settings,
    /// Previous output frame (packed rows), for the LCD ghosting filter.
    lcd: Vec<u32>,
    /// Combined even/odd fields (packed rows of `interlace_size.0`) for
    /// Mega Drive double-field output. Empty when inactive or invalidated.
    interlace: Vec<u32>,
    /// Single-field `(width, height)` currently held in `interlace`.
    interlace_size: (usize, usize),
    /// Highest `max_height` already advertised through `retro_get_system_av_info`
    /// or `SET_SYSTEM_AV_INFO` for this session.
    max_height: c_uint,
    /// Reusable packed XRGB8888 scratch buffer for NTSC output and crosshairs.
    packed: Vec<u32>,
    /// Output pixels when converting to RGB565 / 0RGB1555.
    video: Vec<u8>,
    /// Only present during plain RGB565 output. Never included in a save state.
    direct: Vec<u16>,
    /// Frames skipped in a row by frameskip.
    skipped: u16,
    /// Minimum audio latency to report from the next `retro_run`.
    latency: Option<c_uint>,
    /// Geometry last reported: width, height, aspect ratio.
    geometry: (usize, usize, f32),
    cheats: Cheats,
}

/// Publish the GPGX Sega CD memory map (rcheevos maps its virtual
/// `$010000` PRG-RAM and `$090000` word RAM through these descriptors).
fn cd_maps(callback: Option<Environment>, machine: &mut Machine) -> Option<Box<CdMaps>> {
    let Machine::Md(g) = machine else {
        return None;
    };
    let s = g.hw.scd.as_ref()?;
    let mut maps = Box::new(CdMaps {
        prg: vec![0; s.hw.prg.len()],
        word: vec![0; s.hw.word.len()],
    });
    maps.refresh(machine);
    let ram = machine.memory(SYSTEM_RAM)?;
    let desc =
        |ptr: *mut u8, start: usize, len: usize, name: &'static std::ffi::CStr| MemoryDescriptor {
            flags: MEMDESC_SYSTEM_RAM,
            ptr: ptr.cast(),
            offset: 0,
            start,
            select: 0,
            disconnect: 0,
            len,
            addrspace: name.as_ptr(),
        };
    let descs = [
        desc(
            ram.as_mut_ptr(),
            0xff_0000,
            0x1_0000.min(ram.len()),
            c"68KRAM",
        ),
        desc(
            maps.prg.as_mut_ptr(),
            1 << 31 | 0x2_0000,
            maps.prg.len(),
            c"PRGRAM",
        ),
        desc(
            maps.word.as_mut_ptr(),
            0x20_0000,
            maps.word.len(),
            c"WORDRAM",
        ),
    ];
    let mut map = MemoryMap {
        descriptors: descs.as_ptr(),
        num_descriptors: descs.len() as c_uint,
    };
    environment(callback, SET_MEMORY_MAPS, &mut map);
    Some(maps)
}

#[derive(Default)]
struct Core {
    callbacks: Callbacks,
    legacy_options: Option<options::LegacyOptions>,
    initialized: bool,
    initial_disk: Option<(u32, String)>,
    format: c_int,
    session: Option<Session>,
    /// Devices the frontend chose per port, applied again to a rebuilt machine.
    ports: [Option<c_uint>; 2],
}

/// Frontend audio buffer state from `SET_AUDIO_BUFFER_STATUS_CALLBACK`:
/// active, occupancy in percent and underrun-likely flag.
static AUDIO_ACTIVE: AtomicBool = AtomicBool::new(false);
static AUDIO_OCCUPANCY: AtomicU32 = AtomicU32::new(0);
static AUDIO_UNDERRUN: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn audio_buffer_status(active: bool, occupancy: c_uint, underrun: bool) {
    AUDIO_ACTIVE.store(active, Ordering::Relaxed);
    AUDIO_OCCUPANCY.store(occupancy, Ordering::Relaxed);
    AUDIO_UNDERRUN.store(underrun, Ordering::Relaxed);
}

/// Longest run of skipped frames before one is drawn regardless (as GPGX).
const FRAMESKIP_MAX: u16 = 60;

/// Register or drop the audio buffer callback for `frameskip` and return the
/// minimum audio latency to request: six frames rounded up to 32 ms, as GPGX.
fn frameskip_init(callback: Option<Environment>, frameskip: Frameskip, fps: f64) -> c_uint {
    AUDIO_ACTIVE.store(false, Ordering::Relaxed);
    AUDIO_OCCUPANCY.store(0, Ordering::Relaxed);
    AUDIO_UNDERRUN.store(false, Ordering::Relaxed);
    if frameskip == Frameskip::Disabled {
        if let Some(env) = callback {
            // SAFETY: a null callback struct pointer turns reporting off.
            unsafe { env(SET_AUDIO_BUFFER_STATUS_CALLBACK, ptr::null_mut()) };
        }
        return 0;
    }
    let mut status = AudioBufferStatusCallback {
        callback: Some(audio_buffer_status),
    };
    if !environment(callback, SET_AUDIO_BUFFER_STATUS_CALLBACK, &mut status) {
        return 0;
    }
    let ms = (6000.0 / fps.max(1.0)).round() as c_uint;
    (ms + 0x1f) & !0x1f
}

/// Visible picture for the options: rows of `MAX_W` pixels from the returned
/// slice, its size, and the frame width that decides the dot clock.
fn picture<'a>(machine: &'a Machine, s: &Settings) -> (&'a [u32], usize, usize, usize) {
    match machine {
        Machine::Md(_) => {
            let (frame, w, h) = machine.video();
            (frame, w, h, w)
        }
        Machine::Ms(m) => {
            let vdp = &m.hw.vdp;
            let (x, y, w, h, full) = sms_view(m, s);
            (&vdp.frame[y * MAX_W + x..], w, h, full)
        }
    }
}

/// Visible rectangle in VDP coordinates, plus the uncropped width for the dot clock.
fn sms_view(m: &crate::sms::Sms, s: &Settings) -> (usize, usize, usize, usize, usize) {
    let vdp = &m.hw.vdp;
    let (mut x, mut y, mut w, mut h) = vdp.view();
    if m.hw.model == Model::GameGear && s.gg_extra {
        (x, y, w, h) = (0, 0, 256, y * 2 + h);
    }
    let full = w;
    if s.left_border > 0 && m.hw.model == Model::MasterSystem && vdp.regs[0] & 0x20 != 0 {
        x += 8;
        w -= 8 * s.left_border as usize;
    }
    (x, y, w, h, full)
}

/// Display aspect ratio as GPGX computes it: the region's pixel aspect from
/// the video sample rate against the dot clock, 6:5 pixels for the Game Gear.
fn aspect(machine: &Machine, s: &Settings, w: usize, h: usize, full: usize) -> f32 {
    let (w, h) = (w as f64, h as f64);
    let pal = machine.pal();
    let small_gg =
        matches!(machine, Machine::Ms(m) if m.hw.model == Model::GameGear) && !s.gg_extra;
    let rate = match s.aspect {
        Aspect::Auto if small_gg => return (1.2 * w / h) as f32,
        Aspect::FourThree => return 4.0 / 3.0,
        Aspect::Uncorrected => return (w / h) as f32,
        Aspect::NtscPar => 135_000_000.0 / 11.0,
        Aspect::PalPar => 14_750_000.0,
        Aspect::Auto if pal => 14_750_000.0,
        Aspect::Auto => 135_000_000.0 / 11.0,
    };
    let clock = if pal { 53_203_424.0 } else { 53_693_175.0 };
    let dot = clock / if full == 320 { 8.0 } else { 10.0 };
    (rate / dot * w / (h * 2.0)) as f32
}

/// Field parity (`false` even, `true` odd) when double-field interlaced
/// output is active for the current frame.
fn double_field_odd(machine: &Machine, s: &Settings) -> Option<bool> {
    match machine {
        Machine::Md(g) if s.double_field && g.hw.vdp.interlaced() => Some(g.hw.vdp.odd_field()),
        _ => None,
    }
}

fn max_height_for(machine: &Machine, s: &Settings) -> c_uint {
    if matches!(machine, Machine::Md(_)) && s.double_field {
        480
    } else {
        240
    }
}

/// Combine successive interlaced fields into a packed `w x (h * 2)` buffer:
/// even fields update rows `2*y`, odd fields update rows `2*y + 1`. On the
/// first frame after entering interlace (or after a resize, reset, state load
/// or option toggle), seed both rows from the current field so the missing
/// opposite field is never black or stale.
fn weave(
    frame: &[u32],
    w: usize,
    h: usize,
    odd: bool,
    buf: &mut Vec<u32>,
    size: &mut (usize, usize),
) {
    let needed = w * h * 2;
    if buf.len() != needed || *size != (w, h) {
        buf.resize(needed, 0);
        *size = (w, h);
        for y in 0..h {
            let src = &frame[y * MAX_W..y * MAX_W + w];
            let even = y * 2 * w;
            buf[even..even + w].copy_from_slice(src);
            buf[even + w..even + 2 * w].copy_from_slice(src);
        }
        return;
    }
    let offset = usize::from(odd);
    for y in 0..h {
        let src = &frame[y * MAX_W..y * MAX_W + w];
        let dst = (y * 2 + offset) * w;
        buf[dst..dst + w].copy_from_slice(src);
    }
}

fn pack_frame_into(frame: &[u32], stride: usize, w: usize, h: usize, out: &mut Vec<u32>) {
    out.clear();
    out.reserve(w * h);
    for row in frame.chunks(stride).take(h) {
        out.extend_from_slice(&row[..w]);
    }
}

/// GPGX's LCD ghosting: a channel getting darker keeps 80% of the difference
/// from the previous output. Updates `prev` in place to avoid per-frame
/// allocations and extra copies.
fn ghost_into(frame: &[u32], stride: usize, w: usize, h: usize, prev: &mut Vec<u32>) {
    if prev.len() != w * h {
        pack_frame_into(frame, stride, w, h, prev);
        return;
    }
    for (src_row, dst_row) in frame.chunks(stride).take(h).zip(prev.chunks_exact_mut(w)) {
        for (dst, &new_px) in dst_row.iter_mut().zip(&src_row[..w]) {
            let old_px = *dst;
            let mut v = 0;
            for shift in [16, 8, 0] {
                let (new, old) = ((new_px >> shift) & 0xff, (old_px >> shift) & 0xff);
                let c = if old > new {
                    new + ((204 * (old - new)) >> 8)
                } else {
                    new
                };
                v |= c << shift;
            }
            *dst = v;
        }
    }
}

static CORE: OnceLock<Mutex<Core>> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);

fn core() -> MutexGuard<'static, Core> {
    CORE.get_or_init(|| Mutex::new(Core::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// All ABI entry points use this boundary.
fn boundary<T: Default>(f: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(_) => {
            // Do not continue a possibly partially executed machine after a panic.
            if let Some(session) = core().session.as_mut() {
                session.halted = true;
            }
            T::default()
        }
    }
}

struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

fn lifecycle<T: Default>(f: impl FnOnce() -> T) -> T {
    if BUSY
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return T::default();
    }
    let _busy = Busy;
    f()
}

fn environment<T>(callback: Option<Environment>, command: c_uint, data: &mut T) -> bool {
    callback.is_some_and(|callback| {
        // SAFETY: registered frontend function; data has the C layout appropriate
        // to command at every call site and lives until the callback returns.
        unsafe { callback(command, ptr::from_mut(data).cast()) }
    })
}

/// Port devices: 6-button pad (default), 3-button pad, Mega Mouse, multitaps, light guns.
fn controller_info(callback: Option<Environment>, sms: bool) {
    let sms_types = [
        ControllerDescription {
            desc: c"Control Pad".as_ptr(),
            id: DEVICE_JOYPAD,
        },
        ControllerDescription {
            desc: c"Paddle Control".as_ptr(),
            id: DEVICE_PADDLE,
        },
        ControllerDescription {
            desc: c"Sports Pad".as_ptr(),
            id: DEVICE_SPORTSPAD,
        },
        ControllerDescription {
            desc: c"Light Phaser".as_ptr(),
            id: DEVICE_PHASER,
        },
        ControllerDescription {
            desc: c"Graphic Board".as_ptr(),
            id: DEVICE_GRAPHIC_BOARD,
        },
        ControllerDescription {
            desc: c"Master Tap".as_ptr(),
            id: DEVICE_MASTER_TAP,
        },
    ];
    if sms {
        let port = || ControllerInfo {
            types: sms_types.as_ptr(),
            num_types: sms_types.len() as c_uint,
        };
        let mut info = [
            port(),
            port(),
            ControllerInfo {
                types: ptr::null(),
                num_types: 0,
            },
        ];
        environment(callback, SET_CONTROLLER_INFO, &mut info);
        return;
    }
    let types = [
        ControllerDescription {
            desc: c"Pad (Auto)".as_ptr(),
            id: DEVICE_JOYPAD,
        },
        ControllerDescription {
            desc: c"3-Button Pad".as_ptr(),
            id: DEVICE_PAD3,
        },
        ControllerDescription {
            desc: c"6-Button Pad".as_ptr(),
            id: DEVICE_PAD6,
        },
        ControllerDescription {
            desc: c"Mega Mouse".as_ptr(),
            id: DEVICE_MEGA_MOUSE,
        },
        ControllerDescription {
            desc: c"Team Player".as_ptr(),
            id: DEVICE_TEAM_PLAYER,
        },
        ControllerDescription {
            desc: c"EA 4-Way Play".as_ptr(),
            id: DEVICE_WAYPLAY,
        },
        ControllerDescription {
            desc: c"Sega Activator".as_ptr(),
            id: DEVICE_ACTIVATOR,
        },
        ControllerDescription {
            desc: c"XE-1AP".as_ptr(),
            id: DEVICE_XE_1AP,
        },
        ControllerDescription {
            desc: c"Menacer".as_ptr(),
            id: DEVICE_MENACER,
        },
        ControllerDescription {
            desc: c"Justifiers".as_ptr(),
            id: DEVICE_JUSTIFIERS,
        },
    ];
    // Light guns plug into port B only.
    let port = |n: usize| ControllerInfo {
        types: types.as_ptr(),
        num_types: n as c_uint,
    };
    let mut info = [
        port(types.len() - 2),
        port(types.len()),
        ControllerInfo {
            types: ptr::null(),
            num_types: 0,
        },
    ];
    environment(callback, SET_CONTROLLER_INFO, &mut info);
}

fn input_descriptors(callback: Option<Environment>) {
    const NAMES: [&std::ffi::CStr; 12] = [
        c"Up", c"Down", c"Left", c"Right", c"A", c"B", c"C", c"Start", c"X", c"Y", c"Z", c"Mode",
    ];
    let mut list = Vec::with_capacity(25);
    for port in 0..2 {
        for (&(id, _), name) in PAD_MAP.iter().zip(NAMES) {
            list.push(InputDescriptor {
                port,
                device: DEVICE_JOYPAD,
                index: 0,
                id,
                description: name.as_ptr(),
            });
        }
    }
    list.push(InputDescriptor {
        port: 0,
        device: 0,
        index: 0,
        id: 0,
        description: ptr::null(),
    });
    if let Some(cb) = callback {
        // SAFETY: the array is null-terminated and outlives the callback.
        unsafe { cb(SET_INPUT_DESCRIPTORS, list.as_mut_ptr().cast()) };
    }
}

macro_rules! setter {
    ($name:ident, $field:ident, $ty:ty) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(callback: Option<$ty>) {
            boundary(|| {
                lifecycle(|| {
                    core().callbacks.$field = callback;
                })
            });
        }
    };
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_environment(callback: Option<Environment>) {
    boundary(|| {
        lifecycle(|| {
            // SAFETY: GET_INPUT_BITMASKS ignores its data pointer. No lock
            // is held across the frontend callback.
            let masks =
                callback.is_some_and(|cb| unsafe { cb(GET_INPUT_BITMASKS, ptr::null_mut()) });
            {
                let mut c = core();
                c.callbacks.environment = callback;
                c.callbacks.input_bitmasks = masks;
            }
            environment(callback, SET_SUPPORT_NO_GAME, &mut false);
            environment(callback, SET_SUPPORT_ACHIEVEMENTS, &mut true);
            // Discs stream from their paths. Cartridges are copied in
            // retro_load_game, so the frontend can release its copy then.
            let mut content = [
                ContentInfoOverride {
                    extensions: c"cue|iso|m3u".as_ptr(),
                    need_fullpath: true,
                    persistent_data: false,
                },
                ContentInfoOverride {
                    extensions: c"bin|md|gen|smd|sms|gg|sg|sc".as_ptr(),
                    need_fullpath: false,
                    persistent_data: false,
                },
                ContentInfoOverride {
                    extensions: ptr::null(),
                    need_fullpath: false,
                    persistent_data: false,
                },
            ];
            environment(callback, SET_CONTENT_INFO_OVERRIDE, &mut content);
            let legacy = options::declare(callback);
            core().legacy_options = legacy;
        })
    });
}

setter!(retro_set_video_refresh, video, Video);
setter!(retro_set_audio_sample, audio, Audio);
setter!(retro_set_audio_sample_batch, audio_batch, AudioBatch);
setter!(retro_set_input_poll, input_poll, InputPoll);
setter!(retro_set_input_state, input_state, InputState);

#[unsafe(no_mangle)]
pub extern "C" fn retro_init() {
    boundary(|| {
        lifecycle(|| {
            let cb = {
                let mut c = core();
                c.session = None;
                c.initial_disk = None;
                c.initialized = true;
                c.callbacks.environment
            };
            disk::register(cb);
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_deinit() {
    boundary(|| {
        lifecycle(|| {
            *core() = Core::default();
            AUDIO_ACTIVE.store(false, Ordering::Relaxed);
            AUDIO_OCCUPANCY.store(0, Ordering::Relaxed);
            AUDIO_UNDERRUN.store(false, Ordering::Relaxed);
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_api_version() -> c_uint {
    boundary(|| 1)
}

/// `library_version`: the crate version, followed by the revision a build
/// system passes as `GIT_VERSION` (see `scripts/build-libretro.sh`).
fn library_version() -> *const c_char {
    const BASE: &[u8] = env!("CARGO_PKG_VERSION").as_bytes();
    const REV: &[u8] = match option_env!("BLASTCORE_GIT_VERSION") {
        Some(rev) => rev.as_bytes(),
        None => &[],
    };
    // Libretro may query this before init. Store the terminated string
    // in the library itself, independent of the lifetime of any session.
    static VERSION: [u8; BASE.len() + REV.len() + 2] = {
        let mut bytes = [0; BASE.len() + REV.len() + 2];
        let (base, suffix) = bytes.split_at_mut(BASE.len());
        base.copy_from_slice(BASE);
        if !REV.is_empty() {
            let (text, _) = suffix.split_at_mut(1 + REV.len());
            let (separator, revision) = text.split_at_mut(1);
            separator[0] = b' ';
            revision.copy_from_slice(REV);
        }
        bytes
    };
    VERSION.as_ptr().cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_info(info: *mut SystemInfo) {
    boundary(|| {
        if !info.is_null() {
            // SAFETY: frontend supplies a writable, aligned SystemInfo.
            unsafe {
                info.write(SystemInfo {
                    library_name: c"Blastcore".as_ptr(),
                    library_version: library_version(),
                    valid_extensions: c"bin|md|gen|smd|sms|gg|sg|sc|cue|iso|m3u".as_ptr(),
                    need_fullpath: false,
                    block_extract: false,
                })
            };
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_av_info(info: *mut AvInfo) {
    boundary(|| {
        if !info.is_null() {
            // SAFETY: frontend supplies a writable, aligned AvInfo.
            unsafe { info.write(av_info()) };
        }
    });
}

fn av_info() -> AvInfo {
    let (fps, rate, w, h, max_h, ratio) =
        core()
            .session
            .as_ref()
            .map_or((NTSC_FPS, NTSC_RATE, 320, 224, 240, 0.0), |s| {
                let (fps, rate) = s.machine.timing();
                let (_, w, h, full) = picture(&s.machine, &s.settings);
                let ratio = aspect(&s.machine, &s.settings, w, h, full);
                let output_h = if double_field_odd(&s.machine, &s.settings).is_some() {
                    h * 2
                } else {
                    h
                };
                (
                    fps,
                    rate,
                    s.settings.ntsc.width(w, full) as c_uint,
                    output_h as c_uint,
                    max_height_for(&s.machine, &s.settings),
                    ratio,
                )
            });
    AvInfo {
        geometry: Geometry {
            base_width: w,
            base_height: h,
            max_width: 640,
            max_height: max_h,
            aspect_ratio: ratio,
        },
        timing: Timing {
            fps,
            sample_rate: rate,
        },
    }
}

fn select_title_gun(machine: &mut Machine) {
    if let Machine::Md(g) = machine
        && let Some((gun, _)) = g.hw.io.gun_profile
    {
        g.hw.io.set_gun(gun);
    }
}

/// Apply changed core options. Runs from `retro_run`, where a frontend
/// accepts new geometry and timing; callbacks run without the state lock.
fn update_options(callback: Option<Environment>) {
    let mut updated = false;
    if !environment(callback, GET_VARIABLE_UPDATE, &mut updated) || !updated {
        return;
    }
    let settings = Settings::read(callback);
    let (av_changed, frameskip) = {
        let mut core = core();
        let ports = core.ports;
        let Some(s) = core.session.as_mut() else {
            return;
        };
        let old = std::mem::replace(&mut s.settings, settings);
        let mut rebuilt = false;
        if settings.setup != old.setup {
            let next = if !s.rom.is_empty() {
                cartridge(
                    &s.rom,
                    s.path.as_deref(),
                    settings.setup,
                    s.sys_dir.as_deref(),
                )
            } else if let (Some(list), Some(dir)) = (&s.disks, s.sys_dir.as_deref()) {
                let open = disk::drive(&mut s.machine)
                    .is_some_and(|cd| cd.status == crate::scd::cd::CD_OPEN);
                list.boot(dir, settings.setup, open)
            } else {
                None
            };
            if let Some(mut machine) = next {
                select_title_gun(&mut machine);
                machine.adopt(&mut s.machine, &mut s.retired_mem);
                for (port, device) in ports.iter().enumerate() {
                    if let Some(device) = *device {
                        port_device(&mut machine, port, device, settings.gun_touchscreen);
                    }
                }
                s.state_size = machine.save_state().len();
                s.machine = machine;
                if let Some(m) = &mut s.cd {
                    m.refresh(&s.machine);
                }
                s.cheats.apply_rom(&mut s.machine);
                s.halted = false;
                s.lcd.clear();
                s.interlace.clear();
                s.interlace_size = (0, 0);
                rebuilt = true;
            }
        }
        if !settings.lcd {
            s.lcd.clear();
        }
        if settings.double_field != old.double_field {
            s.interlace.clear();
            s.interlace_size = (0, 0);
        }
        if !rebuilt && settings.gun_touchscreen != old.gun_touchscreen {
            for (port, device) in ports.iter().enumerate() {
                if let Some(device) = *device {
                    port_device(&mut s.machine, port, device, settings.gun_touchscreen);
                }
            }
        }
        if let Machine::Ms(m) = &mut s.machine {
            m.set_fm(settings.fm);
        }
        s.machine.set_sprite_limit(!settings.no_sprite_limit);
        let fps = s.machine.timing().0;
        let av_changed = rebuilt || max_height_for(&s.machine, &settings) > s.max_height;
        (
            av_changed,
            (rebuilt || settings.frameskip != old.frameskip).then_some(fps),
        )
    };
    if av_changed {
        let mut info = av_info();
        if let Some(s) = core().session.as_mut() {
            s.max_height = info.geometry.max_height;
            s.geometry = (
                info.geometry.base_width as usize,
                info.geometry.base_height as usize,
                info.geometry.aspect_ratio,
            );
        }
        environment(callback, SET_SYSTEM_AV_INFO, &mut info);
    }
    if let Some(fps) = frameskip {
        let ms = frameskip_init(callback, settings.frameskip, fps);
        if let Some(s) = core().session.as_mut() {
            s.latency = Some(ms);
        }
    }
}

/// Whether to skip presenting this frame: the frontend disabled video, or
/// frameskip sees the audio buffer running low (at most 60 frames in a row).
fn frame_skip(callback: Option<Environment>) -> bool {
    // All bits set: a frontend that acknowledges without writing keeps video on.
    let mut flags: c_int = -1;
    let mut skip = environment(callback, GET_AUDIO_VIDEO_ENABLE, &mut flags) && flags & 1 == 0;
    let mut core = core();
    let Some(s) = core.session.as_mut() else {
        return skip;
    };
    if s.settings.frameskip != Frameskip::Disabled && AUDIO_ACTIVE.load(Ordering::Relaxed) && !skip
    {
        skip = match s.settings.frameskip {
            Frameskip::Auto => AUDIO_UNDERRUN.load(Ordering::Relaxed),
            Frameskip::Manual => {
                AUDIO_OCCUPANCY.load(Ordering::Relaxed) < s.settings.frameskip_threshold
            }
            Frameskip::Disabled => false,
        };
        if !skip || s.skipped >= FRAMESKIP_MAX {
            skip = false;
            s.skipped = 0;
        } else {
            s.skipped += 1;
        }
    }
    skip
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_load_game(info: *const GameInfo) -> bool {
    boundary(|| {
        lifecycle(|| {
            let initial = {
                let mut c = core();
                c.session = None;
                c.initial_disk.take()
            };
            if !core().initialized || info.is_null() {
                return false;
            }
            // SAFETY: non-null info must point to a live, aligned C GameInfo.
            let info = unsafe { &*info };
            let path = (!info.path.is_null())
                // SAFETY: a non-null path is a NUL-terminated C string.
                .then(|| unsafe { std::ffi::CStr::from_ptr(info.path) }.to_str().ok())
                .flatten();
            let callback = core().callbacks.environment;
            let settings = Settings::read(callback);
            let mut rom = Vec::new();
            let sys_dir = system_dir(callback);
            let mut disks = None;
            let machine =
                if let Some(path) = path.filter(|p| is_cd_image(p) || disk::is_playlist(p)) {
                    let Some(dir) = sys_dir.as_deref() else {
                        return false;
                    };
                    let Some(list) = disk::List::open(path, initial) else {
                        return false;
                    };
                    let machine = list.boot(dir, settings.setup, false);
                    disks = Some(list);
                    machine
                } else {
                    if info.data.is_null() || !(0x200..=MAX_ROM_BYTES + 512).contains(&info.size) {
                        return false;
                    }
                    // SAFETY: frontend guarantees size readable bytes for this call.
                    rom = unsafe { std::slice::from_raw_parts(info.data.cast::<u8>(), info.size) }
                        .to_vec();
                    cartridge(&rom, path, settings.setup, sys_dir.as_deref())
                };
            let Some(mut machine) = machine else {
                return false;
            };
            select_title_gun(&mut machine);
            if let Machine::Ms(m) = &mut machine {
                m.set_fm(settings.fm);
            }
            machine.set_sprite_limit(!settings.no_sprite_limit);
            let latency = frameskip_init(callback, settings.frameskip, machine.timing().0);
            let state_size = machine.save_state().len();
            let cd = cd_maps(callback, &mut machine);
            let mut format = FORMAT_XRGB8888;
            if !environment(callback, SET_PIXEL_FORMAT, &mut format) {
                format = FORMAT_RGB565;
                if !environment(callback, SET_PIXEL_FORMAT, &mut format) {
                    format = FORMAT_0RGB1555;
                }
            }
            environment(callback, SET_SUPPORT_ACHIEVEMENTS, &mut true);
            input_descriptors(callback);
            controller_info(callback, matches!(machine, Machine::Ms(_)));
            let max_height = max_height_for(&machine, &settings);
            let mut core = core();
            core.format = format;
            core.ports = [None; 2];
            core.session = Some(Session {
                machine,
                halted: false,
                state_size,
                state_scratch: Vec::new(),
                cd,
                disks,
                rom,
                path: path.map(str::to_owned),
                sys_dir,
                retired_mem: Vec::new(),
                settings,
                lcd: Vec::new(),
                interlace: Vec::new(),
                interlace_size: (0, 0),
                max_height,
                packed: Vec::new(),
                video: Vec::new(),
                direct: Vec::new(),
                skipped: 0,
                latency: Some(latency),
                geometry: (0, 0, 0.0),
                cheats: Cheats::default(),
            });
            true
        })
    })
}

/// A cartridge, with the Mega-CD attached in Mode 1 when it wants one and a
/// boot ROM is in `sys_dir` (MSU-MD).
fn cartridge(
    rom: &[u8],
    path: Option<&str>,
    setup: crate::machine::Setup,
    sys_dir: Option<&std::path::Path>,
) -> Option<Machine> {
    let mut machine = Machine::load_with(rom, path, setup)?;
    if let Some(dir) = sys_dir {
        machine.attach_cd(path, dir);
    }
    Some(machine)
}

/// The frontend's system directory, where BIOS files live.
fn system_dir(callback: Option<Environment>) -> Option<std::path::PathBuf> {
    let mut dir: *const std::ffi::c_char = ptr::null();
    if !environment(callback, GET_SYSTEM_DIRECTORY, &mut dir) || dir.is_null() {
        return None;
    }
    // SAFETY: the frontend returns a NUL-terminated path valid during the call.
    let dir = unsafe { std::ffi::CStr::from_ptr(dir) }.to_str().ok()?;
    Some(std::path::PathBuf::from(dir))
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_unload_game() {
    boundary(|| {
        lifecycle(|| {
            let mut c = core();
            c.session = None;
            c.initial_disk = None;
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_reset() {
    boundary(|| {
        lifecycle(|| {
            if let Some(s) = core().session.as_mut() {
                s.machine.reset();
                if let Some(m) = &mut s.cd {
                    m.refresh(&s.machine);
                }
                s.lcd.clear();
                s.interlace.clear();
                s.interlace_size = (0, 0);
                s.skipped = 0;
                s.halted = false;
            }
        })
    });
}

/// Pack complete groups of sixteen pixels, leaving any tail for the
/// scalar path. The caller checks AVX2 once per frame.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_rgb565_avx2(src: &[[u32; 16]], dst: &mut [[u8; 32]]) {
    use std::arch::x86_64::*;
    let pack = |v| {
        let r = _mm256_and_si256(_mm256_srli_epi32::<8>(v), _mm256_set1_epi32(0xf800));
        let g = _mm256_and_si256(_mm256_srli_epi32::<5>(v), _mm256_set1_epi32(0x07e0));
        let b = _mm256_and_si256(_mm256_srli_epi32::<3>(v), _mm256_set1_epi32(0x001f));
        _mm256_or_si256(_mm256_or_si256(r, g), b)
    };
    for (pixels, packed) in src.iter().zip(dst) {
        // SAFETY: each input has two complete 32-byte vectors, each
        // output one. The loads and store permit unaligned addresses.
        unsafe {
            let a = _mm256_loadu_si256(pixels.as_ptr().cast());
            let b = _mm256_loadu_si256(pixels.as_ptr().add(8).cast());
            // PACKUSDW narrows within each 128-bit lane. Put the middle
            // groups of four pixels back into scanline order.
            let halves = _mm256_packus_epi32(pack(a), pack(b));
            let line = _mm256_permute4x64_epi64::<0xd8>(halves);
            _mm256_storeu_si256(packed.as_mut_ptr().cast(), line);
        }
    }
}

/// Pack `h` rows of `w` pixels, `stride` apart, into `out` in the negotiated
/// format and return the pitch. `out` is reused from frame to frame.
fn convert(
    frame: &[u32],
    stride: usize,
    w: usize,
    h: usize,
    format: c_int,
    out: &mut Vec<u8>,
) -> usize {
    let bpp = if format == FORMAT_XRGB8888 { 4 } else { 2 };
    let total = w * h * bpp;
    out.resize(total, 0);
    #[cfg(all(
        target_arch = "arm",
        target_endian = "little",
        any(target_os = "linux", target_os = "android")
    ))]
    let neon = format == FORMAT_RGB565 && crate::arm_neon::available();
    #[cfg(target_arch = "x86_64")]
    let avx2 = format == FORMAT_RGB565 && std::is_x86_feature_detected!("avx2");
    let mut dst_rows = out.chunks_exact_mut(w * bpp);
    for (row, dst) in frame.chunks(stride).take(h).zip(&mut dst_rows) {
        let row = &row[..w];
        match format {
            FORMAT_XRGB8888 => {
                for (d, &p) in dst.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                    d.copy_from_slice(&p.to_ne_bytes());
                }
            }
            FORMAT_RGB565 => {
                #[cfg(target_arch = "x86_64")]
                let (row, dst) = if avx2 {
                    let (src, rest) = row.as_chunks::<16>();
                    let (out, tail) = dst.as_chunks_mut::<32>();
                    // SAFETY: the CPU and OS advertise AVX2.
                    unsafe { pack_rgb565_avx2(src, out) };
                    (rest, tail)
                } else {
                    (row, dst)
                };
                #[cfg(all(
                    target_arch = "aarch64",
                    target_feature = "neon",
                    target_endian = "little"
                ))]
                let (row, dst) = {
                    use std::arch::aarch64::*;
                    let (src, rest) = row.as_chunks::<16>();
                    let (out, tail) = dst.as_chunks_mut::<32>();
                    for (pixels, packed) in src.iter().zip(out) {
                        // Little-endian XRGB is B,G,R,X in memory. Form the
                        // two bytes GGGBBBBB and RRRRRGGG independently.
                        // SAFETY: NEON is enabled and the chunks contain
                        // exactly 64 input bytes and 32 output bytes. These
                        // byte loads and stores allow unaligned addresses.
                        unsafe {
                            // A single structure load separates all 16 pixels.
                            // Keep the unused X lane in the load so LLVM cannot
                            // scalarize a three-channel shuffle.
                            let (blue, green, red): (uint8x16_t, uint8x16_t, uint8x16_t);
                            core::arch::asm!(
                                "ld4 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [{src}]",
                                src = in(reg) pixels.as_ptr(),
                                lateout("v0") blue, lateout("v1") green, lateout("v2") red, lateout("v3") _,
                                options(readonly, nostack, preserves_flags),
                            );
                            let lo = vsriq_n_u8::<3>(vshlq_n_u8::<3>(green), blue);
                            let hi = vsriq_n_u8::<5>(red, green);
                            vst2q_u8(packed.as_mut_ptr(), uint8x16x2_t(lo, hi));
                        }
                    }
                    (rest, tail)
                };
                #[cfg(all(
                    target_arch = "arm",
                    target_endian = "little",
                    any(target_os = "linux", target_os = "android")
                ))]
                let (row, dst) = if neon {
                    // SAFETY: the CPU advertises NEON for this process.
                    unsafe { crate::arm_neon::pack(row, dst) }
                } else {
                    (row, dst)
                };
                for (d, &p) in dst.as_chunks_mut::<2>().0.iter_mut().zip(row) {
                    let v =
                        (((p >> 8) & 0xf800) | ((p >> 5) & 0x07e0) | ((p >> 3) & 0x001f)) as u16;
                    d.copy_from_slice(&v.to_ne_bytes());
                }
            }
            _ => {
                for (d, &p) in dst.as_chunks_mut::<2>().0.iter_mut().zip(row) {
                    let v =
                        (((p >> 9) & 0x7c00) | ((p >> 6) & 0x03e0) | ((p >> 3) & 0x001f)) as u16;
                    d.copy_from_slice(&v.to_ne_bytes());
                }
            }
        }
    }
    w * bpp
}

#[derive(Clone, Copy, Default)]
struct GunInput {
    aim: Option<(i16, i16)>,
    buttons: u16,
}

impl GunInput {
    fn poll(state: InputState, user: c_uint, touchscreen: bool) -> Self {
        let device = if touchscreen {
            DEVICE_POINTER
        } else {
            DEVICE_LIGHTGUN
        };
        // SAFETY: synchronous query of the registered input callback without the core lock.
        let query = |id| unsafe { state(user, device, 0, id) };
        if touchscreen {
            let extra = match query(3) {
                2 => button::B,
                3 => button::START,
                4 => button::C,
                _ => 0,
            };
            Self {
                aim: Some((query(0), query(1))),
                buttons: extra | if query(2) != 0 { button::A } else { 0 },
            }
        } else {
            let buttons = [
                (2, button::A),
                (3, button::B),
                (4, button::C),
                (6, button::START),
            ]
            .into_iter()
            .filter(|&(id, _)| query(id) != 0)
            .fold(0, |buttons, (_, b)| buttons | b);
            Self {
                aim: (query(15) == 0).then(|| (query(13), query(14))),
                buttons,
            }
        }
    }

    /// Hardware aim follows GPGX's scale. The positive endpoint falls just
    /// beyond the last active dot or scanline, which games can detect.
    fn aim_at(self, w: usize, h: usize) -> Option<(i16, i16)> {
        let (x, y) = self.aim?;
        let scale = |v: i16, size: usize| ((i32::from(v) + 0x7fff) * size as i32 / 0xfffe) as i16;
        Some((scale(x, w), scale(y, h)))
    }
}

fn draw_crosshair(frame: &mut [u32], width: usize, x: i16, y: i16, color: u32) {
    let height = frame.len() / width;
    for delta in -3..=3 {
        let pixel = if delta & 1 == 0 { 0xffffff } else { color };
        for (x, y) in [(x + delta, y), (x, y + delta)] {
            if (0..width as i16).contains(&x) && (0..height as i16).contains(&y) {
                frame[y as usize * width + x as usize] = pixel;
            }
        }
    }
}

/// One input snapshot per frontend user where supported. Preserve the
/// legacy per-button callback for frontends without the bitmask API.
fn joypad(state: InputState, masks: bool, user: c_uint, map: &[(c_uint, u16)]) -> u16 {
    // SAFETY: registered synchronous callback, queried outside the state lock.
    let query = |id| unsafe { state(user, DEVICE_JOYPAD, 0, id) };
    let bits = masks.then(|| query(JOYPAD_MASK) as u16);
    map.iter().fold(0, |out, &(id, bit)| {
        let down = match bits {
            Some(b) => b & (1 << id) != 0,
            None => query(id) != 0,
        };
        if down { out | bit } else { out }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_run() {
    boundary(|| {
        lifecycle(|| {
            let callbacks = core().callbacks;
            if core().session.is_none() {
                return;
            }
            update_options(callbacks.environment);
            let latency = core().session.as_mut().and_then(|s| s.latency.take());
            if let Some(mut ms) = latency {
                environment(callbacks.environment, SET_MINIMUM_AUDIO_LATENCY, &mut ms);
            }
            let skip = frame_skip(callbacks.environment);
            if let Some(poll) = callbacks.input_poll {
                // SAFETY: registered callback, no state lock is held.
                unsafe { poll() };
            }
            let (settings, taps, gun, sms, act, xe, jcart, mouse, pen, unplugged) = {
                let core = core();
                let Some(s) = &core.session else { return };
                match &s.machine {
                    Machine::Md(g) => {
                        let io = &g.hw.io;
                        (
                            s.settings,
                            io.tap,
                            io.gun,
                            None,
                            io.activator,
                            io.xe,
                            g.hw.cart.has_jcart(),
                            io.mouse,
                            g.hw.pico.is_some(),
                            io.empty,
                        )
                    }
                    Machine::Ms(m) => (
                        s.settings,
                        [Tap::None; 2],
                        Gun::None,
                        Some(m.hw.devices),
                        [false; 2],
                        [false; 2],
                        false,
                        [false; 2],
                        m.hw.tablet.is_some(),
                        core.ports.map(|p| p == Some(DEVICE_NONE)),
                    ),
                }
            };
            let mut xe_axes = [(128u8, 128u8, 128u8); 2];
            // Paddle or board position and the board's own buttons.
            let mut sms_in = [(128u8, 128u8, 0u16); 2];
            // Frontend users in order: (multitap pad?, pad index).
            let mut routes = [(false, 0); USERS];
            let mut count = 0;
            for (p, &tap) in taps.iter().enumerate() {
                if tap == Tap::WayPlay && p == 1 {
                    continue; // 4-Way Play occupies both ports.
                }
                if tap != Tap::None || sms.is_some_and(|dev| dev[p] == Device::MasterTap) {
                    for i in 0..4 {
                        routes[count] = (true, p * 4 + i);
                        count += 1;
                    }
                } else {
                    routes[count] = (false, p);
                    count += 1;
                }
            }
            let users = &routes[..count];
            let mut pads = [0u16; 2];
            let mut tap_pads = [0u16; 8];
            let mut jcart_pads = [0u16; 2];
            let mut guns = [GunInput::default(); 2];
            let mut pointer = (0, 0, false);
            let mut mice = [(0i16, 0i16, 0u16); 2];
            if let Some(state) = callbacks.input_state {
                let masks = callbacks.input_bitmasks;
                for (port, m) in mice.iter_mut().enumerate() {
                    if !mouse[port] {
                        continue;
                    }
                    let u = users
                        .iter()
                        .position(|&u| u == (false, port))
                        .unwrap_or(port) as c_uint;
                    let q = |id| unsafe { state(u, DEVICE_MOUSE, 0, id) };
                    // GPGX: left/right/wheeldown/middle = B/C/A/Start; Y points up.
                    let b = [
                        (2, button::B),
                        (3, button::C),
                        (5, button::A),
                        (6, button::START),
                    ];
                    let buttons = b
                        .iter()
                        .filter(|&&(id, _)| q(id) != 0)
                        .fold(0, |a, b| a | b.1);
                    let y = q(1).clamp(-255, 255);
                    *m = (
                        q(0).clamp(-255, 255),
                        if settings.invert_mouse { y } else { -y },
                        buttons,
                    );
                }
                if pen {
                    // SAFETY: registered callback, no state lock is held.
                    pointer = unsafe {
                        (
                            state(0, DEVICE_POINTER, 0, 0),
                            state(0, DEVICE_POINTER, 0, 1),
                            state(0, DEVICE_POINTER, 0, 2) != 0,
                        )
                    };
                }
                // Gun 1 takes port B's user; the second Justifier takes the next free one.
                let gun_user = users.iter().position(|&u| u == (false, 1)).unwrap_or(1);
                let gun_count = match gun {
                    Gun::None => 0,
                    Gun::Menacer => 1,
                    Gun::Justifiers => 2,
                };
                for (k, g) in guns.iter_mut().enumerate().take(gun_count) {
                    let user = if k == 0 { gun_user } else { users.len() } as c_uint;
                    *g = GunInput::poll(state, user, settings.gun_touchscreen);
                }
                for (p, d) in sms.iter().flatten().enumerate() {
                    let u = users.iter().position(|&u| u == (false, p)).unwrap_or(p) as c_uint;
                    let i = &mut sms_in[p];
                    match d {
                        Device::Paddle | Device::SportsPad => {
                            // SAFETY: registered callback, no state lock is held.
                            let a = |id| unsafe { state(u, DEVICE_ANALOG, 0, id) };
                            (i.0, i.1) = (
                                ((a(0) as i32 + 0x8000) >> 8) as u8,
                                ((a(1) as i32 + 0x8000) >> 8) as u8,
                            );
                        }
                        Device::Phaser => {
                            guns[p] = GunInput::poll(state, u, settings.gun_touchscreen);
                            i.2 = guns[p].buttons;
                        }
                        Device::GraphicBoard => {
                            // SAFETY: registered callback, no state lock is held.
                            let q = |d, id| unsafe { state(u, d, 0, id) };
                            let a =
                                |id| ((q(DEVICE_POINTER, id) as i32 + 0x7fff) * 255 / 0xfffe) as u8;
                            (i.0, i.1) = (a(0), a(1));
                            // Mouse right, middle, left = Menu, Do, Pen.
                            i.2 = [3, 6, 2]
                                .iter()
                                .enumerate()
                                .filter(|&(_, &id)| q(DEVICE_MOUSE, id) != 0)
                                .fold(0, |v, (k, _)| v | 1 << k);
                        }
                        Device::MasterTap | Device::Pad => {}
                    }
                }
                for (user, &(tap, i)) in users.iter().enumerate() {
                    // An empty port keeps its user number. It must not
                    // deliver stale button state, including SMS Pause.
                    if !tap
                        && (unplugged[i]
                            || mouse[i]
                            || (i == 1 && gun != Gun::None)
                            || sms.is_some_and(|d| {
                                matches!(d[i], Device::Phaser | Device::GraphicBoard)
                            }))
                    {
                        continue;
                    }
                    let pad = if tap { &mut tap_pads[i] } else { &mut pads[i] };
                    if !tap && act[i] {
                        // Activator: RetroPad button id k drives IR sensor k + 1.
                        const SENSORS: [(c_uint, u16); 16] = {
                            let mut map = [(0, 0); 16];
                            let mut i = 0;
                            while i < 16 {
                                map[i] = (i as u32, 1 << i);
                                i += 1;
                            }
                            map
                        };
                        *pad = joypad(state, masks, user as c_uint, &SENSORS);
                        continue;
                    }
                    if !tap && xe[i] {
                        // GPGX libretro XE-1AP layout: left stick, right stick throttle.
                        let u = user as c_uint;
                        // SAFETY: registered callback, no state lock is held.
                        let a = |s, id| unsafe { state(u, DEVICE_ANALOG, s, id) } as i32;
                        let (rx, ry) = (a(1, 0), a(1, 1));
                        let t = if rx.abs() > ry.abs() {
                            rx + 0x8000
                        } else {
                            0x7fff - ry
                        };
                        let s = |v: i32| ((v + 0x8000) >> 8) as u8;
                        xe_axes[i] = (s(a(0, 0)), s(a(0, 1)), (t >> 8) as u8);
                        let map = [
                            (11, 0x200),
                            (13, 0x100),
                            (10, 0x20),
                            (12, 0x10),
                            (1, 0x2000),
                            (0, 0x1000),
                            (2, 0x400),
                            (3, 0x800),
                        ];
                        *pad = joypad(state, masks, u, &map);
                        continue;
                    }
                    *pad = joypad(state, masks, user as c_uint, &PAD_MAP);
                }
                if jcart {
                    for (k, pad) in jcart_pads.iter_mut().enumerate() {
                        *pad = joypad(state, masks, (users.len() + k) as c_uint, &PAD_MAP);
                    }
                }
            }
            let output = {
                let mut core = core();
                let format = core.format;
                core.session.as_mut().map(|s| {
                    if let Machine::Md(g) = &mut s.machine {
                        g.hw.io.tap_pads = tap_pads;
                        g.hw.io.jcart_pads = jcart_pads;
                        let (w, h) = (g.hw.vdp.width, g.hw.vdp.height);
                        for (k, gun) in guns.iter().enumerate() {
                            g.hw.io.gun_xy[k] = gun.aim_at(w, h).unwrap_or((-1000, -1000));
                            g.hw.io.gun_buttons[k] = gun.buttons;
                        }
                        for (p, &(x, y, b)) in mice.iter().enumerate() {
                            if g.hw.io.mouse[p] {
                                g.hw.io.mouse_xy[p] = (x, y);
                                pads[p] = b;
                            }
                        }
                    }
                    if let Machine::Md(g) = &mut s.machine {
                        g.hw.io.xe_axes = xe_axes;
                    }
                    if let Machine::Ms(m) = &mut s.machine {
                        m.hw.tap_pads = tap_pads;
                        let (left, top, w, h, _) = sms_view(m, &s.settings);
                        for (p, &(x, y, own)) in sms_in.iter().enumerate() {
                            if matches!(m.hw.devices[p], Device::GraphicBoard | Device::Phaser) {
                                pads[p] = own;
                            }
                            m.hw.analog[p] = (x, y);
                            m.hw.gun_xy[p] = guns[p]
                                .aim_at(w, h)
                                .map_or((-1000, -1000), |(x, y)| (x + left as i16, y + top as i16));
                        }
                    }
                    let direct = format == FORMAT_RGB565
                        && !cfg!(target_arch = "arm")
                        && !s.settings.lcd
                        && !s.settings.gun_cursor
                        && !s.settings.double_field
                        && s.settings.ntsc == ntsc::Ntsc::Disabled;
                    let audio = if s.halted {
                        Vec::new()
                    } else {
                        s.cheats.apply_ram(&mut s.machine);
                        // A skipped frame is run but not drawn.
                        s.machine.set_draw(!skip);
                        if direct && !skip {
                            // The cropped origin can start partway into a scanline.
                            // Keep a full final pitch readable from that origin.
                            s.direct.resize(MAX_W * (crate::genesis::vdp::MAX_H + 1), 0);
                            s.swap_direct();
                        }
                        let audio = s.machine.run(pads, pointer);
                        if direct && !skip {
                            s.swap_direct();
                        }
                        audio
                    };
                    if let Some(m) = &mut s.cd {
                        m.refresh(&s.machine);
                    }
                    let (frame, w, h, full) = picture(&s.machine, &s.settings);
                    let ratio = aspect(&s.machine, &s.settings, w, h, full);
                    let output_w = s.settings.ntsc.width(w, full);
                    let doubled = double_field_odd(&s.machine, &s.settings);
                    let output_h = if doubled.is_some() { h * 2 } else { h };
                    let resized = s.geometry != (output_w, output_h, ratio);
                    s.geometry = (output_w, output_h, ratio);
                    let (source, stride) = match doubled {
                        Some(odd) => {
                            if skip {
                                if s.interlace_size != (w, h) {
                                    s.interlace.clear();
                                    s.interlace_size = (0, 0);
                                }
                                (&[][..], w)
                            } else {
                                weave(frame, w, h, odd, &mut s.interlace, &mut s.interlace_size);
                                (s.interlace.as_slice(), w)
                            }
                        }
                        None => {
                            s.interlace.clear();
                            s.interlace_size = (0, 0);
                            (frame, MAX_W)
                        }
                    };
                    let bpp = if format == FORMAT_XRGB8888 { 4 } else { 2 };
                    let cursor = s.settings.gun_cursor && guns.iter().any(|g| g.aim.is_some());
                    let (video, pitch) = if skip {
                        (ptr::null(), output_w * bpp)
                    } else if direct && !s.direct.is_empty() {
                        let offset = match &s.machine {
                            Machine::Ms(m) => {
                                let (x, y, ..) = sms_view(m, &s.settings);
                                y * MAX_W + x
                            }
                            Machine::Md(_) => 0,
                        };
                        (s.direct[offset..].as_ptr().cast(), MAX_W * 2)
                    } else {
                        let (src, st) = if s.settings.lcd {
                            ghost_into(source, stride, w, output_h, &mut s.lcd);
                            (s.lcd.as_slice(), w)
                        } else {
                            (source, stride)
                        };
                        let use_packed = s.settings.ntsc != ntsc::Ntsc::Disabled || cursor;
                        if s.settings.ntsc != ntsc::Ntsc::Disabled {
                            s.settings.ntsc.render_into(
                                src,
                                st,
                                w,
                                output_h,
                                output_w,
                                &mut s.packed,
                            );
                        } else if cursor {
                            pack_frame_into(src, st, w, output_h, &mut s.packed);
                        }
                        if cursor {
                            for (gun, color) in guns.iter().zip([0x0000ff, 0xff0000]) {
                                if let Some((x, y)) = gun.aim_at(output_w, output_h) {
                                    draw_crosshair(
                                        &mut s.packed,
                                        output_w,
                                        x.min(output_w as i16 - 1),
                                        y.min(output_h as i16 - 1),
                                        color,
                                    );
                                }
                            }
                        }
                        let (src, st) = if use_packed {
                            (s.packed.as_slice(), output_w)
                        } else {
                            (src, st)
                        };
                        if format == FORMAT_XRGB8888 {
                            // `src` already holds XRGB8888 pixels in the machine,
                            // weave, LCD or packed scratch buffer; `lifecycle`
                            // keeps the session unchanged until the callback returns.
                            (src.as_ptr().cast(), st * 4)
                        } else {
                            let pitch = convert(src, st, output_w, output_h, format, &mut s.video);
                            (s.video.as_ptr().cast(), pitch)
                        }
                    };
                    (video, pitch, output_w, output_h, audio, resized)
                })
            };
            let Some((frame, pitch, w, h, audio, resized)) = output else {
                return;
            };
            if resized {
                let mut info = av_info();
                environment(callbacks.environment, SET_GEOMETRY, &mut info.geometry);
            }
            if let Some(video) = callbacks.video {
                // A skipped frame passes no pixels (null): the frontend shows
                // the last one.
                // SAFETY: `h` rows of `w` pixels, `pitch` bytes apart, in the
                // negotiated format, in the session's machine or output buffer;
                // `lifecycle` rejects every call that could change them until
                // this callback returns.
                unsafe { video(frame, w as c_uint, h as c_uint, pitch) };
            }
            if let Some(batch) = callbacks.audio_batch {
                let mut done = 0;
                let frames = audio.len() / 2;
                while done < frames {
                    // SAFETY: interleaved stereo samples, callback-scoped.
                    let n = unsafe { batch(audio[done * 2..].as_ptr(), frames - done) };
                    if n == 0 {
                        break;
                    }
                    done += n.min(frames - done);
                }
            } else if let Some(sample) = callbacks.audio {
                for lr in audio.as_chunks::<2>().0 {
                    // SAFETY: registered synchronous sample callback.
                    unsafe { sample(lr[0], lr[1]) };
                }
            }
            // Machine::run lends us the completed audio buffer by value
            // so callbacks run outside the mutex. Reuse its allocation.
            if let Some(session) = core().session.as_mut() {
                session.machine.recycle_audio(audio);
            }
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_data(id: c_uint) -> *mut c_void {
    boundary(|| {
        let mut core = core();
        let Some(s) = core.session.as_mut() else {
            return ptr::null_mut();
        };
        s.machine
            .memory(id)
            .map_or(ptr::null_mut(), |m| m.as_mut_ptr().cast())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_size(id: c_uint) -> usize {
    boundary(|| {
        let mut core = core();
        let Some(s) = core.session.as_mut() else {
            return 0;
        };
        s.machine.memory(id).map_or(0, |m| m.len())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_region() -> c_uint {
    boundary(|| core().session.as_ref().is_some_and(|s| s.machine.pal()) as c_uint)
}

impl Session {
    fn swap_direct(&mut self) {
        let dest = match &mut self.machine {
            Machine::Md(g) => &mut g.hw.vdp.direct,
            Machine::Ms(m) => &mut m.hw.vdp.direct,
        };
        std::mem::swap(dest, &mut self.direct);
    }

    fn serialized_size(&self) -> usize {
        self.state_size
            + if self.disks.is_some() {
                disk::HEADER
            } else {
                0
            }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    boundary(|| core().session.as_ref().map_or(0, Session::serialized_size))
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    boundary(|| {
        let mut core = core();
        let Some(s) = core.session.as_mut() else {
            return false;
        };
        if data.is_null() || size < s.serialized_size() {
            return false;
        }
        let state = &mut s.state_scratch;
        s.machine.save_state_into(state);
        let header = s.disks.as_ref().map(disk::List::header);
        let prefix = header.as_ref().map_or(&[][..], |h| &h[..]);
        let len = prefix.len() + state.len();
        if size < len {
            return false;
        }
        // SAFETY: the frontend supplies size writable bytes.
        let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>(), len) };
        out[..prefix.len()].copy_from_slice(prefix);
        out[prefix.len()..].copy_from_slice(state);
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    boundary(|| {
        lifecycle(|| {
            let mut core = core();
            let Some(s) = core.session.as_mut() else {
                return false;
            };
            if data.is_null() || size == 0 {
                return false;
            }
            // SAFETY: frontend supplies size readable bytes.
            let limit = s.serialized_size();
            let capped = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size.min(limit)) };
            let ok = if let Some(list) = &mut s.disks {
                list.restore(&mut s.machine, capped)
            } else {
                s.machine.load_state_padded(capped)
                    || (size > limit
                        && size <= limit.saturating_mul(2)
                        && s.machine.load_state(unsafe {
                            std::slice::from_raw_parts(data.cast::<u8>(), size)
                        }))
            };
            if let Some(m) = &mut s.cd {
                m.refresh(&s.machine);
            }
            if ok {
                s.lcd.clear();
                s.interlace.clear();
                s.interlace_size = (0, 0);
                s.halted = false;
            }
            ok
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_cheat_reset() {
    boundary(|| {
        lifecycle(|| {
            if let Some(s) = core().session.as_mut() {
                s.cheats.clear();
                s.cheats.apply_rom(&mut s.machine);
            }
        })
    });
}

/// Set cheat `index` to `code`, one or more GPGX-format codes joined with
/// `+` (see `cheats.rs`). A later call with the same index replaces it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_cheat_set(index: c_uint, enabled: bool, code: *const c_char) {
    boundary(|| {
        lifecycle(|| {
            if code.is_null() {
                return;
            }
            // SAFETY: a non-null code is a NUL-terminated C string for the call.
            let code = unsafe { std::ffi::CStr::from_ptr(code) }.to_string_lossy();
            if let Some(s) = core().session.as_mut() {
                let md = matches!(s.machine, Machine::Md(_));
                s.cheats.set(index, enabled, &code, md);
                s.cheats.apply_rom(&mut s.machine);
            }
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_controller_port_device(port: c_uint, device: c_uint) {
    boundary(|| {
        lifecycle(|| {
            if port < 2 {
                let mut core = core();
                core.ports[port as usize] = Some(device);
                if let Some(s) = core.session.as_mut() {
                    let gun_touchscreen = s.settings.gun_touchscreen;
                    port_device(&mut s.machine, port as usize, device, gun_touchscreen);
                }
            }
        })
    });
}

/// Connect `device` (a libretro device id) to port `p` of `machine`.
fn port_device(machine: &mut Machine, p: usize, device: c_uint, gun_touchscreen: bool) {
    if let Machine::Ms(m) = machine {
        let d = match device {
            DEVICE_PADDLE => Device::Paddle,
            DEVICE_SPORTSPAD => Device::SportsPad,
            DEVICE_PHASER => Device::Phaser,
            DEVICE_GRAPHIC_BOARD => Device::GraphicBoard,
            DEVICE_MASTER_TAP => Device::MasterTap,
            // Frontends without a per-game gun picker declare port 0 as a generic
            // joypad; keep a database-selected Light Phaser active in touchscreen mode.
            DEVICE_JOYPAD
                if p == 0 && gun_touchscreen && m.hw.title_device == Some(Device::Phaser) =>
            {
                Device::Phaser
            }
            _ => Device::Pad,
        };
        if m.hw.devices[p] != d {
            m.hw.set_device(p, d);
        }
    }
    if let Machine::Md(g) = machine {
        // Frontends without a per-game gun picker leave port B unassigned
        // (`DEVICE_NONE`) for single-player launches; keep a title's calibrated
        // Menacer/Justifiers active on port B in touchscreen mode until a real
        // controller replaces it.
        let title_gun = (p == 1 && device == DEVICE_NONE && gun_touchscreen)
            .then(|| g.hw.io.gun_profile.map(|(gun, _)| gun))
            .flatten();
        // GPGX `NO_SYSTEM`: RetroPal declares every port it does not use
        // as empty.
        g.hw.io.empty[p] = device == DEVICE_NONE && title_gun.is_none();
        g.hw.io.six_button[p] = match device {
            DEVICE_PAD3 => false,
            DEVICE_PAD6 => true,
            _ => g.hw.io.six_default,
        };
        let mouse = matches!(device, DEVICE_MOUSE | DEVICE_MEGA_MOUSE);
        if g.hw.io.mouse[p] != mouse {
            g.hw.io.set_mouse(p, mouse);
        }
        let tap = match device {
            DEVICE_TEAM_PLAYER => Tap::TeamPlayer,
            DEVICE_WAYPLAY => Tap::WayPlay,
            // Frontends initialize port B to DEVICE_JOYPAD after setting 4-Way Play on port A.
            DEVICE_JOYPAD if p == 1 && g.hw.io.tap[0] == Tap::WayPlay => Tap::WayPlay,
            _ => Tap::None,
        };
        if g.hw.io.tap[p] != tap {
            g.hw.io.set_tap(p, tap);
        }
        let gun = match device {
            DEVICE_MENACER if p == 1 => Gun::Menacer,
            DEVICE_JUSTIFIERS if p == 1 => Gun::Justifiers,
            _ => title_gun.unwrap_or(Gun::None),
        };
        let act = device == DEVICE_ACTIVATOR;
        if g.hw.io.activator[p] != act {
            g.hw.io.set_activator(p, act);
        }
        let xe = device == DEVICE_XE_1AP;
        if g.hw.io.xe[p] != xe {
            g.hw.io.set_xe(p, xe);
        }
        if p == 1 && g.hw.io.gun != gun {
            g.hw.io.set_gun(gun);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_load_game_special(
    _kind: c_uint,
    _info: *const GameInfo,
    _count: usize,
) -> bool {
    boundary(|| {
        lifecycle(|| {
            core().session = None;
            false
        })
    })
}
