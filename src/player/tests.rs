use super::*;
use crate::genesis::io::button;
use std::sync::atomic::Ordering::SeqCst;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("smp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rom(d: &Path, src: &str, ext: &str) -> PathBuf {
    let p = d.join(format!("game.{ext}"));
    std::fs::copy(format!("tests/roms/{src}"), &p).unwrap();
    p
}

fn run_threaded(p: &Player, frames: u64) {
    p.stop_at(Some(frames));
    p.start();
    assert!(p.wait_frames(frames, Duration::from_secs(30)));
}

#[test]
fn threaded_run_matches_direct_machine() {
    for (src, ext) in [
        ("genesis_smoke.bin", "md"),
        ("sms_smoke.bin", "sms"),
        ("gg_smoke.bin", "gg"),
    ] {
        let d = dir(ext);
        let path = rom(&d, src, ext);
        let p = Player::open(&path, &d, None).unwrap();
        p.set_fast_forward(true);
        p.set_buttons(0, button::START | button::A);
        run_threaded(&p, 120);
        let mut m = Machine::load(&std::fs::read(&path).unwrap(), path.to_str()).unwrap();
        for _ in 0..120 {
            m.run([button::START | button::A, 0], (0, 0, false));
        }
        assert_eq!(p.save_state(), m.save_state(), "{ext} state");
        let (w, h) = p.video_size();
        let mut rgba = vec![0; w * h * 4];
        assert_eq!(p.copy_frame(&mut rgba, w * 4, FORMAT_RGBA8888), 120);
        let (src, mw, mh) = m.video();
        assert_eq!((w, h), (mw, mh));
        for y in 0..h {
            for x in 0..w {
                let q = src[y * MAX_W + x];
                let o = (y * w + x) * 4;
                assert_eq!(
                    rgba[o..o + 4],
                    [(q >> 16) as u8, (q >> 8) as u8, q as u8, 255]
                );
            }
        }
        let mut b = [0u8; 16];
        assert_eq!(p.read_memory(0, &mut b), 16);
        let mut e = [0u8; 16];
        m.ra_read(0, &mut e);
        assert_eq!(b, e);
    }
}

#[test]
fn unpublished_frames_skip_drawing_and_resume_with_the_correct_picture() {
    for (src, ext) in [("genesis_smoke.bin", "md"), ("sms_smoke.bin", "sms")] {
        let d = dir(&format!("frameskip-{ext}"));
        let path = rom(&d, src, ext);
        let player = Player::open(&path, &d, None).unwrap();
        player.set_frameskip(2);
        player.set_fast_forward(true);
        let mut reference = Machine::load(&std::fs::read(&path).unwrap(), path.to_str()).unwrap();
        run_threaded(&player, 8);
        for _ in 0..8 {
            reference.run([0; 2], (0, 0, false));
        }
        {
            let m = lock(&player.shared.machine);
            assert!(match &*m {
                Machine::Md(g) => g.hw.vdp.skip_render,
                Machine::Ms(m) => m.hw.vdp.skip_render,
            });
            assert_eq!(m.save_state(), reference.save_state());
        }
        assert_eq!(lock(&player.shared.video).seq, 6);
        player.stop_at(Some(9));
        assert!(player.wait_frames(9, Duration::from_secs(10)));
        reference.run([0; 2], (0, 0, false));
        let m = lock(&player.shared.machine);
        assert_eq!(m.save_state(), reference.save_state());
        assert!(m.video() == reference.video());
    }
}

#[test]
fn state_round_trip_replays_identically() {
    let d = dir("state");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_fast_forward(true);
    run_threaded(&p, 30);
    let state = p.save_state();
    p.stop_at(Some(90));
    assert!(p.wait_frames(90, Duration::from_secs(30)));
    let after = p.save_state();
    assert!(p.load_state(&state));
    let mut m = Machine::load(&std::fs::read(&path).unwrap(), path.to_str()).unwrap();
    assert!(m.load_state(&state));
    for _ in 0..60 {
        m.run([0; 2], (0, 0, false));
    }
    assert_eq!(after, m.save_state());
}

unsafe extern "C" fn count_frames(user: *mut c_void, frame: u64) {
    // SAFETY: the test passes a live `(Player*, Vec)` pair.
    let (p, seen) = unsafe { &mut *(user as *mut (*const Player, Vec<(u64, u8)>)) };
    let mut b = [0u8; 2];
    // SAFETY: the player outlives the callback.
    unsafe { &**p }.read_memory(0, &mut b);
    seen.push((frame, b[0]));
}

