//! ABI tests share one core and are serialized here. Callbacks record into
//! `OBSERVED`; assertions run on Rust test frames only.
use super::*;
use std::mem::MaybeUninit;

const SMOKE: &[u8] = include_bytes!("../../tests/roms/genesis_smoke.bin");
static TEST_LOCK: Mutex<()> = Mutex::new(());
const SYSTEM_DIR: &std::ffi::CStr = c"target/libretro-test-system";
static OBSERVED: Mutex<Observed> = Mutex::new(Observed::new());

#[test]
fn rgb565_conversion_handles_padded_rows_and_partial_vectors() {
    let mut packed = Vec::new();
    let stride = 333;
    let frame: Vec<_> = (0u32..stride * 3)
        .map(|i| i.wrapping_mul(0x9e37_79b9))
        .collect();
    let stride = stride as usize;
    for w in [
        1, 15, 16, 17, 31, 32, 33, 47, 48, 63, 64, 65, 160, 256, 319, 320,
    ] {
        let pitch = convert(&frame, stride, w, 3, FORMAT_RGB565, &mut packed);
        assert_eq!(pitch, w * 2);
        assert_eq!(packed.len(), pitch * 3);
        for (src, dst) in frame.chunks_exact(stride).zip(packed.chunks_exact(pitch)) {
            for (&p, bytes) in src.iter().zip(dst.as_chunks::<2>().0) {
                let [b, g, r, _] = p.to_le_bytes();
                let expected =
                    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3);
                assert_eq!(u16::from_ne_bytes(*bytes), expected);
            }
        }
    }
}

struct Observed {
    videos: usize,
    lit_pixels: usize,
    width: c_uint,
    height: c_uint,
    pitch: usize,
    audio_frames: usize,
    loud: usize,
    achievements: Option<bool>,
    formats: u32,
    reject_xrgb: bool,
    descriptors: usize,
    pressed: Option<c_uint>,
    masks: bool,
    inputs: Vec<(c_uint, c_uint, c_uint)>,
    queries: usize,
    maps: Vec<(usize, usize, usize)>,
    disk_version: u32,
    disk: Option<DiskControl>,
    disk_ext: Option<DiskControlExt>,
    /// `SET_CONTENT_INFO_OVERRIDE` entries: extensions, need_fullpath,
    /// persistent_data.
    overrides: Vec<(String, bool, bool)>,
    /// Options API version the frontend reports (`GET_CORE_OPTIONS_VERSION`).
    version: c_uint,
    /// Options the core declared: key and `default|value|...`.
    declared: Vec<(String, String)>,
    /// Current option values the frontend answers `GET_VARIABLE` with.
    variables: Vec<(String, String)>,
    strings: Vec<std::ffi::CString>,
    /// `GET_VARIABLE_UPDATE` answer, cleared when read.
    updated: bool,
    /// `SET_GEOMETRY` calls: width, height, aspect ratio.
    geometry: Vec<(c_uint, c_uint, f32)>,
    /// `SET_SYSTEM_AV_INFO` calls: fps.
    av: Vec<f64>,
    buffer_status: Option<AudioBufferStatus>,
    latency: Option<c_uint>,
    /// `GET_AUDIO_VIDEO_ENABLE` answer; `None` refuses the call.
    av_flags: Option<c_int>,
    /// Frames presented without pixels (skipped).
    dupes: usize,
    /// When true, `video` snapshots the latest framebuffer bytes and audio samples.
    capture_frame: bool,
    frame: Vec<u8>,
    audio_samples: Vec<i16>,
}

impl Observed {
    const fn new() -> Self {
        Self {
            videos: 0,
            lit_pixels: 0,
            width: 0,
            height: 0,
            pitch: 0,
            audio_frames: 0,
            loud: 0,
            achievements: None,
            formats: 0,
            reject_xrgb: false,
            descriptors: 0,
            pressed: None,
            masks: false,
            inputs: Vec::new(),
            queries: 0,
            maps: Vec::new(),
            disk_version: 0,
            disk: None,
            disk_ext: None,
            overrides: Vec::new(),
            version: 0,
            declared: Vec::new(),
            variables: Vec::new(),
            strings: Vec::new(),
            updated: false,
            geometry: Vec::new(),
            av: Vec::new(),
            buffer_status: None,
            latency: None,
            av_flags: None,
            dupes: 0,
            capture_frame: false,
            frame: Vec::new(),
            audio_samples: Vec::new(),
        }
    }
}

/// Set a core option the way a frontend would, flagging an update.
fn set_option(key: &str, value: &str) {
    let mut o = observed();
    o.variables.retain(|(k, _)| k != key);
    o.variables.push((key.to_owned(), value.to_owned()));
    o.updated = true;
}

fn text(p: *const c_char) -> String {
    // SAFETY: the core passes NUL-terminated strings.
    unsafe { std::ffi::CStr::from_ptr(p) }
        .to_string_lossy()
        .into_owned()
}

fn observed() -> MutexGuard<'static, Observed> {
    OBSERVED.lock().unwrap_or_else(|e| e.into_inner())
}

struct Test(#[allow(dead_code)] MutexGuard<'static, ()>);
impl Test {
    fn new() -> Self {
        let guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        retro_deinit();
        *observed() = Observed::new();
        Self(guard)
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        retro_deinit();
    }
}

fn load(bytes: &[u8]) -> bool {
    load_path(bytes, None)
}

/// Load `bytes` as content at `path`; empty bytes pass no data, as a
/// frontend does for content it was told to pass by path.
fn load_path(bytes: &[u8], path: Option<&std::ffi::CStr>) -> bool {
    let info = GameInfo {
        path: path.map_or(ptr::null(), |p| p.as_ptr()),
        data: if bytes.is_empty() {
            ptr::null()
        } else {
            bytes.as_ptr().cast()
        },
        size: bytes.len(),
        meta: ptr::null(),
    };
    // SAFETY: the C object and its data remain live through the synchronous call.
    unsafe { retro_load_game(&info) }
}

unsafe extern "C" fn env(command: c_uint, data: *mut c_void) -> bool {
    // Reentrant queries must not deadlock.
    let _ = retro_get_memory_size(SYSTEM_RAM);
    observed().queries += 1;
    // SAFETY: adapter supplies callback-scoped objects of the declared C layout.
    unsafe {
        match command {
            GET_INPUT_BITMASKS => return observed().masks,
            SET_SUPPORT_ACHIEVEMENTS => observed().achievements = Some(*data.cast::<bool>()),
            SET_MEMORY_MAPS => {
                let map = &*data.cast::<MemoryMap>();
                let d = std::slice::from_raw_parts(map.descriptors, map.num_descriptors as usize);
                observed().maps = d.iter().map(|d| (d.start, d.len, d.ptr as usize)).collect();
            }
            GET_DISK_CONTROL_INTERFACE_VERSION => *data.cast::<u32>() = observed().disk_version,
            SET_DISK_CONTROL_INTERFACE => observed().disk = Some(*data.cast::<DiskControl>()),
            SET_DISK_CONTROL_EXT_INTERFACE => {
                observed().disk_ext = Some(*data.cast::<DiskControlExt>())
            }
            SET_CONTENT_INFO_OVERRIDE => {
                let mut o = data.cast::<ContentInfoOverride>();
                while !(*o).extensions.is_null() {
                    let entry = (
                        text((*o).extensions),
                        (*o).need_fullpath,
                        (*o).persistent_data,
                    );
                    observed().overrides.push(entry);
                    o = o.add(1);
                }
            }
            GET_SYSTEM_DIRECTORY => *data.cast::<*const std::ffi::c_char>() = SYSTEM_DIR.as_ptr(),
            SET_PIXEL_FORMAT => {
                let f = *data.cast::<c_int>();
                observed().formats |= 1 << f;
                return !(f == FORMAT_XRGB8888 && observed().reject_xrgb);
            }
            SET_INPUT_DESCRIPTORS => {
                let mut d = data.cast::<InputDescriptor>();
                while !(*d).description.is_null() {
                    observed().descriptors += 1;
                    d = d.add(1);
                }
            }
            GET_CORE_OPTIONS_VERSION => *data.cast::<c_uint>() = observed().version,
            SET_VARIABLES => {
                let mut v = data.cast::<Variable>();
                while !(*v).key.is_null() {
                    let value = text((*v).value);
                    let values = value.split_once("; ").map_or("", |x| x.1).to_owned();
                    observed().declared.push((text((*v).key), values));
                    v = v.add(1);
                }
            }
            SET_CORE_OPTIONS_V2 => {
                if observed().version < 2 {
                    return false;
                }
                let options = &*data.cast::<CoreOptionsV2>();
                let mut c = options.categories;
                while !(*c).key.is_null() {
                    assert!(!(*c).desc.is_null());
                    c = c.add(1);
                }
                let mut d = options.definitions;
                while !(*d).key.is_null() {
                    let default = text((*d).default_value);
                    let mut values = vec![default.clone()];
                    for v in (*d).values.iter().take_while(|v| !v.value.is_null()) {
                        let v = text(v.value);
                        if v != default {
                            values.push(v);
                        }
                    }
                    observed().declared.push((text((*d).key), values.join("|")));
                    d = d.add(1);
                }
            }
            GET_VARIABLE => {
                let var = &mut *data.cast::<Variable>();
                let key = text(var.key);
                let mut o = observed();
                let Some(value) = o
                    .variables
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|v| v.1.clone())
                else {
                    return false;
                };
                let value = std::ffi::CString::new(value).unwrap();
                var.value = value.as_ptr();
                o.strings.push(value);
            }
            GET_VARIABLE_UPDATE => *data.cast::<bool>() = std::mem::take(&mut observed().updated),
            SET_GEOMETRY => {
                let g = &*data.cast::<Geometry>();
                observed()
                    .geometry
                    .push((g.base_width, g.base_height, g.aspect_ratio));
            }
            SET_SYSTEM_AV_INFO => observed().av.push((*data.cast::<AvInfo>()).timing.fps),
            SET_AUDIO_BUFFER_STATUS_CALLBACK => {
                observed().buffer_status = if data.is_null() {
                    None
                } else {
                    (*data.cast::<AudioBufferStatusCallback>()).callback
                };
            }
            SET_MINIMUM_AUDIO_LATENCY => observed().latency = Some(*data.cast::<c_uint>()),
            GET_AUDIO_VIDEO_ENABLE => match observed().av_flags {
                Some(flags) => *data.cast::<c_int>() = flags,
                None => return false,
            },
            _ => {}
        }
    }
    true
}

