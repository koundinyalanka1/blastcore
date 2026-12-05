//! ABI tests share one core and are serialized here. Callbacks record into
//! `OBSERVED`; assertions run on Rust test frames only.
use super::*;
use std::mem::MaybeUninit;

const SMOKE: &[u8] = include_bytes!("../../tests/roms/genesis_smoke.bin");
static TEST_LOCK: Mutex<()> = Mutex::new(());
const SYSTEM_DIR: &std::ffi::CStr = c"target/libretro-test-system";
static OBSERVED: Mutex<Observed> = Mutex::new(Observed::new());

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
    queries: usize,
    maps: Vec<(usize, usize, usize)>,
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
            queries: 0,
            maps: Vec::new(),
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

fn load_path(bytes: &[u8], path: Option<&std::ffi::CStr>) -> bool {
    let info = GameInfo {
        path: path.map_or(ptr::null(), |p| p.as_ptr()),
        data: bytes.as_ptr().cast(),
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
            SET_SUPPORT_ACHIEVEMENTS => observed().achievements = Some(*data.cast::<bool>()),
            SET_MEMORY_MAPS => {
                let map = &*data.cast::<MemoryMap>();
                let d = std::slice::from_raw_parts(map.descriptors, map.num_descriptors as usize);
                observed().maps = d.iter().map(|d| (d.start, d.len, d.ptr as usize)).collect();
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
    let bpp = pitch / width as usize;
    // SAFETY: adapter promises a packed callback-scoped framebuffer.
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), pitch * height as usize) };
    o.lit_pixels = bytes
        .chunks(bpp)
        .filter(|p| p.iter().take(bpp.min(3)).any(|&b| b != 0))
        .count();
}

unsafe extern "C" fn batch(data: *const i16, frames: usize) -> usize {
    // SAFETY: interleaved stereo frames.
    let s = unsafe { std::slice::from_raw_parts(data, frames * 2) };
    let mut o = observed();
    o.audio_frames += frames.min(400);
    o.loud += s.iter().filter(|&&v| v != 0).count();
    frames.min(400) // Partial consumption: the adapter must resubmit the rest.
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
    iso[0x1f0] = b'U';
    std::fs::write(format!("{dir}/game.iso"), iso).unwrap();
    assert!(!load_path(&[0; 0x200], Some(&cue)), "missing cue");
    std::fs::write(
        format!("{dir}/game.cue"),
        "FILE \"game.iso\" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n",
    )
    .unwrap();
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
    retro_set_controller_port_device(0, DEVICE_JOYPAD);
    retro_run();
    retro_unload_game();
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

#[test]
fn core_options_are_declared_through_both_option_apis() {
    let _t = Test::new();
    for version in [0, 2] {
        observed().version = version;
        observed().declared.clear();
        retro_set_environment(Some(env));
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
    assert!(load(SMOKE));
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
    assert_eq!(ghost(&frame, 2, 1, &mut prev)[0], 0x00ff_ff00);
    frame[0] = 0x0000_00ff;
    let out = ghost(&frame, 2, 1, &mut prev);
    // Red and green fall from 255 and keep 204/256 of it; blue rises at once.
    assert_eq!(out[0], 0x00cb_cbff);
    assert_eq!(prev, out);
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