#[test]
fn frame_callback_reads_memory_on_emulation_thread() {
    let d = dir("hook");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    assert_eq!(p.console_id(), 1);
    p.set_fast_forward(true);
    let mut ctx: (*const Player, Vec<(u64, u8)>) = (&p, Vec::new());
    p.set_frame_callback(Some((
        count_frames,
        (&mut ctx as *mut (*const Player, Vec<(u64, u8)>)).cast(),
    )));
    run_threaded(&p, 60);
    p.set_frame_callback(None);
    let frames: Vec<u64> = ctx.1.iter().map(|f| f.0).collect();
    assert_eq!(frames, (1..=60).collect::<Vec<_>>());
    // The smoke ROM counts VBlanks at RA $0000 (GPGX byte order: low byte first).
    assert!(ctx.1[59].1 > ctx.1[29].1);
}

/// Callback user data for the unregistration tests.
#[derive(Default)]
struct Probe {
    player: usize,
    calls: AtomicU32,
    active: AtomicU32,
}

impl Probe {
    /// # Safety
    /// `user` is a live `Probe`.
    unsafe fn enter<'a>(user: *mut c_void) -> &'a Probe {
        // SAFETY: caller contract.
        let probe = unsafe { &*(user as *const Probe) };
        probe.active.fetch_add(1, SeqCst);
        probe.calls.fetch_add(1, SeqCst);
        // Long enough that a setter racing this call would return first.
        std::thread::sleep(Duration::from_millis(20));
        probe
    }

    fn leave(&self) {
        self.active.fetch_sub(1, SeqCst);
    }

    fn user(&self) -> *mut c_void {
        (self as *const Probe).cast_mut().cast()
    }