unsafe extern "C" fn video(data: *const c_void, width: c_uint, height: c_uint, pitch: usize) {
    let _ = retro_serialize_size();
    let mut o = observed();
    o.videos += 1;
    if data.is_null() {
        o.dupes += 1;
        return;
    }
    (o.width, o.height, o.pitch) = (width, height, pitch);
    // RGB565 can have padding and a cropped origin. Count only visible pixels.
    let bpp = if o.reject_xrgb { 2 } else { 4 };
    // SAFETY: adapter keeps the last pitch readable during the callback.
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), pitch * height as usize) };
    if o.capture_frame {
        o.frame.clear();
        o.frame.extend_from_slice(bytes);
    }
    o.lit_pixels = bytes
        .chunks_exact(pitch)
        .flat_map(|row| row[..width as usize * bpp].chunks_exact(bpp))
        .filter(|p| p.iter().take(bpp.min(3)).any(|&b| b != 0))
        .count();
}

unsafe extern "C" fn batch(data: *const i16, frames: usize) -> usize {
    // SAFETY: interleaved stereo frames.
    let s = unsafe { std::slice::from_raw_parts(data, frames * 2) };
    let mut o = observed();
    let take = frames.min(400);
    o.audio_frames += take;
    o.loud += s.iter().filter(|&&v| v != 0).count();
    if o.capture_frame {
        o.audio_samples.extend_from_slice(&s[..take * 2]);
    }
    take // Partial consumption: the adapter must resubmit the rest.
}

unsafe extern "C" fn poll() {}

unsafe extern "C" fn input(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
    if port == 1 && device == DEVICE_LIGHTGUN {
        return match id {
            2 => 1,
            13 => 0,
            14 => -0x7fff,
            _ => 0,
        };
    }
    if port == 0 && device == DEVICE_MOUSE {
        return [7, 2, 1].get(id as usize).copied().unwrap_or(0);
    }
    (port == 0 && device == DEVICE_JOYPAD && observed().pressed == Some(id)) as i16
}

fn callbacks() {
    retro_set_environment(Some(env));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(batch));
    retro_set_input_poll(Some(poll));
    retro_set_input_state(Some(input));
}

fn ram() -> &'static [u8] {
    let p = retro_get_memory_data(SYSTEM_RAM);
    assert!(!p.is_null());
    // SAFETY: valid until unload; tests do not unload while borrowed.
    unsafe { std::slice::from_raw_parts(p.cast::<u8>(), retro_get_memory_size(SYSTEM_RAM)) }
}

#[test]
fn plays_smoke_rom_with_video_audio_and_achievement_support() {
    let _t = Test::new();
    callbacks();
    assert_eq!(observed().achievements, Some(true));
    retro_init();
    assert!(load(SMOKE));
    assert_eq!(observed().formats, 1 << FORMAT_XRGB8888);
    assert_eq!(observed().descriptors, 24);
    let mut av = MaybeUninit::<AvInfo>::uninit();
    // SAFETY: writable output object.
    let av = unsafe {
        retro_get_system_av_info(av.as_mut_ptr());
        av.assume_init()
    };
    assert!((av.timing.fps - 59.92).abs() < 0.01);
    assert!((av.timing.sample_rate - 53267.0).abs() < 1.0);
    for _ in 0..60 {
        retro_run();
    }
    let o = observed();
    assert_eq!((o.videos, o.width, o.height, o.pitch), (60, 320, 224, 1280));
    assert!(o.lit_pixels >= 320 * 8, "lit {}", o.lit_pixels);
    let expected = 60.0 * av.timing.sample_rate / av.timing.fps;
    assert!(
        (o.audio_frames as f64 - expected).abs() < 4.0,
        "{}",
        o.audio_frames
    );
    assert!(o.loud > 0);
    drop(o);
    assert_eq!(retro_get_memory_size(SYSTEM_RAM), 0x10000);
    assert_eq!(retro_get_memory_size(SAVE_RAM), 0x10000);
    assert_eq!(retro_get_region(), 0);
    // RA address $0000 is the low byte of the word at $FF0000 (GPGX layout).
    let vblanks = u16::from_le_bytes([ram()[0], ram()[1]]);
    assert!((58..=60).contains(&vblanks), "{vblanks}");
}

/// Extend the local smoke cartridges' controller loops. Pressing Right
/// blanks the screen and mutes PSG tone 0 in the same VBlank. Replay the
/// same state with and without input to measure both callback onsets.
#[test]
fn input_changes_picture_and_sound_on_the_same_frame() {
    let _t = Test::new();
    callbacks();
    observed().capture_frame = true;
    retro_init();
    for (bytes, path) in [
        (SMOKE, c"cue.md"),
        (
            include_bytes!("../../tests/roms/sms_smoke.bin").as_slice(),
            c"cue.sms",
        ),
        (
            include_bytes!("../../tests/roms/gg_smoke.bin").as_slice(),
            c"cue.gg",
        ),
        (
            include_bytes!("../../tests/roms/sg_smoke.bin").as_slice(),
            c"cue.sg",
        ),
    ] {
        let mut rom = bytes.to_vec();
        if bytes == SMOKE {
            // Replace STOP / BRA.S with JMP $1000. D0 holds TH-high pad 1.
            assert_eq!(&rom[0x358..0x35e], &[0x4e, 0x72, 0x20, 0, 0x60, 0xca]);
            rom[0x358..0x35e].copy_from_slice(&[0x4e, 0xf9, 0, 0, 0x10, 0]);
            let code = [
                0x08, 0x00, 0, 3, 0x66, 12, // btst #3,d0 / bne.s stop
                0x13, 0xfc, 0, 0x9f, 0, 0xc0, 0, 0x11, // PSG
                0x32, 0xbc, 0x81, 0x34, // move.w #$8134,(a1)
                0x4e, 0x72, 0x20, 0, 0x4e, 0xf9, 0, 0, 3, 0x28, // stop / jmp main
            ];
            rom[0x1000..0x1000 + code.len()].copy_from_slice(&code);
        } else {
            let at = rom
                .windows(9)
                .position(|v| v == [0xdb, 0xdc, 0x2f, 0x32, 1, 0xc0, 0x76, 0x18, 0xf7])
                .unwrap();
            let [lo, hi] = (at as u16).to_le_bytes();
            // Replace HALT / JR with JP $400. A holds active-high pad 1.
            rom[at + 6..at + 9].copy_from_slice(&[0xc3, 0, 4]);
            let code = [
                0xe6, 8, 0x28, 12, // and 8 / jr z,halt
                0x3e, 0x9f, 0xd3, 0x7f, // PSG
                0x3e, 0xa0, 0xd3, 0xbf, 0x3e, 0x81, 0xd3, 0xbf, // R1
                0x76, 0xc3, lo, hi, // halt / jp loop
            ];
            rom[0x400..0x400 + code.len()].copy_from_slice(&code);
        }
        for region in ["ntsc-u", "pal"] {
            set_option("blastcore_region_detect", region);
            observed().pressed = None;
            assert!(load_path(&rom, Some(path)));
            let t = av_info().timing;
            assert_eq!(t.fps < 55.0, region == "pal", "{path:?} {region}");
            let before = observed().audio_frames;
            for f in 1..=12 {
                retro_run();
                let frames = observed().audio_frames - before;
                assert!((frames as f64 - f as f64 * t.sample_rate / t.fps).abs() <= 2.0);
                observed().audio_samples.clear();
            }
            let mut state = vec![0; retro_serialize_size()];
            assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
            let capture = || {
                observed().audio_samples.clear();
                retro_run();
                let o = observed();
                (o.frame.clone(), o.audio_samples.clone())
            };
            // Take both branches from a restored state so a load
            // transient cannot be mistaken for a response to input.
            assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
            let reference = [capture(), capture(), capture()];
            assert!(reference[0].1.iter().any(|&x| x != 0));
            assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
            observed().pressed = Some(7);
            let pressed = [capture(), capture(), capture()];
            for (idle, active) in reference.iter().zip(&pressed) {
                assert!(!active.0.is_empty() && !active.1.is_empty());
                assert_eq!(idle.0.len(), active.0.len());
                assert_eq!(idle.1.len(), active.1.len());
            }
            let first_video = (0..3).find(|&i| reference[i].0 != pressed[i].0);
            let first_audio = (0..3).find(|&i| reference[i].1 != pressed[i].1);
            assert_eq!(first_video, Some(0), "{path:?} {region} picture");
            assert_eq!(first_audio, first_video, "{path:?} {region} sound");
            retro_unload_game();
        }
    }
}

#[test]
fn rgb565_fallback_input_and_serialization() {
    let _t = Test::new();
    observed().reject_xrgb = true;
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    assert_eq!(
        observed().formats,
        1 << FORMAT_XRGB8888 | 1 << FORMAT_RGB565
    );
    retro_run();
    retro_run();
    assert_eq!(observed().pitch, 640);
    observed().pressed = Some(3); // RetroPad Start -> Genesis Start.
    retro_run();
    retro_run();
    assert_eq!(ram()[2 ^ 1] & 0x3f, 0x13);
    let size = retro_serialize_size();
    assert!(size > 0x10000);
    let mut state = vec![0u8; size];
    assert!(!retro_serialize(state.as_mut_ptr().cast(), size - 1));
    assert!(retro_serialize(state.as_mut_ptr().cast(), size));
    retro_run();
    let after: Vec<u8> = ram().to_vec();
    assert!(retro_unserialize(state.as_ptr().cast(), size));
    retro_run();
    assert_eq!(ram(), &after[..]);
    let mut bad = state.clone();
    bad[0] ^= 0xff;
    assert!(!retro_unserialize(bad.as_ptr().cast(), size));
}

#[test]
fn lifecycle_rejects_invalid_content_and_null_callbacks_are_safe() {
    let _t = Test::new();
    assert!(!load(SMOKE), "load before init");
    retro_init();
    // SAFETY: null is explicitly handled.
    assert!(!unsafe { retro_load_game(ptr::null()) });
    assert!(!load(&SMOKE[..0x100]));
    assert!(retro_get_memory_data(SYSTEM_RAM).is_null());
    assert!(load(SMOKE));
    retro_run();
    retro_reset();
    retro_run();
    retro_set_controller_port_device(0, 0x101);
    retro_cheat_reset();
    // SAFETY: null is explicitly handled.
    unsafe { retro_cheat_set(0, true, ptr::null()) };
    assert!(!retro_load_game_special(0, ptr::null(), 0));
    assert_eq!(retro_get_memory_size(SYSTEM_RAM), 0);
    assert!(load(SMOKE));
    retro_unload_game();
    assert!(retro_get_memory_data(SYSTEM_RAM).is_null());
    retro_run();
}