    /// Wait until the callback is inside a call.
    fn wait_active(&self) {
        let end = Instant::now() + Duration::from_secs(30);
        while self.active.load(SeqCst) == 0 {
            assert!(Instant::now() < end, "callback never ran");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn slow_frame(user: *mut c_void, _: u64) {
    // SAFETY: the tests pass a live `Probe`.
    unsafe { Probe::enter(user) }.leave();
}

unsafe extern "C" fn slow_present(user: *mut c_void, _: u32, _: u32) {
    // SAFETY: the tests pass a live `Probe`.
    unsafe { Probe::enter(user) }.leave();
}

unsafe extern "C" fn clear_self(user: *mut c_void, _: u64) {
    // SAFETY: the test passes a live `Probe`.
    let probe = unsafe { Probe::enter(user) };
    // SAFETY: the probe's player outlives its callbacks.
    unsafe { &*(probe.player as *const Player) }.set_frame_callback(None);
    probe.leave();
}

#[test]
fn clearing_a_callback_waits_for_the_call_in_progress() {
    let d = dir("unhook");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_fast_forward(true);
    let (frame, present) = (Probe::default(), Probe::default());
    p.set_frame_callback(Some((slow_frame, frame.user())));
    p.set_present_callback(Some((slow_present, present.user())));
    p.start();
    clear_mid_call(&p, &frame, |p| p.set_frame_callback(None));
    clear_mid_call(&p, &present, |p| p.set_present_callback(None));
}

/// Clear a callback while a call is running: that call has returned when
/// the setter returns, and no new one starts.
fn clear_mid_call(p: &Player, probe: &Probe, clear: fn(&Player)) {
    probe.wait_active();
    clear(p);
    assert_eq!(probe.active.load(SeqCst), 0);
    let calls = probe.calls.load(SeqCst);
    let n = p.frame_count();
    assert!(p.wait_frames(n + 5, Duration::from_secs(30)));
    assert_eq!(probe.calls.load(SeqCst), calls);
}

#[test]
fn waiting_for_a_frame_lasts_until_it_is_published() {
    // The frame callback runs once a frame is counted and before it is
    // published: a wait for that frame lasts until it can be copied.
    let d = dir("wait-published");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_fast_forward(true);
    let probe = Probe::default();
    p.set_frame_callback(Some((slow_frame, probe.user())));
    p.stop_at(Some(1));
    p.start();
    probe.wait_active();
    let n = p.frame_count();
    assert!(p.wait_frames(n, Duration::from_secs(30)));
    let mut image = vec![0; MAX_W * 240 * 4];
    assert_eq!(p.copy_frame(&mut image, MAX_W * 4, FORMAT_BGRA8888), n);
    p.set_frame_callback(None);
}

#[test]
fn a_frame_callback_can_clear_itself() {
    let d = dir("unhook-self");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_fast_forward(true);
    let probe = Probe {
        player: &p as *const Player as usize,
        ..Probe::default()
    };
    p.set_frame_callback(Some((clear_self, probe.user())));
    p.stop_at(Some(10));
    p.start();
    if !p.wait_frames(10, Duration::from_secs(30)) {
        std::mem::forget(p); // the emulation thread is stuck: do not join it
        panic!("the callback deadlocked clearing itself");
    }
    assert_eq!(probe.calls.load(SeqCst), 1);
}

#[test]
fn old_audio_cannot_follow_a_state_load_reset_or_device_stop() {
    let d = dir("audio-discard");
    let p = Player::open(&rom(&d, "genesis_smoke.bin", "md"), &d, None).unwrap();
    p.set_audio_rate(48_000);
    let state = p.save_state();
    let seed = || {
        let mut a = lock(&p.shared.audio);
        a.queue = VecDeque::from([(1200, -1200); 64]);
        a.phase = 0.75;
        a.last_read = Some(Instant::now());
    };
    let silent = || {
        {
            let a = lock(&p.shared.audio);
            assert!(a.queue.is_empty());
            assert_eq!(a.phase, 0.0);
        }
        let mut out = [1; 64];
        assert_eq!(p.read_audio(&mut out), 32);
        assert_eq!(out, [0; 64]);
    };
    seed();
    assert!(!p.load_state(b"invalid"));
    p.set_fast_forward(false);
    let mut out = [0; 8];
    assert_eq!(p.read_audio(&mut out), 4);
    assert!(
        out.as_chunks::<2>()
            .0
            .iter()
            .all(|&pair| pair == [1200, -1200])
    );
    assert!(p.load_state(&state));
    silent();
    seed();
    p.reset();
    silent();
    seed();
    p.set_audio_rate(0);
    assert_eq!(p.read_audio(&mut out), 0);
    p.set_audio_rate(44_100);
    assert!(!lock(&p.shared.audio).active());
    silent();

    // A netplay session ignores both fast-forward and local reset.
    p.net_relay(true, 2, 0, 1);
    seed();
    p.set_fast_forward(true);
    p.set_fast_forward(false);
    p.reset();
    assert!(!p.load_state(&state));
    let a = lock(&p.shared.audio);
    assert_eq!(a.phase, 0.75);
    assert_eq!(a.queue.len(), 64);
}

#[test]
fn fast_forward_caps_pending_audio_and_drops_it_on_return() {
    let d = dir("audio-forward");
    let p = Player::open(&rom(&d, "sms_smoke.bin", "sms"), &d, None).unwrap();
    p.set_fast_forward(true);
    run_threaded(&p, 2);
    assert!(lock(&p.shared.audio).queue.is_empty(), "device is off");
    p.set_audio_rate(48_000);
    run_threaded(&p, 12);
    {
        let a = lock(&p.shared.audio);
        assert_eq!(a.queue.len(), a.target());
    }
    p.set_fast_forward(false);
    assert!(lock(&p.shared.audio).queue.is_empty());
    run_threaded(&p, 13);
    let a = lock(&p.shared.audio);
    assert!(!a.queue.is_empty() && a.queue.len() < a.target());
}

#[test]
fn frame_sized_refills_do_not_accelerate_the_audio_clock() {
    // A normal device consumes smaller blocks than the producer makes.
    // At the high watermark there may be up to one extra frame in the
    // queue. Model complete refills without depending on wall time.
    let clocks = [
        (53_267.038_690_48, 59.922_743_4),
        (52_781.174_603_17, 49.701_459_19),
        (44_744.312_5, 59.922_743_4),
        (44_336.186_666_67, 49.701_459_19),
    ];
    for (in_rate, fps) in clocks {
        for rate in [44_100, 48_000] {
            let mut a = Audio {
                queue: VecDeque::new(),
                in_rate,
                out_rate: f64::from(rate),
                phase: 0.0,
                last_read: None,
                bias: 0.0,
            };
            let mut emitted = 0;
            let mut frame = 0;
            let mut rendered = 0;
            let mut pcm = [0; 2048];
            for pairs in [128, 192, rate as usize / 100, 1024]
                .into_iter()
                .cycle()
                .take(100)
            {
                while a.queue.len() <= a.target() {
                    frame += 1;
                    let end = (f64::from(frame) * in_rate / fps).floor() as usize;
                    a.queue
                        .extend(std::iter::repeat_n((1200, -1200), end - emitted));
                    emitted = end;
                }
                assert_eq!(a.read(&mut pcm[..pairs * 2], fps), pairs);
                assert!(!a.queue.is_empty());
                rendered += pairs;
                let consumed = (emitted - a.queue.len()) as f64 + a.phase;
                let expected = rendered as f64 * in_rate / a.out_rate;
                assert!(
                    (consumed - expected).abs() < 1e-6,
                    "{consumed} vs {expected}"
                );
            }
            // Rate correction stays available for starvation, excess
            // buffering and netplay's independent clock adjustment.
            let target = a.target();
            let mut step = |level, bias| {
                a.queue.resize(level, (0, 0));
                a.bias = bias;
                a.phase = 0.0;
                assert_eq!(a.read(&mut pcm[..200], fps), 100);
                ((level - a.queue.len()) as f64 + a.phase) * f64::from(rate) / in_rate
            };
            assert!(step(target / 2, 0.0) < 100.0);
            assert!(step(target * 2, 0.0) > 100.0);
            assert!(step(target, -0.005) < 100.0);
        }
    }
}

#[test]
fn audio_is_resampled_to_device_rate_and_paces_emulation() {
    let d = dir("audio");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_audio_rate(48_000);
    let mut buf = vec![0i16; 960 * 2];
    p.read_audio(&mut buf);
    p.start();
    // Model a device that requests 20 ms at a time. Wait for each batch
    // to exist so a busy test runner cannot turn the check into an underrun.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut audible = false;
    for _ in 0..25 {
        loop {
            let a = lock(&p.shared.audio);
            if a.queue.len() >= (a.in_rate * 0.021) as usize {
                break;
            }
            drop(a);
            assert!(Instant::now() < deadline, "audio producer stalled");
            p.read_audio(&mut []); // keep device pacing active while waiting
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(p.read_audio(&mut buf), 960);
        audible |= buf.iter().any(|&s| s != 0);
    }
    // Half a second of output consumes 30 video frames. The producer can
    // also have up to its 64 ms queue target plus one frame in flight.
    let frames = p.frame_count();
    assert!((29..=35).contains(&frames), "produced {frames} frames");
    assert!(audible);
}

#[test]
fn sram_persists_across_sessions() {
    let d = dir("sram");
    let path = rom(&d, "genesis_smoke.bin", "md");
    {
        let p = Player::open(&path, &d, Some(&d)).unwrap();
        p.with_machine(|m| m.memory(SAVE_RAM).unwrap()[..4].copy_from_slice(b"SAVE"));
    }
    let p = Player::open(&path, &d, Some(&d)).unwrap();
    assert!(d.join("game.srm").exists());
    let mut b = [0u8; 4];
    assert_eq!(p.read_memory(0x1_0000, &mut b), 4);
    assert_eq!(&b, b"SAVE");
}

#[test]
fn battery_saves_are_replaced_whole() {
    let d = dir("atomic");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let (srm, tmp) = (d.join("game.srm"), d.join("game.srm.tmp"));
    let p = Player::open(&path, &d, Some(&d)).unwrap();
    let sram =
        |data: &[u8; 4]| p.with_machine(|m| m.memory(SAVE_RAM).unwrap()[..4].copy_from_slice(data));
    sram(b"NEW!");
    assert!(p.save_sram());
    assert_eq!(&std::fs::read(&srm).unwrap()[..4], b"NEW!");
    assert!(!tmp.exists());
    // A save that cannot be completed leaves the previous file whole.
    std::fs::create_dir(&tmp).unwrap();
    sram(b"LOST");
    assert!(!p.save_sram());
    assert_eq!(&std::fs::read(&srm).unwrap()[..4], b"NEW!");
    std::fs::remove_dir(&tmp).unwrap();
}

#[test]
fn ra_address_spaces_follow_rcheevos() {
    let d = dir("ra");
    for (src, ext, id, end) in [
        ("sms_smoke.bin", "sms", 11, 0x2000),
        ("gg_smoke.bin", "gg", 15, 0x2000),
        ("sg_smoke.bin", "sg", 33, 0x400),
    ] {
        let p = Player::open(&rom(&d, src, ext), &d, None).unwrap();
        assert_eq!(p.console_id(), id);
        let mut b = [0u8; 8];
        assert_eq!(
            p.read_memory(end - 4, &mut b),
            if ext == "sg" { 4 } else { 8 }
        );
    }
}

#[test]
fn c_api_rejects_null_and_runs_frames() {
    // SAFETY: null arguments are part of the contract.
    unsafe {
        assert!(smp_open(std::ptr::null(), std::ptr::null(), std::ptr::null()).is_null());
        smp_start(std::ptr::null_mut());
        assert_eq!(smp_frame_count(std::ptr::null_mut()), 0);
    }
    let d = dir("capi");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let sys = std::ffi::CString::new(d.to_str().unwrap()).unwrap();
    let st = std::ffi::CString::new(d.join("s.state").to_str().unwrap()).unwrap();
    // SAFETY: valid strings and a live player until smp_close.
    unsafe {
        let p = smp_open(c.as_ptr(), sys.as_ptr(), std::ptr::null());
        assert!(!p.is_null());
        smp_set_fast_forward(p, true);
        (*p).stop_at(Some(10));
        smp_start(p);
        assert!((*p).wait_frames(10, Duration::from_secs(10)));
        let (mut w, mut h) = (0, 0);
        smp_video_size(p, &mut w, &mut h);
        assert_eq!((w, h), (320, 224));
        let mut px = vec![0u8; (w * h * 2) as usize];
        assert_eq!(
            smp_copy_frame(p, px.as_mut_ptr(), px.len(), w as usize * 2, FORMAT_RGB565),
            10
        );
        assert!(smp_save_state(p, st.as_ptr()));
        assert!(smp_load_state(p, st.as_ptr()));
        assert!(smp_load(p) > 0.0);
        smp_close(p);
    }
}

#[test]
fn multitaps_route_players_in_libretro_order() {
    let d = dir("multi");
    let md = Player::open(&rom(&d, "genesis_smoke.bin", "md"), &d, None).unwrap();
    assert_eq!(md.user_count(), 2);
    assert!(md.set_port_device(0, DEVICE_TEAM_PLAYER));
    assert!(md.set_port_device(1, DEVICE_TEAM_PLAYER));
    assert_eq!(md.user_count(), 8);
    for u in 0..8 {
        md.set_buttons(u, 1 << u);
    }
    let mut users = [0u16; USERS];
    for (u, v) in users.iter_mut().enumerate() {
        *v = md.shared.pads[u].load(Relaxed) as u16;
    }
    md.with_machine(|m| {
        m.route_users(&users);
        let Machine::Md(g) = m else { panic!() };
        assert_eq!(g.hw.io.tap_pads, [1, 2, 4, 8, 16, 32, 64, 128]);
    });
    assert!(md.set_port_device(0, DEVICE_WAYPLAY));
    assert_eq!(md.user_count(), 4);
    assert!(!md.set_port_device(0, DEVICE_MASTER_TAP));

    let sms = Player::open(&rom(&d, "sms_smoke.bin", "sms"), &d, None).unwrap();
    assert!(!sms.set_port_device(0, DEVICE_TEAM_PLAYER));
    assert!(sms.set_port_device(1, DEVICE_MASTER_TAP));
    assert_eq!(sms.user_count(), 5);
    sms.with_machine(|m| {
        let pads = m.route_users(&[1, 2, 4, 8, 16, 0, 0, 0]);
        assert_eq!(pads, [1, 0]);
        let Machine::Ms(s) = m else { panic!() };
        assert_eq!(s.hw.tap_pads, [0, 0, 0, 0, 2, 4, 8, 16]);
    });
}

#[test]
fn two_players_drive_both_ports() {
    let d = dir("two");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.set_fast_forward(true);
    p.set_buttons(0, button::A);
    p.set_buttons(1, button::START);
    run_threaded(&p, 20);
    let mut m = Machine::load(&std::fs::read(&path).unwrap(), path.to_str()).unwrap();
    for _ in 0..20 {
        m.run([button::A, button::START], (0, 0, false));
    }
    assert_eq!(p.save_state(), m.save_state());
}

#[test]
fn udp_netplay_matches_offline_run() {
    let d = dir("net");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let host = Player::open(&path, &d, None).unwrap();
    let guest = Player::open(&path, &d, None).unwrap();
    let port = host.net_host(0, 2, 0, 1).unwrap();
    assert!(guest.net_join(&format!("127.0.0.1:{port}"), 0));
    host.set_buttons(0, button::START);
    guest.set_buttons(1, button::A);
    guest.set_buttons(0, button::C); // not this device's player: ignored
    for p in [&host, &guest] {
        p.stop_at(Some(120));
        p.start();
    }
    for p in [&host, &guest] {
        assert!(
            p.wait_frames(120, Duration::from_secs(30)),
            "{:?}",
            p.net_status()
        );
    }
    let (h, g) = (host.net_status(), guest.net_status());
    assert_eq!((h.state, g.state), (3, 3));
    assert_eq!((h.users, g.users, g.peer), (1, 2, 1));
    let mut m = Machine::load(&std::fs::read(&path).unwrap(), path.to_str()).unwrap();
    for f in 0..120 {
        let mut users = [0; USERS];
        if f >= 1 {
            users[..2].copy_from_slice(&[button::START, button::A]);
        }
        let pads = m.route_users(&users);
        m.run(pads, (0, 0, false));
    }
    assert_eq!(host.save_state(), m.save_state());
    // Player snapshots carry an ownership marker. Compare the actual
    // machine bytes to the offline machine and check the public snapshot.
    let snapshot = guest.save_state();
    assert_eq!(
        snapshot.strip_prefix(Player::GUEST_STATE).unwrap(),
        m.save_state()
    );
    guest.net_stop();
    assert_eq!(guest.net_status().state, 0);
}

/// Carry relay packets between a host and one guest until both have run
/// `frames` frames of the session.
fn relay_until_running(host: &Player, guest: &Player, frames: u64) {
    relay_until(host, guest, |h, g| {
        h.state == 3 && g.state == 3 && g.frame >= frames
    });
}

/// Carry relay packets between a host and one guest until `done` holds for
/// their statuses.
fn relay_until(host: &Player, guest: &Player, done: impl Fn(&Status, &Status) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    let mut buf = [0u8; 2048];
    loop {
        while let Some((_, n)) = host.net_next_packet(&mut buf) {
            guest.net_receive(0, &buf[..n]);
        }
        while let Some((_, n)) = guest.net_next_packet(&mut buf) {
            host.net_receive(1, &buf[..n]);
        }
        let (h, g) = (host.net_status(), guest.net_status());
        if done(&h, &g) {
            return;
        }
        assert!(Instant::now() < end, "host {h:?} guest {g:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn netplay_compares_the_game_as_loaded() {
    let d = dir("net-game");
    // A 2 MiB game, a revision that differs only past the first MiB, and the
    // game as an SMD copier dump (512-byte header, 16 KiB blocks of odd then
    // even bytes).
    let mut game = std::fs::read("tests/roms/genesis_smoke.bin").unwrap();
    game.resize(2 << 20, 0xff);
    let mut revision = game.clone();
    revision[0x18_0000] ^= 1;
    let mut smd = vec![0; 512];
    smd[8..10].copy_from_slice(&[0xaa, 0xbb]);
    for block in game.chunks(0x4000) {
        smd.extend(block.iter().skip(1).step_by(2));
        smd.extend(block.iter().step_by(2));
    }
    let file = |name: &str, data: &[u8]| {
        let p = d.join(name);
        std::fs::write(&p, data).unwrap();
        p
    };
    let host_path = file("game.md", &game);
    for (path, joins) in [
        (file("revision.md", &revision), false),
        (file("copy.smd", &smd), true),
    ] {
        let host = Player::open(&host_path, &d, None).unwrap();
        let guest = Player::open(&path, &d, None).unwrap();
        host.net_relay(true, 2, 0, 1);
        guest.net_relay(false, 2, 0, 1);
        host.start();
        guest.start();
        if joins {
            relay_until_running(&host, &guest, 1);
        } else {
            relay_until(&host, &guest, |_, g| g.state == 4);
            assert_eq!(guest.net_status().reason, netplay::REASON_REJECTED);
            assert_eq!(guest.net_status().reject, netplay::REJECT_GAME);
            assert_eq!(host.net_status().state, 1, "host still waits");
        }
    }
}

#[test]
fn netplay_guest_keeps_its_own_battery_save() {
    let d = dir("net-sram");
    let path = rom(&d, "sms_smoke.bin", "sms");
    let (hd, gd) = (d.join("host"), d.join("guest"));
    for (save, byte) in [(&hd, 0x11u8), (&gd, 0x22)] {
        std::fs::create_dir_all(save).unwrap();
        std::fs::write(save.join("game.srm"), vec![byte; 0x8000]).unwrap();
    }
    let sram = |p: &Player, at: usize, data: &[u8]| {
        p.with_machine(|m| m.memory(SAVE_RAM).unwrap()[at..at + data.len()].copy_from_slice(data))
    };
    let host = Player::open(&path, &d, Some(&hd)).unwrap();
    let guest = Player::open(&path, &d, Some(&gd)).unwrap();
    // Unsaved local progress from before joining is written when joining.
    sram(&guest, 0x100, b"LOCAL");
    let own = guest.save_state();
    host.net_relay(true, 2, 0, 1);
    guest.net_relay(false, 2, 0, 1);
    host.start();
    guest.start();
    relay_until_running(&host, &guest, 30);
    // The guest plays on the host's battery RAM but does not save it.
    assert_eq!(
        guest.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000]),
        0x11
    );
    assert!(guest.save_sram());
    let file = std::fs::read(gd.join("game.srm")).unwrap();
    assert_eq!(&file[0x100..0x105], b"LOCAL");
    assert!(file[0x105..].iter().all(|&b| b == 0x22));
    // Guest snapshots remain borrowed across a disconnect, failed load,
    // further snapshots and even a fresh player.
    let snapshot = guest.save_state();
    guest.net_stop();
    assert!(guest.load_state(&snapshot));
    assert!(!guest.load_state(&snapshot[..20]));
    let continued = guest.save_state();
    drop(guest);
    let guest = Player::open(&path, &d, Some(&gd)).unwrap();
    assert!(guest.load_state(&continued));
    assert_eq!(
        guest.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000]),
        0x11
    );
    drop(guest);
    assert_eq!(std::fs::read(gd.join("game.srm")).unwrap(), file);
    let guest = Player::open(&path, &d, Some(&gd)).unwrap();
    assert!(guest.load_state(&snapshot));
    // A local state makes the battery RAM the guest's own again.
    assert!(guest.load_state(&own));
    sram(&guest, 0x200, b"AFTER");
    drop(guest);
    let file = std::fs::read(gd.join("game.srm")).unwrap();
    assert_eq!(&file[0x100..0x105], b"LOCAL");
    assert_eq!(&file[0x200..0x205], b"AFTER");
    assert_eq!(file[0x4000], 0x22);
    // The host keeps saving its own.
    drop(host);
    assert_eq!(std::fs::read(hd.join("game.srm")).unwrap()[0x4000], 0x11);
}

#[test]
fn phase5_sram_dots_audio_underrun_relay_drop_and_netplay_guards() {
    // 1) Filenames containing dots keep their full stem for .srm saves.
    let d = dir("dots");
    let path = d.join("Sonic (v1.1).md");
    std::fs::copy("tests/roms/genesis_smoke.bin", &path).unwrap();
    {
        let p = Player::open(&path, &d, Some(&d)).unwrap();
        p.with_machine(|m| m.memory(SAVE_RAM).unwrap()[..4].copy_from_slice(b"DOTS"));
    }
    assert!(d.join("Sonic (v1.1).srm").exists());
    let p = Player::open(&path, &d, Some(&d)).unwrap();
    let mut b = [0u8; 4];
    assert_eq!(p.read_memory(0x1_0000, &mut b), 4);
    assert_eq!(&b, b"DOTS");

    // 2) Audio::read resets phase on underrun (no extrapolation > 1.0 after empty queue).
    let mut a = Audio {
        queue: VecDeque::from([(1000, -1000)]),
        in_rate: 53_267.0,
        out_rate: 22_050.0,
        phase: 0.9,
        last_read: None,
        bias: 0.0,
    };
    let mut out = [0i16; 8];
    assert_eq!(a.read(&mut out, 60.0), 4);
    assert_eq!(a.phase, 0.0);

    // 3) copy_frame & smp_read_audio reject overflow lengths cleanly.
    let mut small = [0u8; 4];
    assert_eq!(p.copy_frame(&mut small, usize::MAX, FORMAT_RGBA8888), 0);
    let mut samples = [0i16; 2];
    // SAFETY: overflow rejected before dereferencing out.
    let ptr = &p as *const Player as *mut Player;
    assert_eq!(
        unsafe { smp_read_audio(ptr, samples.as_mut_ptr(), usize::MAX) },
        0
    );

    // 4) net_next_packet drops oversized packets instead of returning truncated bytes,
    //    and active netplay blocks local reset/load_state/set_port_device.
    p.net_relay(true, 2, 0, 1);
    if let Some(r) = p.relay() {
        let mut q = lock(&r);
        q.outbox.push_back((1, vec![0xaa; 64]));
        q.outbox.push_back((2, vec![1, 2, 3, 4]));
    }
    let mut pkt = [0u8; 8];
    assert_eq!(p.net_next_packet(&mut pkt), Some((2, 4)));
    assert_eq!(&pkt[..4], &[1, 2, 3, 4]);
    let st = p.save_state();
    assert!(!p.load_state(&st));
    assert!(!p.set_port_device(0, DEVICE_TEAM_PLAYER));
    p.net_stop();
    assert!(p.load_state(&st));
    assert!(p.set_port_device(0, DEVICE_TEAM_PLAYER));
}

#[test]
fn callback_reads_the_requested_player() {
    let d = dir("review-callback");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let other = Player::open(&path, &d, None).unwrap();
    other.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000] = 0x22);
    let mut ctx = (other, AtomicU32::new(256));
    let active = Player::open(&path, &d, None).unwrap();
    active.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000] = 0x11);
    unsafe extern "C" fn inspect(user: *mut c_void, _: u64) {
        // The context outlives callback removal.
        let (other, observed) = unsafe { &*user.cast::<(Player, AtomicU32)>() };
        let mut byte = [0];
        if other.read_memory(0x14000, &mut byte) == 1 {
            observed.store(byte[0].into(), SeqCst);
        } else {
            observed.store(257, SeqCst);
        }
    }
    active.set_frame_callback(Some((inspect, std::ptr::from_mut(&mut ctx).cast())));
    {
        let _busy = lock(&ctx.0.shared.machine);
        run_threaded(&active, 1);
        assert_eq!(ctx.1.load(SeqCst), 257, "busy player must return no data");
    }
    run_threaded(&active, 2);
    active.set_frame_callback(None);
    assert_eq!(
        ctx.1.load(SeqCst),
        0x22,
        "callback read the active player's SRAM"
    );
}