#[test]
fn master_system_game_gear_and_sg1000_load_by_extension() {
    let _t = Test::new();
    callbacks();
    retro_init();
    type Case = (
        &'static [u8],
        &'static std::ffi::CStr,
        (c_uint, c_uint),
        usize,
    );
    let cases: [Case; 3] = [
        (
            include_bytes!("../../tests/roms/sms_smoke.bin"),
            c"/roms/smoke.SMS",
            (256, 192),
            0x8000,
        ),
        (
            include_bytes!("../../tests/roms/gg_smoke.bin"),
            c"smoke.gg",
            (160, 144),
            0x8000,
        ),
        (
            include_bytes!("../../tests/roms/sg_smoke.bin"),
            c"smoke.sg",
            (256, 192),
            0,
        ),
    ];
    for (rom, path, (w, h), sram) in cases {
        assert!(load_path(rom, Some(path)), "{path:?}");
        let mut av = MaybeUninit::<AvInfo>::uninit();
        // SAFETY: writable output object.
        let av = unsafe {
            retro_get_system_av_info(av.as_mut_ptr());
            av.assume_init()
        };
        assert_eq!((av.geometry.base_width, av.geometry.base_height), (w, h));
        assert!((av.timing.fps - 59.92).abs() < 0.01);
        assert!((av.timing.sample_rate - 44744.0).abs() < 1.0);
        observed().audio_frames = 0;
        for _ in 0..60 {
            retro_run();
        }
        let o = observed();
        assert_eq!((o.width, o.height), (w, h));
        assert!(o.lit_pixels > 0 && o.loud > 0, "{path:?}");
        assert!((o.audio_frames as f64 - 60.0 * av.timing.sample_rate / av.timing.fps).abs() < 8.0);
        drop(o);
        // GPGX/RA: 8 KiB on SMS/GG, 1 KiB on SG-1000.
        let ram_size = if sram == 0 { 0x400 } else { 0x2000 };
        assert_eq!(retro_get_memory_size(SYSTEM_RAM), ram_size);
        assert_eq!(retro_get_memory_size(SAVE_RAM), sram);
        // The Master System starts with the BIOS port $3E value at $C000.
        let base = if sram != 0 && w == 256 { 0xa8 } else { 0 };
        let irqs = ram()[0].wrapping_sub(base);
        assert!((58..=60).contains(&irqs), "{path:?} {irqs}");
        let size = retro_serialize_size();
        let mut state = vec![0u8; size];
        assert!(retro_serialize(state.as_mut_ptr().cast(), size));
        assert!(retro_unserialize(state.as_ptr().cast(), size));
        retro_unload_game();
    }
}

#[test]
fn sega_cd_image_boots_bios_from_system_directory() {
    let _t = Test::new();
    callbacks();
    assert_eq!(
        observed().overrides,
        [
            ("cue|iso|m3u".to_owned(), true, false),
            ("bin|md|gen|smd|sms|gg|sg|sc".to_owned(), false, false),
        ],
        "path-only discs and temporary cartridge buffers"
    );
    retro_init();
    let dir = SYSTEM_DIR.to_str().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    let cue = std::ffi::CString::new(format!("{dir}/game.cue")).unwrap();
    assert!(!load_path(&[0; 0x200], Some(&cue)), "missing disc and BIOS");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        format!("{dir}/bios_CD_U.bin"),
        include_bytes!("../../tests/roms/scd_boot.bin"),
    )
    .unwrap();
    let mut iso = vec![0u8; 16 * 2048];
    iso[..14].copy_from_slice(b"SEGADISCSYSTEM");
    iso[0x150..0x15d].copy_from_slice(b"CORPSE KILLER");
    iso[0x1f0] = b'U';
    std::fs::write(format!("{dir}/game.iso"), iso).unwrap();
    assert!(!load_path(&[0; 0x200], Some(&cue)), "missing cue");
    std::fs::write(
        format!("{dir}/game.cue"),
        "FILE \"game.iso\" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n",
    )
    .unwrap();
    // A frontend that honours the override passes the path alone.
    let iso_path = std::ffi::CString::new(format!("{dir}/game.iso")).unwrap();
    assert!(load_path(&[], Some(&iso_path)), "ISO by path");
    retro_unload_game();
    assert!(load_path(&[0; 0x200], Some(&cue)));
    for _ in 0..60 {
        retro_run();
    }
    let o = observed();
    assert_eq!((o.width, o.height), (256, 224));
    assert!(o.loud > 0, "PCM reaches the mix");
    drop(o);
    assert_eq!(
        [ram()[0x11], ram()[0x10]],
        [0xca, 0xfe],
        "sub-CPU wrote word RAM"
    );
    let maps = std::mem::take(&mut observed().maps);
    let spans: Vec<_> = maps.iter().map(|m| (m.0, m.1)).collect();
    assert_eq!(
        spans,
        [
            (0xff_0000, 0x1_0000),
            (0x8002_0000, 0x8_0000),
            (0x20_0000, 0x4_0000)
        ],
        "GPGX Sega CD memory map"
    );
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("Sega CD session");
        };
        assert_eq!(g.hw.io.gun, Gun::Menacer);
        assert_eq!(g.hw.io.gun_profile, Some((Gun::Menacer, (64, -8))));
        let scd = g.hw.scd.as_ref().unwrap();
        for (&(_, len, ptr), src) in maps[1..].iter().zip([&scd.hw.prg, &scd.hw.word]) {
            // SAFETY: descriptors point at session-owned mirrors of `len` bytes.
            let mirror = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
            assert!(src.iter().any(|&b| b != 0));
            assert!(
                (0..len).all(|i| mirror[i ^ 1] == src[i]),
                "RA mirror is word-swapped"
            );
        }
    }
    let size = retro_serialize_size();
    let mut state = vec![0u8; size];
    assert!(retro_serialize(state.as_mut_ptr().cast(), size));
    assert!(retro_unserialize(state.as_ptr().cast(), size));
    retro_unload_game();
}

#[test]
fn mega_mouse_port_device_reads_frontend_mouse() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    retro_set_controller_port_device(0, DEVICE_MEGA_MOUSE);
    retro_run();
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("Genesis session");
        };
        let io = &g.hw.io;
        assert_eq!(
            (io.mouse, io.mouse_xy[0], io.buttons[0]),
            ([true, false], (7, -2), button::B)
        );
    }
    set_option("blastcore_invert_mouse", "enabled");
    retro_run();
    {
        let core = core();
        let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(
            (g.hw.io.mouse_xy[0], g.hw.io.buttons[0]),
            ((7, 2), button::B)
        );
    }
    retro_set_controller_port_device(0, DEVICE_JOYPAD);
    retro_run();
    retro_unload_game();
}

#[test]
fn joypad_masks_and_legacy_buttons_route_the_same_inputs() {
    unsafe extern "C" fn buttons(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
        observed().inputs.push((port, device, id));
        let bits = [
            0x8c1b_u16, 0x0104, 0x0020, 0x0080, 0x0200, 0x0040, 0x0100, 0x0001,
        ];
        let raw = bits.get(port as usize).copied().unwrap_or_default();
        match id {
            JOYPAD_MASK => raw as i16,
            0..16 => (raw >> id & 1) as i16,
            _ => 0,
        }
    }
    let _t = Test::new();
    for masks in [false, true] {
        observed().masks = masks;
        callbacks();
        retro_set_input_state(Some(buttons));
        retro_init();
        assert!(load(SMOKE));
        let run = |users: usize| {
            observed().inputs.clear();
            retro_run();
            let o = observed();
            let calls = if masks { 1 } else { PAD_MAP.len() };
            assert_eq!(o.inputs.len(), users * calls);
            for (i, &(port, device, id)) in o.inputs.iter().enumerate() {
                assert_eq!((port, device), ((i / calls) as u32, DEVICE_JOYPAD));
                assert_eq!(id == JOYPAD_MASK, masks);
            }
        };
        let expected = [
            button::UP | button::A | button::B | button::START | button::X | button::Z,
            button::C | button::MODE,
            button::DOWN,
            button::RIGHT,
            button::Y,
            button::LEFT,
            button::C,
            button::B,
        ];
        run(2);
        {
            let c = core();
            let Machine::Md(g) = &c.session.as_ref().unwrap().machine else {
                unreachable!()
            };
            assert_eq!(g.hw.io.buttons, expected[..2]);
            assert!(g.audio.is_empty() && g.audio.capacity() >= 1700);
        }
        retro_set_controller_port_device(0, DEVICE_TEAM_PLAYER);
        retro_set_controller_port_device(1, DEVICE_TEAM_PLAYER);
        run(8);
        {
            let c = core();
            let Machine::Md(g) = &c.session.as_ref().unwrap().machine else {
                unreachable!()
            };
            assert_eq!(g.hw.io.tap_pads, expected);
        }
        retro_set_controller_port_device(0, DEVICE_ACTIVATOR);
        retro_set_controller_port_device(1, DEVICE_NONE);
        retro_run();
        {
            let c = core();
            let Machine::Md(g) = &c.session.as_ref().unwrap().machine else {
                unreachable!()
            };
            assert_eq!(
                g.hw.io.buttons,
                [0x8c1b, 0],
                "retain the signed mask's top bit"
            );
        }
        retro_deinit();
    }
}

#[test]
fn unplugging_an_sms_pad_stops_input_without_renumbering_the_other_port() {
    let _t = Test::new();
    observed().masks = true;
    callbacks();
    unsafe extern "C" fn held(port: c_uint, _: c_uint, _: c_uint, _: c_uint) -> i16 {
        if port == 0 { 1 << 3 } else { 1 << 8 }
    }
    retro_set_input_state(Some(held));
    retro_init();
    assert!(load_path(
        include_bytes!("../../tests/roms/sms_smoke.bin"),
        Some(c"test.sms")
    ));
    for (device, pressed) in [
        (DEVICE_JOYPAD, button::START),
        (DEVICE_NONE, 0),
        (DEVICE_JOYPAD, button::START),
    ] {
        retro_set_controller_port_device(0, device);
        retro_run();
        let c = core();
        let Machine::Ms(m) = &c.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(m.hw.buttons, [pressed, button::C]);
        assert!(m.audio.is_empty() && m.audio.capacity() > 0);
    }
}

#[test]
fn team_player_routes_frontend_users_to_multitap_pads() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    retro_set_controller_port_device(0, DEVICE_TEAM_PLAYER);
    observed().pressed = Some(3);
    retro_run();
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("Genesis session");
        };
        let io = &g.hw.io;
        assert_eq!(
            (io.tap, io.tap_pads[0]),
            ([Tap::TeamPlayer, Tap::None], button::START)
        );
    }
    retro_set_controller_port_device(1, DEVICE_WAYPLAY);
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("Genesis session");
        };
        assert_eq!(g.hw.io.tap, [Tap::WayPlay; 2]);
    }
    retro_unload_game();
}