#[test]
fn guest_requires_a_successful_save_before_udp_or_relay_join() {
    for udp in [false, true] {
        let d = dir(if udp { "failed-udp" } else { "failed-relay" });
        let path = rom(&d, "sms_smoke.bin", "sms");
        let guest = Player::open(&path, &d, Some(&d)).unwrap();
        let save = d.join("game.srm");
        let tmp = d.join("game.srm.tmp");
        let put = |byte| guest.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000] = byte);
        put(0x22);
        assert!(guest.save_sram());
        put(0x33);
        std::fs::create_dir(&tmp).unwrap();
        let join = || {
            if udp {
                guest.net_join("127.0.0.1:7845", 0)
            } else {
                guest.net_relay(false, 2, 0, 1);
                guest.net_status().state != 0
            }
        };
        assert!(!join());
        assert_eq!(guest.net_status().state, 0);
        assert_eq!(std::fs::read(&save).unwrap()[0x4000], 0x22);
        assert_eq!(
            guest.with_machine(|m| m.memory(SAVE_RAM).unwrap()[0x4000]),
            0x33
        );
        std::fs::remove_dir(tmp).unwrap();
        assert!(join());
        assert_eq!(guest.net_status().state, Phase::Connecting as u32);
        assert_eq!(std::fs::read(&save).unwrap()[0x4000], 0x33);
    }
}

#[test]
fn concurrent_c_calls_share_one_player_and_start_once() {
    let d = dir("concurrent-c");
    let path = rom(&d, "genesis_smoke.bin", "md");
    let p = Player::open(&path, &d, None).unwrap();
    p.stop_at(Some(10));
    p.set_fast_forward(true);
    p.set_audio_rate(48_000);
    std::thread::scope(|scope| {
        for user in 0..4 {
            let player = &p;
            scope.spawn(move || {
                let handle = std::ptr::from_ref(player).cast_mut();
                // SAFETY: scoped threads finish while the player is live.
                unsafe {
                    smp_start(handle);
                    let mut pcm = [0; 128];
                    let mut image = vec![0; MAX_W * 240 * 2];
                    for _ in 0..100 {
                        smp_set_buttons(handle, user, 0);
                        assert_eq!(smp_console_id(handle), 1);
                        smp_frame_count(handle);
                        assert!(smp_read_audio(handle, pcm.as_mut_ptr(), 64) <= 64);
                    }
                    assert!(player.wait_frames(1, Duration::from_secs(10)));
                    let frame = smp_copy_frame(
                        handle,
                        image.as_mut_ptr(),
                        image.len(),
                        MAX_W * 2,
                        FORMAT_RGB565,
                    );
                    assert!(frame > 0);
                }
            });
        }
    });
    assert!(p.wait_frames(10, Duration::from_secs(10)));
    assert_eq!(lock(&p.threads).len(), 2);
}