#[test]
fn menacer_on_port_b_reads_frontend_lightgun() {
    let _t = Test::new();
    callbacks();
    retro_init();
    set_option("blastcore_gun_input", "lightgun");
    assert!(load(SMOKE));
    retro_set_controller_port_device(1, DEVICE_MENACER);
    // The CPU leaves reset late in frame 1 and the ROM selects H40 in frame
    // 2, so frame 3 is the first to map the pointer onto 320 pixels.
    for _ in 0..3 {
        retro_run();
    }
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("Genesis session");
        };
        let io = &g.hw.io;
        let w = g.hw.vdp.width as i16;
        assert_eq!(
            (io.gun, io.gun_xy[0], io.gun_buttons[0]),
            (Gun::Menacer, (w / 2, 0), button::A)
        );
    }
    retro_set_controller_port_device(1, DEVICE_JOYPAD);
    retro_unload_game();
}

unsafe extern "C" fn touch_input(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
    if device == DEVICE_LIGHTGUN && id == 15 {
        return 1; // Both native guns are off screen.
    }
    if device != DEVICE_POINTER {
        return 0;
    }
    match (port, id) {
        (0, 0 | 1) => -0x7fff, // Phaser at top left
        (2, 0 | 1) => 0x7fff,  // second Justifier at bottom right
        (_, 2) => 1,           // contact
        (_, 3) => [4, 2, 3].get(port as usize).copied().unwrap_or(0),
        _ => 0, // first Justifier at centre
    }
}

#[test]
fn touchscreen_justifiers_draw_both_cursors_at_filtered_aim_points() {
    let _t = Test::new();
    callbacks();
    retro_set_input_state(Some(touch_input));
    retro_init();
    let mut rom = SMOKE.to_vec();
    let title = b"LETHAL  ENFORCERS II  GUN FIGHTERS";
    rom[0x150..0x150 + title.len()].copy_from_slice(title);
    set_option("blastcore_gun_cursor", "enabled");
    set_option("blastcore_blargg_ntsc_filter", "rgb");
    // Frontend omits gun_input, selecting the GPGX touchscreen fallback.
    assert!(load(&rom));
    for _ in 0..3 {
        retro_run();
    }
    {
        let core = core();
        let s = core.session.as_ref().unwrap();
        let Machine::Md(g) = &s.machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun, Gun::Justifiers);
        assert_eq!(g.hw.io.gun_profile, Some((Gun::Justifiers, (24, 0))));
        assert_eq!(g.hw.io.gun_xy, [(160, 112), (320, 224)]);
        assert_eq!(
            g.hw.io.gun_buttons,
            [button::A | button::B, button::A | button::START]
        );
        let (w, h, _) = s.geometry;
        assert_eq!((w, h), (640, 224));
        let pixel = |x, y| s.packed[y * w + x];
        assert_eq!(pixel(320, 112), 0xffffff);
        assert_eq!(pixel(321, 112), 0x0000ff);
        assert_eq!(pixel(w - 1, h - 1), 0xffffff);
        assert_eq!(pixel(w - 2, h - 1), 0xff0000);
        assert_ne!(g.hw.vdp.frame[112 * MAX_W + 161], 0x0000ff);
    }
    set_option("blastcore_gun_input", "lightgun");
    set_option("blastcore_blargg_ntsc_filter", "disabled");
    retro_run();
    {
        let core = core();
        let s = core.session.as_ref().unwrap();
        let Machine::Md(g) = &s.machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun_xy, [(-1000, -1000); 2]);
        assert_eq!(g.hw.io.gun_buttons, [0; 2]);
    }
    // A subsequent frontend choice also survives an option-driven reload.
    retro_set_controller_port_device(1, DEVICE_PAD3);
    set_option("blastcore_region_detect", "pal");
    retro_run();
    let core = core();
    let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
        unreachable!()
    };
    assert_eq!(g.hw.io.gun, Gun::None);
    assert_eq!(g.hw.io.gun_profile, Some((Gun::Justifiers, (24, 0))));
}

#[test]
fn touchscreen_phaser_aims_at_the_cropped_picture() {
    let _t = Test::new();
    callbacks();
    retro_set_input_state(Some(touch_input));
    retro_init();
    observed().reject_xrgb = true;
    set_option("blastcore_left_border", "left & right borders");
    set_option("blastcore_gun_cursor", "enabled");
    set_option("blastcore_gun_input", "touchscreen");
    assert!(load_path(
        include_bytes!("../../tests/roms/sms_smoke.bin"),
        Some(c"gun.sms")
    ));
    retro_set_controller_port_device(0, DEVICE_PHASER);
    retro_run();
    retro_run();
    {
        let mut core = core();
        let Machine::Ms(m) = &mut core.session.as_mut().unwrap().machine else {
            unreachable!()
        };
        m.hw.vdp.regs[0] |= 0x20;
    }
    retro_run();
    let core = core();
    let s = core.session.as_ref().unwrap();
    let Machine::Ms(m) = &s.machine else {
        unreachable!()
    };
    assert_eq!(m.hw.gun_xy[0], (8, 0));
    assert_eq!(m.hw.buttons[0], button::A | button::C);
    assert_eq!(s.geometry.0, 240);
    assert_eq!(s.video[..2], 0xffffu16.to_ne_bytes());
    assert_eq!(s.video[2..4], 0x001fu16.to_ne_bytes());
}

#[test]
fn core_options_are_declared_through_both_option_apis() {
    let _t = Test::new();
    for version in [0, 2] {
        observed().version = version;
        observed().declared.clear();
        retro_set_environment(Some(env));
        assert_eq!(core().legacy_options.is_some(), version == 0);
        let declared = std::mem::take(&mut observed().declared);
        let keys: Vec<_> = declared.iter().map(|(k, _)| k.as_str()).collect();
        let expected: Vec<_> = options::keys().map(|k| k.to_str().unwrap()).collect();
        assert_eq!(keys, expected, "options API version {version}");
        for (key, values) in &declared {
            let key = std::ffi::CString::new(key.as_str()).unwrap();
            let want: Vec<_> = options::values(&key)
                .iter()
                .map(|v| v.to_str().unwrap())
                .collect();
            assert_eq!(values, &want.join("|"), "{key:?}, API version {version}");
        }
        // RetroPal's Console Options registry and the values it sets
        // (docs/RETROPAL.md).
        let has = |key: &str, value: &str| {
            declared
                .iter()
                .any(|(k, v)| k == key && v.split('|').any(|x| x == value))
        };
        for (key, value) in [
            ("blastcore_region_detect", "ntsc-u"),
            ("blastcore_region_detect", "pal"),
            ("blastcore_region_detect", "ntsc-j"),
            ("blastcore_aspect_ratio", "NTSC PAR"),
            ("blastcore_aspect_ratio", "PAL PAR"),
            ("blastcore_aspect_ratio", "4:3"),
            ("blastcore_aspect_ratio", "Uncorrected"),
            ("blastcore_no_sprite_limit", "enabled"),
            ("blastcore_lcd_filter", "enabled"),
            ("blastcore_render", "single field"),
            ("blastcore_render", "double field"),
            ("blastcore_ym2413", "auto"),
            ("blastcore_ym2413", "enabled"),
            ("blastcore_ym2413", "disabled"),
            ("blastcore_blargg_ntsc_filter", "composite"),
            ("blastcore_blargg_ntsc_filter", "svideo"),
            ("blastcore_frameskip", "auto"),
            ("blastcore_frameskip_threshold", "45"),
            ("blastcore_system_hw", "game gear"),
            ("blastcore_system_hw", "master system"),
            ("blastcore_system_hw", "mega drive / genesis"),
            ("blastcore_system_hw", "sg-1000 II"),
            ("blastcore_left_border", "disabled"),
            ("blastcore_gg_extra", "disabled"),
            ("blastcore_gun_input", "lightgun"),
            ("blastcore_gun_input", "touchscreen"),
            ("blastcore_gun_cursor", "enabled"),
            ("blastcore_invert_mouse", "enabled"),
        ] {
            assert!(has(key, value), "{key}={value}, API version {version}");
        }
    }
}

#[test]
fn region_and_timing_options_rebuild_the_machine_and_keep_saves() {
    let _t = Test::new();
    callbacks();
    set_option("blastcore_region_detect", "pal");
    retro_init();
    let mut frontend_buffer = SMOKE.to_vec();
    assert!(load(&frontend_buffer));
    // A frontend may reclaim the original data immediately, including
    // before the first run, reset and later region changes.
    frontend_buffer.fill(0);
    drop(frontend_buffer);
    retro_reset();
    assert_eq!(retro_get_region(), 1);
    assert!((av_info().timing.fps - 49.70).abs() < 0.01);
    let sram = retro_get_memory_data(SAVE_RAM);
    assert!(!sram.is_null());
    // SAFETY: the battery save is at least 64 KiB.
    unsafe { *sram.cast::<u8>().add(1) = 0x5a };
    retro_run();
    set_option("blastcore_region_detect", "ntsc-u");
    retro_run();
    assert_eq!(retro_get_region(), 0);
    let av = observed().av.clone();
    assert_eq!(av.len(), 1, "one SET_SYSTEM_AV_INFO for the new timing");
    assert!((av[0] - 59.92).abs() < 0.01);
    assert_eq!(retro_get_memory_data(SAVE_RAM), sram, "same battery buffer");
    // SAFETY: as above.
    assert_eq!(unsafe { *sram.cast::<u8>().add(1) }, 0x5a);
    set_option("blastcore_vdp_mode", "50hz");
    retro_run();
    assert_eq!(retro_get_region(), 1);
    for _ in 0..30 {
        retro_run();
    }
    assert!(observed().lit_pixels > 0, "the rebuilt machine still plays");
}

#[test]
fn aspect_ratio_option_follows_gpgx() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    for _ in 0..3 {
        retro_run();
    }
    let g = av_info().geometry;
    let (w, h) = (g.base_width as f32, g.base_height as f32);
    // NTSC: 135/11 MHz sampling against the 53.693175 MHz / (8 or 10) dot clock.
    let dot = 53_693_175.0 / if w == 320.0 { 8.0 } else { 10.0 };
    let par = (135_000_000.0 / 11.0) / dot * w as f64 / (h as f64 * 2.0);
    assert!(
        (g.aspect_ratio as f64 - par).abs() < 1e-4,
        "{}",
        g.aspect_ratio
    );
    for (value, expected) in [
        ("4:3", 4.0 / 3.0),
        ("Uncorrected", w / h),
        (
            "PAL PAR",
            (14_750_000.0 / dot * w as f64 / (h as f64 * 2.0)) as f32,
        ),
    ] {
        set_option("blastcore_aspect_ratio", value);
        retro_run();
        let last = *observed().geometry.last().unwrap();
        assert!((last.2 - expected).abs() < 1e-4, "{value}: {last:?}");
        assert!((av_info().geometry.aspect_ratio - expected).abs() < 1e-4);
    }
}

#[test]
fn frameskip_and_disabled_video_present_no_pixels() {
    let _t = Test::new();
    callbacks();
    set_option("blastcore_frameskip", "manual");
    set_option("blastcore_frameskip_threshold", "45");
    retro_init();
    assert!(load(SMOKE));
    let status = observed()
        .buffer_status
        .expect("audio buffer callback registered");
    retro_run();
    // Six 16.7 ms frames, rounded up to 32 ms.
    assert_eq!(observed().latency, Some(128));
    // SAFETY: the callback the core registered.
    unsafe { status(true, 10, false) };
    retro_run();
    assert_eq!(observed().dupes, 1, "occupancy 10% < 45%");
    // SAFETY: as above.
    unsafe { status(true, 80, false) };
    retro_run();
    assert_eq!(observed().dupes, 1);
    let drawing = || match core().session.as_ref().map(|s| &s.machine) {
        Some(Machine::Md(g)) => !g.hw.vdp.skip_render,
        _ => unreachable!(),
    };
    assert!(drawing());
    observed().av_flags = Some(2);
    retro_run();
    assert_eq!(observed().dupes, 2, "the frontend disabled video");
    assert!(!drawing(), "a skipped frame is run without drawing");
    observed().av_flags = Some(3);
    // SAFETY: as above.
    unsafe { status(true, 0, true) };
    for _ in 0..70 {
        retro_run();
    }
    assert_eq!(
        observed().dupes,
        2 + 69,
        "one frame in 61 is drawn regardless"
    );
    set_option("blastcore_frameskip", "disabled");
    retro_run();
    assert!(drawing());
    assert!(observed().buffer_status.is_none(), "reporting turned off");
    let before = observed().dupes;
    retro_run();
    assert_eq!(observed().dupes, before);
}

#[test]
fn foreign_states_are_rejected_and_replays_are_deterministic() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    for _ in 0..30 {
        retro_run();
    }
    let size = retro_serialize_size();
    let state = |size: usize| {
        let mut s = vec![0u8; size];
        assert!(retro_serialize(s.as_mut_ptr().cast(), size));
        s
    };
    let start = state(size);
    // A Genesis Plus GX state starts with its own signature.
    let mut foreign = vec![0xa5u8; size + 0x1000];
    foreign[..16].copy_from_slice(b"GENPLUS-GX 1.7.5");
    assert!(!retro_unserialize(foreign.as_ptr().cast(), foreign.len()));
    let junk: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
    assert!(!retro_unserialize(junk.as_ptr().cast(), junk.len()));
    assert_eq!(state(size), start, "a rejected state changes nothing");
    let play = || {
        for frame in 0..90 {
            observed().pressed = (frame % 20 < 5).then_some(3);
            retro_run();
        }
        observed().pressed = None;
        state(size)
    };
    let first = play();
    assert!(retro_unserialize(start.as_ptr().cast(), size));
    assert_eq!(
        play(),
        first,
        "same inputs from the same state give the same state"
    );
    assert_eq!(
        retro_serialize_size(),
        size,
        "state size is fixed for the game"
    );
}

#[test]
fn lcd_ghosting_keeps_80_percent_of_a_darkening_channel() {
    let mut frame = vec![0u32; MAX_W * 2];
    frame[0] = 0x00ff_ff00;
    let mut prev = Vec::new();
    ghost_into(&frame, MAX_W, 2, 1, &mut prev);
    assert_eq!(prev[0], 0x00ff_ff00);
    frame[0] = 0x0000_00ff;
    ghost_into(&frame, MAX_W, 2, 1, &mut prev);
    // Red and green fall from 255 and keep 204/256 of it; blue rises at once.
    assert_eq!(prev[0], 0x00cb_cbff);
}

#[test]
fn cheats_rewrite_ram_each_frame_and_survive_a_rebuild() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    retro_run();
    // The smoke ROM counts VBlanks in the word at $FF0000.
    let count = || u16::from_le_bytes([ram()[0], ram()[1]]);
    let set = |index: c_uint, enabled: bool, code: &std::ffi::CStr| {
        // SAFETY: a NUL-terminated string that outlives the call.
        unsafe { retro_cheat_set(index, enabled, code.as_ptr()) }
    };
    set(0, true, c"FF0000:1234");
    for _ in 0..3 {
        retro_run();
    }
    assert!((0x1234..=0x1235).contains(&count()), "{:04x}", count());
    // Same index: replaced. A byte code writes only the byte it names.
    set(0, true, c"ff0001:77");
    for _ in 0..3 {
        retro_run();
    }
    assert!((0x1277..=0x1278).contains(&count()), "{:04x}", count());
    set(0, false, c"ff0001:77");
    let before = count();
    retro_run();
    retro_run();
    assert_eq!(count(), before + 2, "disabled cheats stop writing");

    let header = || match &core().session.as_ref().expect("loaded").machine {
        Machine::Md(g) => [g.hw.cart.rom[0x120], g.hw.cart.rom[0x121]],
        Machine::Ms(_) => unreachable!("Mega Drive fixture"),
    };
    let original = header();
    set(1, true, c"000120:4E71");
    assert_eq!(header(), [0x4e, 0x71]);
    set_option("blastcore_region_detect", "pal");
    retro_run();
    assert_eq!(retro_get_region(), 1, "rebuilt for PAL");
    assert_eq!(
        header(),
        [0x4e, 0x71],
        "ROM codes survive a machine rebuild"
    );
    set(1, true, c"not a code");
    assert_eq!(header(), original, "an invalid code removes the cheat");
    set(1, true, c"000120:4E71");
    retro_cheat_reset();
    assert_eq!(header(), original);
}

#[test]
fn ntsc_option_updates_video_pitch_and_preserves_display_aspect() {
    let _t = Test::new();
    callbacks();
    retro_init();
    assert!(load(SMOKE));
    for _ in 0..3 {
        retro_run();
    }
    let aspect = av_info().geometry.aspect_ratio;
    for (mode, width) in [
        ("composite", 640),
        ("monochrome", 640),
        ("svideo", 640),
        ("rgb", 640),
        ("disabled", 320),
    ] {
        set_option("blastcore_blargg_ntsc_filter", mode);
        retro_run();
        let g = av_info().geometry;
        let o = observed();
        assert_eq!((o.width, o.pitch), (width, width as usize * 4));
        assert_eq!((g.base_width, g.aspect_ratio), (width, aspect));
    }
}

#[test]
fn phase5_retired_mem_devices_reset_and_padded_legacy_state() {
    let _t = Test::new();
    callbacks();
    retro_init();

    // 1) Switching SMS -> SG-1000 shrinks RAM and drops SRAM, parking old buffers safely.
    let sms_rom = include_bytes!("../../tests/roms/sms_smoke.bin");
    assert!(load_path(sms_rom, Some(c"smoke.sms")));
    let old_ram = retro_get_memory_data(SYSTEM_RAM) as *const u8;
    let old_sram = retro_get_memory_data(SAVE_RAM) as *const u8;
    assert_eq!(retro_get_memory_size(SYSTEM_RAM), 0x2000);
    assert_eq!(retro_get_memory_size(SAVE_RAM), 0x8000);
    set_option("blastcore_system_hw", "sg-1000");
    retro_run();
    assert_eq!(retro_get_memory_size(SYSTEM_RAM), 0x400);
    assert_eq!(retro_get_memory_size(SAVE_RAM), 0);
    // SAFETY: retired buffers stay alive until unload/deinit.
    let _ = unsafe { (*old_ram, *old_sram) };
    assert_eq!(core().session.as_ref().unwrap().retired_mem.len(), 2);

    // 2) SMS Master Tap on Port A + Pad on Port B reads Port B from user 4 (not user 1).
    set_option("blastcore_system_hw", "master system");
    retro_run();
    unsafe extern "C" fn tap_input(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
        if device == DEVICE_JOYPAD {
            if port == 1 && id == 0 {
                return 1; // user 1 = Master Tap slot 1 (Port A), NOT Port B
            }
            if port == 4 && id == 8 {
                return 1; // user 4 = Port B Pad button C
            }
        }
        0
    }
    retro_set_input_state(Some(tap_input));
    retro_set_controller_port_device(0, DEVICE_MASTER_TAP);
    retro_set_controller_port_device(1, DEVICE_JOYPAD);
    retro_run();
    {
        let core = core();
        let Some(Machine::Ms(m)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("SMS session");
        };
        assert_eq!(m.hw.tap_pads[1], button::B);
        assert_eq!(m.hw.buttons[1], button::C);
    }

    // 3) Mega Mouse clamps motion to -255..=255, maps wheeldown->A / middle->Start,
    //    and uses Port B's user slot (4) after Port A's Team Player; 4-Way Play survives
    //    Port B DEVICE_JOYPAD.
    assert!(load(SMOKE));
    unsafe extern "C" fn mouse_input(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
        if port == 4 && device == DEVICE_MOUSE {
            return match id {
                0 => 500, // clamped to 255
                1 => 400, // negated & clamped to -255
                5 => 1,   // WHEELDOWN -> A
                6 => 1,   // MIDDLE -> START
                _ => 0,
            };
        }
        0
    }
    retro_set_input_state(Some(mouse_input));
    retro_set_controller_port_device(0, DEVICE_TEAM_PLAYER);
    retro_set_controller_port_device(1, DEVICE_MEGA_MOUSE);
    retro_run();
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("MD session");
        };
        assert_eq!(g.hw.io.mouse_xy[1], (255, -255));
        assert_eq!(g.hw.io.buttons[1], button::A | button::START);
    }
    retro_set_controller_port_device(0, DEVICE_WAYPLAY);
    retro_set_controller_port_device(1, DEVICE_JOYPAD);
    {
        let core = core();
        let Some(Machine::Md(g)) = core.session.as_ref().map(|s| &s.machine) else {
            panic!("MD session");
        };
        assert_eq!(g.hw.io.tap, [Tap::WayPlay; 2]);
    }

    // 4) retro_reset clears LCD buffer; retro_unserialize accepts zero-padded shorter buffers.
    set_option("blastcore_lcd_filter", "enabled");
    retro_run();
    assert!(!core().session.as_ref().unwrap().lcd.is_empty());
    retro_reset();
    assert!(core().session.as_ref().unwrap().lcd.is_empty());
    let size = retro_serialize_size();
    let mut padded = vec![0u8; size + 64];
    assert!(retro_serialize(padded.as_mut_ptr().cast(), padded.len()));
    assert!(retro_unserialize(padded.as_ptr().cast(), padded.len()));
    // Shorter zero-padded legacy buffer (pretend state_size grew by 64 bytes).
    core().session.as_mut().unwrap().state_size = size + 64;
    assert!(retro_unserialize(padded.as_ptr().cast(), size + 64));
    retro_unload_game();
}

/// Authored Mega Drive Interlace Mode 2 pattern ROM.
///
/// Tile 1 (VRAM $0040, 8x16) puts distinct colours on rows 0..5:
///   row 0 (even) = red    ($000E -> 0xFF0000)
///   row 1 (odd)  = green  ($00E0 -> 0x00FF00)
///   row 2 (even) = yellow ($00EE -> 0xFFFF00)
///   row 3 (odd)  = blue   ($0E00 -> 0x0000FF)
///   row 4 (even) = cyan   ($0EE0 -> 0x00FFFF)
///   row 5 (odd)  = magenta($0E0E -> 0xFF00FF)
/// and Sprite 0 (Tile 2 at VRAM $0080) draws cyan on even row 16 and magenta
/// on odd row 17 at x = 16..23. VINT counts frames in $FF0000 and latches the
/// VDP status word (including ODD bit 4) into $FF0004. Pad 1 buttons switch
/// modes: Start -> progressive H40, A -> IM2 H32, B -> IM1 H40, C -> IM2 H40,
/// Up -> V30 (240/480 on PAL), Down -> V28 (224/448).
fn im2_pattern_rom(initial_r12: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x2000];
    let put32 =
        |buf: &mut [u8], addr: usize, v: u32| buf[addr..addr + 4].copy_from_slice(&v.to_be_bytes());
    let put16 =
        |buf: &mut [u8], addr: usize, v: u16| buf[addr..addr + 2].copy_from_slice(&v.to_be_bytes());

    put32(&mut rom, 0x00, 0x00FF_FE00);
    put32(&mut rom, 0x04, 0x0000_0200);
    for vec in 2..64usize {
        put32(&mut rom, vec * 4, 0x0000_1020);
    }
    put32(&mut rom, 30 * 4, 0x0000_1000); // Level 6 VINT

    rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
    rom[0x1F0..0x200].copy_from_slice(b"JUE             ");

    // VINT @ $1000: addq.w #1,($FF0000).l ; move.w ($C00004).l,($FF0004).l ; rte
    let vint: [u16; 9] = [
        0x5279, 0x00FF, 0x0000, 0x33F9, 0x00C0, 0x0004, 0x00FF, 0x0004, 0x4E73,
    ];
    for (i, &w) in vint.iter().enumerate() {
        put16(&mut rom, 0x1000 + i * 2, w);
    }
    put16(&mut rom, 0x1020, 0x4E73); // dummy rte

    let mut code = Vec::<u16>::new();
    let vdp_ctrl_w = |c: &mut Vec<u16>, w: u16| c.extend_from_slice(&[0x32BC, w]);
    let vdp_ctrl_l = |c: &mut Vec<u16>, v: u32| {
        c.extend_from_slice(&[0x22BC, (v >> 16) as u16, v as u16]);
    };
    let vdp_data_w = |c: &mut Vec<u16>, w: u16| c.extend_from_slice(&[0x30BC, w]);
    let vdp_data_l = |c: &mut Vec<u16>, v: u32| {
        c.extend_from_slice(&[0x20BC, (v >> 16) as u16, v as u16]);
    };

    code.extend_from_slice(&[0x46FC, 0x2700]); // move.w #$2700,sr
    code.extend_from_slice(&[0x43F9, 0x00C0, 0x0004]); // lea $C00004,a1
    code.extend_from_slice(&[0x41F9, 0x00C0, 0x0000]); // lea $C00000,a0

    for reg in [
        0x8004,
        0x8134,
        0x8230,
        0x832C,
        0x8407,
        0x856C,
        0x8700,
        0x8AFF,
        0x8B00,
        0x8C00 | u16::from(initial_r12),
        0x8D3F,
        0x8F02,
        0x9001,
        0x9100,
        0x9200,
    ] {
        vdp_ctrl_w(&mut code, reg);
    }

    // CRAM colours 0..6: black, red, green, blue, yellow, cyan, magenta.
    vdp_ctrl_l(&mut code, 0xC000_0000);
    for c in [0x0000, 0x000E, 0x00E0, 0x0E00, 0x00EE, 0x0EE0, 0x0E0E] {
        vdp_data_w(&mut code, c);
    }

    // Tile 1 at VRAM $0040 (64 bytes = 16 IM2 rows).
    vdp_ctrl_l(&mut code, 0x4040_0000);
    let tile1_rows: [u32; 16] = [
        0x1111_1111, // row 0 (even): red
        0x2222_2222, // row 1 (odd):  green
        0x4444_4444, // row 2 (even): yellow
        0x3333_3333, // row 3 (odd):  blue
        0x5555_5555, // row 4 (even): cyan
        0x6666_6666, // row 5 (odd):  magenta
        0x1111_1111,
        0x2222_2222,
        0x1111_1111,
        0x2222_2222,
        0x1111_1111,
        0x2222_2222,
        0x1111_1111,
        0x2222_2222,
        0x1111_1111,
        0x2222_2222,
    ];
    for r in tile1_rows {
        vdp_data_l(&mut code, r);
    }
    // Tile 2 at VRAM $0080 (sprite): even rows cyan, odd rows magenta.
    for row in 0..16 {
        vdp_data_l(
            &mut code,
            if row & 1 == 0 {
                0x5555_5555
            } else {
                0x6666_6666
            },
        );
    }

    // Plane A row 0 ($C000): 40 copies of Tile 1.
    vdp_ctrl_l(&mut code, 0x4000_0003);
    code.push(0x7013); // moveq #19,d0
    let fill_loop = code.len();
    vdp_data_l(&mut code, 0x0001_0001);
    let dbra_at = code.len();
    let disp = ((fill_loop as isize - (dbra_at as isize + 1)) * 2) as i16 as u16;
    code.extend_from_slice(&[0x51C8, disp]); // dbra d0,fill_loop

    // Sprite 0 at SAT $D800: IM2 Y = 256 + 16 (rows 16..31), X = 128 + 16, 1x1, Tile 2.
    vdp_ctrl_l(&mut code, 0x5800_0003);
    for w in [256 + 16, 0x0000, 0x0002, 128 + 16] {
        vdp_data_w(&mut code, w);
    }

    // PSG channel 0 tone so audio output is active.
    for b in [0x8Eu16, 0x0F, 0x90] {
        code.extend_from_slice(&[0x13FC, b, 0x00C0, 0x0011]);
    }
    // Pad 1 TH output, display on, interrupts enabled.
    code.extend_from_slice(&[0x13FC, 0x0040, 0x00A1, 0x0009]);
    vdp_ctrl_w(&mut code, 0x8174);
    code.extend_from_slice(&[0x46FC, 0x2000]); // move.w #$2000,sr

    // Main loop: read Pad 1 and switch modes when a button is held.
    let main_loop = code.len();
    code.extend_from_slice(&[0x13FC, 0x0040, 0x00A1, 0x0003, 0x4E71, 0x4E71]);
    code.extend_from_slice(&[0x1039, 0x00A1, 0x0003]); // move.b ($A10003).l,d0
    code.extend_from_slice(&[0x13FC, 0x0000, 0x00A1, 0x0003, 0x4E71, 0x4E71]);
    code.extend_from_slice(&[0x1239, 0x00A1, 0x0003]); // move.b ($A10003).l,d1
    code.extend_from_slice(&[0x13C0, 0x00FF, 0x0003]); // move.b d0,($FF0003).l
    code.extend_from_slice(&[0x13C1, 0x00FF, 0x0002]); // move.b d1,($FF0002).l

    // Active-low bit test: if clear, write `reg` to (a1).
    let mut on_btn = |reg_dn: u16, bit: u16, vdp_reg: u16| {
        code.extend_from_slice(&[0x0800 | reg_dn, bit]); // btst #bit,dN
        code.push(0x6604); // bne.s +4 (skip 4-byte move.w #imm,(a1))
        vdp_ctrl_w(&mut code, vdp_reg);
    };
    on_btn(1, 5, 0x8C81); // Start -> progressive H40
    on_btn(1, 4, 0x8C86); // A     -> IM2 H32
    on_btn(0, 4, 0x8C83); // B     -> IM1 H40
    on_btn(0, 5, 0x8C87); // C     -> IM2 H40
    on_btn(0, 0, 0x817C); // Up    -> V30 (240/480 on PAL)
    on_btn(0, 1, 0x8174); // Down  -> V28 (224/448)

    code.extend_from_slice(&[0x4E72, 0x2000]); // stop #$2000
    let bra_at = code.len();
    let back = ((main_loop as isize - (bra_at as isize + 1)) * 2) as i16 as u16;
    code.extend_from_slice(&[0x6000, back]); // bra.w main_loop

    assert!(0x200 + code.len() * 2 <= 0x1000, "code overlapped VINT");
    for (i, &w) in code.iter().enumerate() {
        put16(&mut rom, 0x200 + i * 2, w);
    }
    rom
}

fn video_size() -> (c_uint, c_uint) {
    let o = observed();
    (o.width, o.height)
}

fn xrgb_pixel(x: usize, y: usize) -> u32 {
    let o = observed();
    let i = y * o.pitch + x * 4;
    u32::from_ne_bytes(o.frame[i..i + 4].try_into().unwrap()) & 0x00ff_ffff
}

#[test]
fn double_field_interlace_weaves_both_field_orders_and_handles_mode_changes() {
    let _t = Test::new();
    callbacks();
    observed().capture_frame = true;
    set_option("blastcore_render", "double field");
    retro_init();
    let rom = im2_pattern_rom(0x87);
    assert!(load(&rom));
    assert_eq!(av_info().geometry.max_height, 480);

    // Frame 1 boots and sets R12 = $87 (IM2 latches at Frame 2 VBlank start).
    retro_run();
    assert_eq!(video_size(), (256, 192));

    // Frame 2: first interlaced field (even, odd=0). Seeds both rows cleanly.
    retro_run();
    assert_eq!(video_size(), (320, 448));
    assert_eq!(xrgb_pixel(4, 0), 0xff0000);
    assert_eq!(
        xrgb_pixel(4, 1),
        0xff0000,
        "first field seeds missing odd row"
    );
    assert_eq!(xrgb_pixel(4, 2), 0xffff00);
    assert_eq!(xrgb_pixel(4, 3), 0xffff00);

    // Frame 3: odd field (odd=1). Now both fields are present in even->odd order.
    retro_run();
    assert_eq!(video_size(), (320, 448));
    let expected = [0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0x00ffff, 0xff00ff];
    for (y, &want) in expected.iter().enumerate() {
        let got = xrgb_pixel(4, y);
        assert_eq!(
            got, want,
            "even->odd order row {y}: got {got:06x}, want {want:06x}"
        );
    }
    // IM2 sprite at x=16..23, double-field rows 16 (even=cyan) and 17 (odd=magenta).
    assert_eq!(xrgb_pixel(20, 16), 0x00ffff, "IM2 sprite even row");
    assert_eq!(xrgb_pixel(20, 17), 0xff00ff, "IM2 sprite odd row");

    // Frame 4: back to even field (odd=0); odd rows persist cleanly.
    retro_run();
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want, "steady-state row {y}");
    }

    // Now test the opposite field order (odd -> even): we just completed an even
    // field (Frame 4), so switching off and back on starts double-field on the
    // odd field (Frame 5), then completes with the even field (Frame 6).
    set_option("blastcore_render", "single field");
    retro_run(); // Frame 5: odd field in single-field mode (224 lines).
    assert_eq!(video_size(), (320, 224));
    assert_eq!(
        xrgb_pixel(4, 0),
        0x00ff00,
        "single-field odd row 0 is green"
    );
    assert_eq!(xrgb_pixel(4, 1), 0x0000ff, "single-field odd row 1 is blue");

    retro_run(); // Frame 6: even field in single-field mode (224 lines).
    assert_eq!(xrgb_pixel(4, 0), 0xff0000, "single-field even row 0 is red");
    assert_eq!(
        xrgb_pixel(4, 1),
        0xffff00,
        "single-field even row 1 is yellow"
    );

    set_option("blastcore_render", "double field");
    retro_run(); // Frame 7: odd field first! Seeds both rows with odd field.
    assert_eq!(video_size(), (320, 448));
    assert_eq!(xrgb_pixel(4, 0), 0x00ff00);
    assert_eq!(xrgb_pixel(4, 1), 0x00ff00);
    retro_run(); // Frame 8: even field arrives second -> full 448-line pattern!
    for (y, &want) in expected.iter().enumerate() {
        let got = xrgb_pixel(4, y);
        assert_eq!(
            got, want,
            "odd->even order row {y}: got {got:06x}, want {want:06x}"
        );
    }

    // Mode change: IM2 H40 (320x448) -> IM2 H32 (256x448) -> IM1 H40 (320x448)
    // -> progressive H40 (320x224) -> IM2 H40 (320x448).
    // RetroPad id 1 = Genesis A -> R12 = $86 (IM2 H32).
    observed().pressed = Some(1);
    retro_run();
    observed().pressed = None;
    retro_run();
    retro_run();
    assert_eq!(video_size(), (256, 448));
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want, "H32 IM2 row {y}");
    }

    // RetroPad id 0 = Genesis B -> R12 = $83 (IM1 H40, 320x448).
    observed().pressed = Some(0);
    retro_run();
    observed().pressed = None;
    retro_run();
    retro_run();
    assert_eq!(video_size(), (320, 448));

    // RetroPad id 3 = Start -> R12 = $81 (progressive H40, 320x224).
    observed().pressed = Some(3);
    retro_run();
    observed().pressed = None;
    retro_run();
    assert_eq!(video_size(), (320, 224));
    assert!(core().session.as_ref().unwrap().interlace.is_empty());

    // RetroPad id 8 = Genesis C -> back to IM2 H40 (320x448).
    observed().pressed = Some(8);
    retro_run();
    observed().pressed = None;
    retro_run();
    retro_run();
    assert_eq!(video_size(), (320, 448));
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want, "re-entered IM2 row {y}");
    }

    // PAL V30 IM2 produces 480 lines.
    set_option("blastcore_region_detect", "pal");
    retro_run(); // rebuilds machine for PAL + runs Frame 1
    retro_run(); // Frame 2: PAL V28 IM2 (448)
    assert_eq!(video_size(), (320, 448));
    observed().pressed = Some(4); // Up -> R1 = $7C (V30: 240 -> 480 lines)
    retro_run();
    observed().pressed = None;
    retro_run();
    retro_run();
    assert_eq!(video_size(), (320, 480));
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want, "PAL V30 IM2 row {y}");
    }
}

#[test]
fn double_field_preserves_aspect_audio_ram_replay_and_handles_skip_and_rewind() {
    let _t = Test::new();
    callbacks();
    observed().capture_frame = true;
    retro_init();
    let rom = im2_pattern_rom(0x87);

    // Run 20 scripted frames in single field, then the exact same run in double field.
    let run_mode = |mode: &str| {
        set_option("blastcore_render", mode);
        assert!(load(&rom));
        let mut aspects = Vec::new();
        observed().audio_samples.clear();
        observed().audio_frames = 0;
        for f in 0..20 {
            observed().pressed = match f {
                6 => Some(1),  // A -> H32 IM2
                11 => Some(3), // Start -> progressive
                15 => Some(8), // C -> H40 IM2
                _ => None,
            };
            retro_run();
            aspects.push(av_info().geometry.aspect_ratio);
        }
        observed().pressed = None;
        let state_size = retro_serialize_size();
        let mut state = vec![0u8; state_size];
        assert!(retro_serialize(state.as_mut_ptr().cast(), state_size));
        let (audio_frames, audio_samples, height) = {
            let o = observed();
            (o.audio_frames, o.audio_samples.clone(), o.height)
        };
        let result = (
            aspects,
            audio_frames,
            audio_samples,
            ram().to_vec(),
            state,
            height,
        );
        retro_unload_game();
        result
    };

    let single = run_mode("single field");
    let double = run_mode("double field");
    assert_eq!(single.5, 224);
    assert_eq!(double.5, 448);
    assert_eq!(single.0, double.0, "display aspect agrees across modes");
    assert_eq!(single.1, double.1, "audio sample count agrees across modes");
    assert_eq!(single.2, double.2, "audio samples agree across modes");
    assert_eq!(single.3, double.3, "work RAM agrees across modes");
    assert_eq!(single.4, double.4, "serialized state agrees across modes");

    // Check every aspect_ratio option agrees between single and double field.
    set_option("blastcore_render", "single field");
    assert!(load(&rom));
    for _ in 0..3 {
        retro_run();
    }
    assert_eq!(av_info().geometry.max_height, 240);
    let mut single_aspects = Vec::new();
    for opt in ["auto", "NTSC PAR", "PAL PAR", "4:3", "Uncorrected"] {
        set_option("blastcore_aspect_ratio", opt);
        retro_run();
        single_aspects.push(av_info().geometry.aspect_ratio);
    }
    observed().av.clear();
    set_option("blastcore_render", "double field");
    retro_run();
    assert_eq!(
        observed().av.len(),
        1,
        "enabling double field sends SET_SYSTEM_AV_INFO for max_height=480"
    );
    assert_eq!(av_info().geometry.max_height, 480);
    for (opt, want) in ["auto", "NTSC PAR", "PAL PAR", "4:3", "Uncorrected"]
        .into_iter()
        .zip(single_aspects)
    {
        set_option("blastcore_aspect_ratio", opt);
        retro_run();
        assert_eq!(
            av_info().geometry.aspect_ratio,
            want,
            "aspect_ratio={opt} agrees in double field"
        );
    }
    set_option("blastcore_aspect_ratio", "auto");

    // Skipped frames: skipping an odd or even frame must not overwrite the
    // opposite field with stale vdp.frame pixels.
    retro_run();
    retro_run();
    let expected = [0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0x00ffff, 0xff00ff];
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want);
    }
    observed().av_flags = Some(2); // video disabled (skip)
    let dupes_before = observed().dupes;
    retro_run();
    assert_eq!(observed().dupes, dupes_before + 1);
    observed().av_flags = Some(3); // video enabled again
    retro_run();
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(
            xrgb_pixel(4, y),
            want,
            "row {y} intact after a skipped interlaced frame"
        );
    }

    // Leaving interlace during a skipped frame clears stale weave data.
    observed().pressed = Some(3); // Start -> progressive
    retro_run();
    observed().pressed = None;
    observed().av_flags = Some(2); // skip progressive frame
    retro_run();
    assert!(core().session.as_ref().unwrap().interlace.is_empty());
    observed().av_flags = Some(3);

    // Rewind / state load clears stale weave state and reproduces exact rows.
    observed().pressed = Some(8); // C -> IM2 H40
    retro_run();
    observed().pressed = None;
    retro_run(); // even field
    let size = retro_serialize_size();
    let mut snap = vec![0u8; size];
    assert!(retro_serialize(snap.as_mut_ptr().cast(), size));
    retro_run(); // odd field
    let ram_after_odd = ram().to_vec();
    retro_run(); // another even field
    assert!(retro_unserialize(snap.as_ptr().cast(), size));
    assert!(core().session.as_ref().unwrap().interlace.is_empty());
    retro_run(); // replays odd field (seeds both rows)
    assert_eq!(ram(), &ram_after_odd[..]);
    retro_run(); // replays even field (completes 448-line pattern)
    for (y, &want) in expected.iter().enumerate() {
        assert_eq!(xrgb_pixel(4, y), want, "post-rewind row {y}");
    }
    retro_unload_game();
}

#[test]
fn double_field_works_with_rgb565_ntsc_lcd_and_crosshairs() {
    let _t = Test::new();
    observed().reject_xrgb = true;
    observed().capture_frame = true;
    callbacks();
    retro_set_input_state(Some(touch_input));
    set_option("blastcore_render", "double field");
    set_option("blastcore_blargg_ntsc_filter", "rgb");
    set_option("blastcore_lcd_filter", "enabled");
    set_option("blastcore_gun_cursor", "enabled");
    set_option("blastcore_gun_input", "touchscreen");
    retro_init();
    let mut rom = im2_pattern_rom(0x87);
    let title = b"LETHAL  ENFORCERS II  GUN FIGHTERS";
    rom[0x150..0x150 + title.len()].copy_from_slice(title);
    assert!(load(&rom));
    for _ in 0..4 {
        retro_run();
    }
    let o = observed();
    assert_eq!((o.width, o.height, o.pitch), (640, 448, 640 * 2));
    // First Justifier aimed at centre (320, 224) in the 640x448 RGB565 output.
    let rgb565 = |x: usize, y: usize| {
        let i = y * o.pitch + x * 2;
        u16::from_ne_bytes(o.frame[i..i + 2].try_into().unwrap())
    };
    assert_eq!(rgb565(320, 224), 0xffff, "white crosshair centre");
    assert_eq!(rgb565(321, 224), 0x001f, "blue crosshair arm");
    drop(o);
    // Crosshairs must not pollute the persistent weave buffer.
    let core = core();
    let s = core.session.as_ref().unwrap();
    assert_ne!(s.interlace[224 * 320 + 160] & 0x00ff_ffff, 0xffffff);
    drop(core);
    retro_unload_game();
}

#[test]
fn touchscreen_preserves_title_light_guns_across_default_port_setup() {
    let _t = Test::new();
    callbacks();
    retro_set_input_state(Some(touch_input));
    set_option("blastcore_gun_input", "touchscreen");
    retro_init();

    // Mega Drive Justifiers title: RetroPal declares port 0 = JOYPAD and
    // port 1 = NONE for single-player launches. Touchscreen mode preserves
    // the auto-detected gun on port B until a real controller replaces it.
    let mut md_rom = SMOKE.to_vec();
    let title = b"LETHAL  ENFORCERS II  GUN FIGHTERS";
    md_rom[0x150..0x150 + title.len()].copy_from_slice(title);
    assert!(load(&md_rom));
    retro_set_controller_port_device(0, DEVICE_JOYPAD);
    retro_set_controller_port_device(1, DEVICE_NONE);
    retro_run();
    {
        let core = core();
        let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun, Gun::Justifiers);
        assert!(!g.hw.io.empty[1]);
    }
    // Switching back to lightgun mode applies DEVICE_NONE as unplugged.
    set_option("blastcore_gun_input", "lightgun");
    retro_run();
    {
        let core = core();
        let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun, Gun::None);
        assert!(g.hw.io.empty[1]);
    }
    // Re-enabling touchscreen restores the title gun on port B, while an
    // explicit controller still overrides it.
    set_option("blastcore_gun_input", "touchscreen");
    retro_run();
    {
        let core = core();
        let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun, Gun::Justifiers);
        assert!(!g.hw.io.empty[1]);
    }
    retro_set_controller_port_device(1, DEVICE_PAD3);
    {
        let core = core();
        let Machine::Md(g) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(g.hw.io.gun, Gun::None);
    }
    retro_unload_game();

    // Master System Light Phaser title: port 0 = JOYPAD keeps Phaser active
    // in touchscreen mode and drops back to Pad in lightgun mode.
    assert!(load_path(
        include_bytes!("../../tests/roms/sms_smoke.bin"),
        Some(c"gun.sms")
    ));
    {
        let mut core = core();
        let Machine::Ms(m) = &mut core.session.as_mut().unwrap().machine else {
            unreachable!()
        };
        m.hw.title_device = Some(Device::Phaser);
        m.hw.set_device(0, Device::Phaser);
    }
    retro_set_controller_port_device(0, DEVICE_JOYPAD);
    retro_set_controller_port_device(1, DEVICE_NONE);
    {
        let core = core();
        let Machine::Ms(m) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(m.hw.devices[0], Device::Phaser);
    }
    set_option("blastcore_gun_input", "lightgun");
    retro_run();
    {
        let core = core();
        let Machine::Ms(m) = &core.session.as_ref().unwrap().machine else {
            unreachable!()
        };
        assert_eq!(m.hw.devices[0], Device::Pad);
    }
    retro_unload_game();
}

mod discs {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs;

    fn path(name: &str) -> CString {
        CString::new(format!("{}/multi/{name}", SYSTEM_DIR.to_str().unwrap())).unwrap()
    }

    fn prepare(version: u32) {
        observed().disk_version = version;
        callbacks();
        retro_init();
        let dir = std::path::Path::new(SYSTEM_DIR.to_str().unwrap());
        fs::create_dir_all(dir.join("multi/discs")).unwrap();
        fs::write(
            dir.join("bios_CD_U.bin"),
            include_bytes!("../../tests/roms/scd_boot.bin"),
        )
        .unwrap();
        for (name, marker) in [("one.iso", 1), ("discs/Two disc.ISO", 2)] {
            let mut iso = vec![0; 16 * 2048];
            iso[..14].copy_from_slice(b"SEGADISCSYSTEM");
            iso[0x1f0] = b'U';
            iso[2048] = marker;
            fs::write(path(name).to_str().unwrap(), iso).unwrap();
        }
        fs::write(
            path("one.cue").to_str().unwrap(),
            "FILE one.iso BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n",
        )
        .unwrap();
        fs::write(path("game.M3U").to_str().unwrap(),
            "\u{feff}#EXTM3U\r\n  # comment\r\n\n one.cue \r\n#EXTINF:-1,Act II\r\ndiscs\\Two disc.ISO\r\n").unwrap();
    }

    fn sector() -> Option<u8> {
        let mut c = core();
        let drive = disk::drive(&mut c.session.as_mut()?.machine)?;
        let mut buf = [0; 2048];
        drive.disc.as_ref()?.read(1, &mut buf);
        Some(buf[0])
    }

    fn snapshot() -> Vec<u8> {
        let mut data = vec![0; retro_serialize_size()];
        assert!(retro_serialize(data.as_mut_ptr().cast(), data.len()));
        data
    }

    fn restore(data: &[u8]) -> bool {
        retro_unserialize(data.as_ptr().cast(), data.len())
    }

    #[test]
    fn playlist_swaps_keep_bram_and_restore_the_selected_disc() {
        let _t = Test::new();
        prepare(1);
        let ext = observed().disk_ext.unwrap();
        let disk = ext.basic;
        assert!(observed().disk.is_none());
        let two = path("discs/Two disc.ISO");
        // SAFETY: the frontend keeps paths valid during each call.
        assert!(unsafe { (ext.set_initial_image)(1, two.as_ptr()) });
        assert!(load_path(&[], Some(&path("game.M3U"))));
        assert_eq!((disk.get_num_images)(), 2);
        assert_eq!((disk.get_image_index)(), 1);
        assert_eq!(sector(), Some(2));
        let mut buf = [0; 256];
        // SAFETY: each requested capacity fits buf.
        unsafe {
            assert!(!(ext.get_image_label)(1, buf.as_mut_ptr(), 6));
            assert!((ext.get_image_label)(1, buf.as_mut_ptr(), 7));
            assert_eq!(CStr::from_ptr(buf.as_ptr()), c"Act II");
            assert!((ext.get_image_label)(0, buf.as_mut_ptr(), buf.len()));
            assert_eq!(CStr::from_ptr(buf.as_ptr()), c"one");
            assert!((ext.get_image_path)(1, buf.as_mut_ptr(), buf.len()));
            assert_eq!(CStr::from_ptr(buf.as_ptr()), two.as_c_str());
            assert!(!(ext.get_image_path)(2, buf.as_mut_ptr(), buf.len()));
        }
        let ram = retro_get_memory_data(SYSTEM_RAM);
        let bram = retro_get_memory_data(SAVE_RAM).cast::<u8>();
        assert!(!bram.is_null());
        // The first frame formats the empty backup RAM.
        retro_run();
        // SAFETY: mapped BRAM spans 8 KiB until unload.
        unsafe { *bram.add(99) = 0x52 };
        let state = snapshot();
        assert!(!(disk.set_image_index)(0), "tray is closed");
        assert!((disk.set_eject_state)(true));
        assert!((disk.set_eject_state)(true));
        assert!((disk.set_image_index)(0));
        let tray = snapshot();
        assert!((disk.set_eject_state)(false));
        assert_eq!(sector(), Some(1));
        assert_eq!(retro_get_memory_data(SYSTEM_RAM), ram);
        assert_eq!(retro_get_memory_data(SAVE_RAM).cast::<u8>(), bram);
        assert_eq!(unsafe { *bram.add(99) }, 0x52);
        let before = snapshot();
        assert!(!restore(&state[..state.len() - 1]));
        assert_eq!(
            snapshot(),
            before,
            "invalid state cannot change drive or machine"
        );
        assert_eq!(sector(), Some(1));
        assert!(restore(&state));
        assert_eq!(sector(), Some(2));
        assert_eq!((disk.get_image_index)(), 1);
        assert_eq!(snapshot(), state);
        assert!(restore(&tray));
        assert!((disk.get_eject_state)());
        assert_eq!((disk.get_image_index)(), 0);
        retro_reset();
        assert!((disk.get_eject_state)());
        assert!((disk.set_image_index)(1));
        set_option("blastcore_region_detect", "pal");
        retro_run();
        assert_eq!(retro_get_region(), 1);
        assert_eq!(sector(), Some(2));
        assert!((disk.get_eject_state)());
        assert_eq!(retro_get_memory_data(SAVE_RAM).cast::<u8>(), bram);
        assert_eq!(unsafe { *bram.add(99) }, 0x52);
        assert_eq!(retro_serialize_size(), state.len());
        retro_unload_game();
        assert_eq!((disk.get_num_images)(), 0);
        assert!(!(disk.set_eject_state)(true));
        // A stale index/path pair must not silently select another disc.
        assert!(unsafe { (ext.set_initial_image)(1, path("one.cue").as_ptr()) });
        assert!(load_path(&[], Some(&path("game.M3U"))));
        assert_eq!((disk.get_image_index)(), 0);
    }

    #[test]
    fn basic_controls_replace_append_remove_and_handle_an_empty_tray() {
        let _t = Test::new();
        prepare(0);
        let d = observed().disk.unwrap();
        assert!(observed().disk_ext.is_none());
        assert!(load_path(&[], Some(&path("one.iso"))));
        let legacy = core().session.as_ref().unwrap().machine.save_state();
        assert!(restore(&legacy));
        let first = snapshot();
        let two = path("discs/Two disc.ISO");
        let info = GameInfo {
            path: two.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        // SAFETY: info and two are live. A null GameInfo removes an entry.
        assert!(!unsafe { (d.replace_image_index)(0, &info) });
        assert!((d.set_eject_state)(true));
        assert!((d.add_image_index)());
        assert_eq!((d.get_num_images)(), 2);
        assert!(!(d.set_image_index)(1), "unfilled slot");
        assert!(unsafe { (d.replace_image_index)(1, &info) });
        assert!((d.set_image_index)(1));
        assert_eq!(sector(), Some(2));
        assert!(unsafe { (d.replace_image_index)(0, ptr::null()) });
        assert_eq!((d.get_image_index)(), 0);
        assert_eq!((d.get_num_images)(), 1);
        assert!(!restore(&first), "same index with different content");
        assert!(!restore(&legacy), "legacy state on replacement disc");
        assert_eq!(sector(), Some(2));
        let bad = path("missing.iso");
        let bad_info = GameInfo {
            path: bad.as_ptr(),
            ..info
        };
        assert!(!unsafe { (d.replace_image_index)(0, &bad_info) });
        assert_eq!(sector(), Some(2));
        assert!((d.set_image_index)(u32::MAX));
        assert_eq!((d.get_image_index)(), (d.get_num_images)());
        assert!((d.set_eject_state)(false));
        assert_eq!(sector(), None);
        let empty = snapshot();
        assert!((d.set_eject_state)(true));
        assert!((d.set_image_index)(0));
        assert!(restore(&empty));
        assert_eq!(sector(), None);
        assert!(!(d.get_eject_state)());
        assert!((d.set_eject_state)(true));
        assert!(unsafe { (d.replace_image_index)(0, ptr::null()) });
        assert_eq!((d.get_num_images)(), 0);
        assert!(load(SMOKE));
        assert!(!(d.add_image_index)());
    }

    #[test]
    fn playlists_reject_missing_invalid_and_recursive_entries() {
        let _t = Test::new();
        prepare(1);
        let p = path("invalid.m3u");
        for contents in [
            "",
            "#EXTM3U\n\n",
            "one.iso\nmissing.iso",
            "invalid.m3u",
            "one.iso\ngame.M3U",
            "no.bin",
        ] {
            fs::write(p.to_str().unwrap(), contents).unwrap();
            assert!(!load_path(&[], Some(&p)), "{contents}");
            assert_eq!(retro_serialize_size(), 0);
        }
    }
}
