//! Threaded player for app frontends (Flutter through `dart:ffi`, or any C
//! host). Emulation runs on its own thread, a presenter thread hands finished
//! frames to the host's GPU surface, and the host's audio callback pulls
//! resampled PCM on the audio thread. The emulator itself stays deterministic:
//! input is latched once per frame, and every frame runs to completion under
//! the machine lock, so states, SRAM and RetroAchievements memory reads always
//! see a frame boundary.
//!
//! Pacing follows the audio device when the host pulls audio (dynamic rate
//! control keeps the queue near its target), otherwise a frame timer.
//! RetroAchievements: `smp_set_frame_callback` runs on the emulation thread
//! after each frame (call `rc_client_do_frame` there) and `smp_read_memory`
//! reads the rcheevos address space of `smp_console_id`.

use crate::genesis::vdp::MAX_W;
use crate::machine::{Machine, PortDevice, SAVE_RAM, USERS, is_cd_image};
use crate::netplay::{self, Input, Phase, Relay, RelayTransport, Session, Status, Step, Udp};
use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Pixel formats for [`Player::copy_frame`]: bytes R,G,B,A / B,G,R,A, or
/// native-endian RGB565.
pub const FORMAT_RGBA8888: u32 = 0;
pub const FORMAT_BGRA8888: u32 = 1;
pub const FORMAT_RGB565: u32 = 2;

pub const DEVICE_PAD: u32 = 0;
pub const DEVICE_PAD3: u32 = 1;
pub const DEVICE_TEAM_PLAYER: u32 = 2;
pub const DEVICE_WAYPLAY: u32 = 3;
pub const DEVICE_MASTER_TAP: u32 = 4;

/// Host callback: `(user, frame_number)` or `(user, width, height)`.
pub type FrameCallback = unsafe extern "C" fn(*mut c_void, u64);
pub type PresentCallback = unsafe extern "C" fn(*mut c_void, u32, u32);

#[derive(Clone, Copy)]
struct Hook<F> {
    f: F,
    user: usize,
}

/// A host callback. `calling` is held while it runs, so a setter can wait
/// for a call that may still be using the previous `user` pointer.
struct Slot<F> {
    hook: Mutex<Option<Hook<F>>>,
    calling: Mutex<()>,
}

impl<F: Copy> Slot<F> {
    fn new() -> Self {
        Self {
            hook: Mutex::new(None),
            calling: Mutex::new(()),
        }
    }

    /// Replace the callback. Once this returns the previous one is neither
    /// running nor called again, unless this thread is inside that call
    /// (a callback clearing itself), which then finishes normally.
    fn set(&self, hook: Option<Hook<F>>) {
        *lock(&self.hook) = hook;
        if CALLING.with(Cell::get) != self.id() {
            drop(lock(&self.calling));
        }
    }

    /// Run `f` with the current callback, if there is one.
    fn call(&self, f: impl FnOnce(Hook<F>)) {
        let _calling = lock(&self.calling);
        let Some(hook) = *lock(&self.hook) else {
            return;
        };
        let outer = CALLING.with(|c| c.replace(self.id()));
        f(hook);
        CALLING.with(|c| c.set(outer));
    }

    fn id(&self) -> *const () {
        (self as *const Self).cast()
    }
}

#[derive(Default)]
struct Run {
    started: bool,
    paused: bool,
    quit: bool,
    stop_at: Option<u64>,
}

#[derive(Default)]
struct Video {
    pixels: Vec<u32>,
    w: usize,
    h: usize,
    /// Frame number of `pixels`, 0 before the first is published.
    seq: u64,
    /// Frames run by the latest update, published or not. `frames` counts
    /// a frame before the frame callback, and so before it is published.
    ran: u64,
}

struct Audio {
    queue: VecDeque<(i16, i16)>,
    in_rate: f64,
    out_rate: f64,
    phase: f64,
    last_read: Option<Instant>,
    /// Netplay clock trim: negative slows consumption (and so emulation).
    bias: f64,
}

impl Audio {
    /// Target queue length in source frames (about 64 ms).
    fn target(&self) -> usize {
        (self.in_rate * 0.064) as usize
    }

    fn active(&self) -> bool {
        self.out_rate > 0.0
            && self
                .last_read
                .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
    }

    /// No sample or interpolation offset can cross a change of timeline.
    fn discard(&mut self) {
        self.queue.clear();
        self.phase = 0.0;
    }

    fn enqueue(&mut self, samples: &[i16], fast_forward: bool) {
        if self.out_rate <= 0.0 {
            return;
        }
        self.queue
            .extend(samples.as_chunks::<2>().0.iter().map(|&[l, r]| (l, r)));
        // A stopped device or fast-forward must not leave a quarter
        // second of old sound for the next callback. While pacing, keep
        // the extra frame that makes the producer wait.
        let cap = if fast_forward || !self.active() {
            self.target()
        } else {
            self.target() * 4
        };
        let excess = self.queue.len().saturating_sub(cap);
        if excess != 0 {
            self.queue.drain(..excess);
            self.phase = 0.0;
        }
    }

    /// Linear-interpolated resampling with +/-0.5% dynamic rate control.
    fn read(&mut self, out: &mut [i16], fps: f64) -> usize {
        if self.out_rate <= 0.0 {
            return 0;
        }
        self.last_read = Some(Instant::now());
        let target = self.target().max(1) as f64;
        // The producer waits only after a whole emulated frame
        // crosses the target. This much overshoot is normal and
        // must not continuously accelerate a healthy device clock.
        let high = target + (self.in_rate / fps).ceil();
        let level = self.queue.len() as f64;
        let fill = (level - level.clamp(target, high)) / target;
        let step = self.in_rate / self.out_rate * (1.0 + 0.005 * fill.clamp(-1.0, 1.0) + self.bias);
        let frames = out.len() / 2;
        for k in 0..frames {
            let (a, b) = match (self.queue.front(), self.queue.get(1)) {
                (Some(&a), Some(&b)) => (a, b),
                (Some(&a), None) => (a, a),
                _ => {
                    self.phase = 0.0;
                    out[k * 2..].fill(0);
                    return frames;
                }
            };
            let t = self.phase.clamp(0.0, 1.0);
            let lerp = |x: i16, y: i16| (x as f64 + (y as f64 - x as f64) * t) as i16;
            out[k * 2] = lerp(a.0, b.0);
            out[k * 2 + 1] = lerp(a.1, b.1);
            self.phase += step;
            while self.phase >= 1.0 && !self.queue.is_empty() {
                self.phase -= 1.0;
                self.queue.pop_front();
            }
            if self.queue.is_empty() {
                self.phase = 0.0;
            }
        }
        frames
    }
}

struct Shared {
    machine: Mutex<Machine>,
    pads: [AtomicU32; USERS],
    pointer: AtomicU64,
    run: Mutex<Run>,
    run_cv: Condvar,
    video: Mutex<Video>,
    video_cv: Condvar,
    audio: Mutex<Audio>,
    audio_cv: Condvar,
    frames: AtomicU64,
    fast_forward: AtomicBool,
    frameskip: AtomicU32,
    busy_ns: AtomicU64,
    fps: f64,
    frame_hook: Slot<FrameCallback>,
    present_hook: Slot<PresentCallback>,
    net: Mutex<Option<Net>>,
    /// Battery RAM came from a netplay host, so it is not written over this
    /// device's save until a local state replaces it.
    sram_borrowed: AtomicBool,
}

impl Shared {
    // Called with the machine locked. The producer enqueues a completed
    // frame under the same lock, so it cannot post old PCM after a load.
    fn discard_audio(&self) {
        lock(&self.audio).discard();
        self.audio_cv.notify_all();
    }
}

struct Net {
    session: Session,
    relay: Option<Arc<Mutex<Relay>>>,
    /// Frames until the frame timer may skip again to let peers catch up.
    credit: u32,
}

thread_local! {
    /// Machine owned by the emulation thread while a frame callback runs, so
    /// callbacks can read memory without re-locking.
    static IN_FRAME: Cell<*const Machine> = const { Cell::new(std::ptr::null()) };
    /// The [`Slot`] whose callback this thread is running.
    static CALLING: Cell<*const ()> = const { Cell::new(std::ptr::null()) };
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A loaded game plus its worker threads.
pub struct Player {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    sram_writer: Mutex<()>,
    sram_path: Option<PathBuf>,
}

impl Player {
    /// Load content by extension (`.md/.bin/.gen/.smd`, `.sms`, `.gg`,
    /// `.sg/.sc`, Sega CD `.cue/.iso` with the BIOS from `system_dir`) and
    /// restore `<save_dir>/<name>.srm` if present.
    pub fn open(path: &Path, system_dir: &Path, save_dir: Option<&Path>) -> Option<Self> {
        let name = path.to_str()?;
        let mut machine = if is_cd_image(name) {
            Machine::load_cd(name, system_dir)?
        } else {
            let rom = std::fs::read(path).ok()?;
            Machine::load(&rom, Some(name))?
        };
        let sram_path = save_dir.and_then(|d| {
            let mut name = path.file_stem()?.to_os_string();
            name.push(".srm");
            Some(d.join(name))
        });
        if let (Some(p), Some(ram)) = (&sram_path, machine.memory(SAVE_RAM))
            && let Ok(data) = std::fs::read(p)
        {
            let n = data.len().min(ram.len());
            ram[..n].copy_from_slice(&data[..n]);
        }
        let (fps, rate) = machine.timing();
        let shared = Arc::new(Shared {
            machine: Mutex::new(machine),
            pads: Default::default(),
            pointer: AtomicU64::new(0),
            run: Mutex::default(),
            run_cv: Condvar::new(),
            video: Mutex::default(),
            video_cv: Condvar::new(),
            audio: Mutex::new(Audio {
                queue: VecDeque::new(),
                in_rate: rate,
                out_rate: 0.0,
                phase: 0.0,
                last_read: None,
                bias: 0.0,
            }),
            audio_cv: Condvar::new(),
            frames: AtomicU64::new(0),
            fast_forward: AtomicBool::new(false),
            frameskip: AtomicU32::new(0),
            busy_ns: AtomicU64::new(0),
            fps,
            frame_hook: Slot::new(),
            present_hook: Slot::new(),
            net: Mutex::new(None),
            sram_borrowed: AtomicBool::new(false),
        });
        Some(Self {
            shared,
            threads: Mutex::default(),
            sram_writer: Mutex::default(),
            sram_path,
        })
    }

    /// Start the emulation and presenter threads (idempotent).
    pub fn start(&self) {
        {
            let mut run = lock(&self.shared.run);
            if run.started || run.quit {
                return;
            }
            run.started = true;
        }
        let sh = self.shared.clone();
        let emu = std::thread::Builder::new()
            .name("sega-emu".into())
            .spawn(move || emulate(&sh));
        let sh = self.shared.clone();
        let present = std::thread::Builder::new()
            .name("sega-present".into())
            .spawn(move || present(&sh));
        lock(&self.threads).extend(emu.into_iter().chain(present));
    }

    pub fn set_paused(&self, paused: bool) {
        lock(&self.shared.run).paused = paused;
        self.shared.run_cv.notify_all();
    }

    /// Pause automatically once `frame` frames have run (tests, replays).
    pub fn stop_at(&self, frame: Option<u64>) {
        lock(&self.shared.run).stop_at = frame;
        self.shared.run_cv.notify_all();
    }

    /// Block until the emulation thread has run `frame` frames and published
    /// those it publishes, or `timeout`.
    pub fn wait_frames(&self, frame: u64, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        let mut v = lock(&self.shared.video);
        while v.ran < frame {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            v = self
                .shared
                .video_cv
                .wait_timeout(v, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    pub fn set_fast_forward(&self, on: bool) {
        // Netplay ignores fast-forward, including the transition back.
        let offline = !self.net_active();
        let mut audio = lock(&self.shared.audio);
        if self.shared.fast_forward.swap(on, Relaxed) && !on && offline {
            audio.discard();
        }
        self.shared.audio_cv.notify_all();
    }

    /// Publish only every `n + 1`th frame (emulation still runs every frame).
    pub fn set_frameskip(&self, n: u32) {
        self.shared.frameskip.store(n, Relaxed);
    }

    /// Genesis button mask (`genesis::io::button`) for player `user` (0-7,
    /// in port then multitap order, as in libretro). SMS-family pads use the
    /// same mask (B = button 1, C = button 2, Start = Pause/Start).
    pub fn set_buttons(&self, user: usize, buttons: u16) {
        if let Some(p) = self.shared.pads.get(user) {
            p.store(buttons as u32, Relaxed);
        }
    }

    /// Pointer in libretro units (-0x7fff..=0x7fff), for the Pico pen and tablets.
    pub fn set_pointer(&self, x: i16, y: i16, pressed: bool) {
        let v = (x as u16 as u64) | (y as u16 as u64) << 16 | (pressed as u64) << 32;
        self.shared.pointer.store(v, Relaxed);
    }

    pub fn frame_count(&self) -> u64 {
        self.shared.frames.load(Relaxed)
    }

    pub fn fps(&self) -> f64 {
        self.shared.fps
    }

    /// Emulation time of the last frame as a fraction of the frame period:
    /// below 1.0 the device keeps full speed.
    pub fn load(&self) -> f64 {
        self.shared.busy_ns.load(Relaxed) as f64 * 1e-9 * self.shared.fps
    }

    /// Latest published frame size.
    pub fn video_size(&self) -> (usize, usize) {
        let v = lock(&self.shared.video);
        (v.w, v.h)
    }

    /// Convert the latest frame into `dst` (rows of `pitch` bytes); returns its
    /// frame number, or 0 if none yet or `dst` is too small.
    pub fn copy_frame(&self, dst: &mut [u8], pitch: usize, format: u32) -> u64 {
        let v = lock(&self.shared.video);
        let bpp = if format == FORMAT_RGB565 { 2 } else { 4 };
        let Some(row_bytes) = v.w.checked_mul(bpp) else {
            return 0;
        };
        let Some(needed) = pitch
            .checked_mul(v.h.saturating_sub(1))
            .and_then(|n| n.checked_add(row_bytes))
        else {
            return 0;
        };
        if v.seq == 0 || v.w == 0 || v.h == 0 || pitch < row_bytes || dst.len() < needed {
            return 0;
        }
        for (row, out) in v.pixels.chunks_exact(v.w).zip(dst.chunks_mut(pitch)) {
            for (&p, o) in row.iter().zip(out.chunks_exact_mut(bpp)) {
                match format {
                    FORMAT_BGRA8888 => o.copy_from_slice(&(p | 0xff00_0000).to_le_bytes()),
                    FORMAT_RGB565 => {
                        let v = (p >> 8 & 0xf800) | (p >> 5 & 0x07e0) | (p >> 3 & 0x1f);
                        o.copy_from_slice(&(v as u16).to_ne_bytes());
                    }
                    _ => o.copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 0xff]),
                }
            }
        }
        v.seq
    }

    /// Output rate of the host audio device (0 disables audio pacing).
    pub fn set_audio_rate(&self, rate: u32) {
        let mut audio = lock(&self.shared.audio);
        audio.out_rate = rate as f64;
        if rate == 0 {
            audio.discard();
            audio.last_read = None;
            self.shared.audio_cv.notify_all();
        }
    }

    /// Fill interleaved stereo `out` at the device rate; returns frames written.
    pub fn read_audio(&self, out: &mut [i16]) -> usize {
        let n = lock(&self.shared.audio).read(out, self.shared.fps);
        self.shared.audio_cv.notify_all();
        n
    }

    /// Set or clear the frame callback. Waits for a call of the previous one
    /// running on another thread, so its `user` data can be freed afterwards.
    pub fn set_frame_callback(&self, hook: Option<(FrameCallback, *mut c_void)>) {
        self.shared.frame_hook.set(hook.map(|(f, u)| Hook {
            f,
            user: u as usize,
        }));
    }

    /// Set or clear the present callback; waits like [`Self::set_frame_callback`].
    pub fn set_present_callback(&self, hook: Option<(PresentCallback, *mut c_void)>) {
        self.shared.present_hook.set(hook.map(|(f, u)| Hook {
            f,
            user: u as usize,
        }));
    }

    fn net_active(&self) -> bool {
        lock(&self.shared.net)
            .as_ref()
            .is_some_and(|n| n.session.phase() != Phase::Ended)
    }

    /// Selects a pad or multitap on port 0 or 1 ([`DEVICE_PAD`] etc.), taking
    /// effect at the next frame boundary. False if the system lacks it or if a
    /// netplay session is active.
    pub fn set_port_device(&self, port: usize, device: u32) -> bool {
        let Some(d) = PortDevice::from_code(device) else {
            return false;
        };
        self.with_machine(|m| !self.net_active() && m.set_port_device(port, d))
    }

    /// Players the current port devices accept.
    pub fn user_count(&self) -> usize {
        self.with_machine(|m| m.user_count())
    }

    fn with_machine<T>(&self, f: impl FnOnce(&mut Machine) -> T) -> T {
        f(&mut lock(&self.shared.machine))
    }

    pub fn console_id(&self) -> u32 {
        self.with_machine(|m| m.console_id())
    }

    /// Read RetroAchievements memory; safe from the frame callback.
    pub fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let cur = IN_FRAME.with(Cell::get);
        if !cur.is_null() {
            if CALLING.with(Cell::get) != self.shared.frame_hook.id() {
                // Another player's callback already holds a machine lock.
                // Never block two callbacks reading one another's machines.
                return self
                    .shared
                    .machine
                    .try_lock()
                    .map_or(0, |m| m.ra_read(addr, buf));
            }
            // SAFETY: set only by the emulation thread while it holds the
            // machine lock and runs the frame callback on this same thread.
            return unsafe { &*cur }.ra_read(addr, buf);
        }
        self.with_machine(|m| m.ra_read(addr, buf))
    }

    pub fn reset(&self) {
        self.with_machine(|m| {
            if !self.net_active() {
                m.reset();
                self.shared.discard_audio();
            }
        });
    }

    // Only player snapshots need ownership metadata. Local states and the
    // machine states used for rollback keep their existing wire formats.
    const GUEST_STATE: &[u8] = b"SMPGUEST\x01";

    pub fn save_state(&self) -> Vec<u8> {
        self.with_machine(|m| {
            let state = m.save_state();
            if self.shared.sram_borrowed.load(Relaxed) {
                [Self::GUEST_STATE, &state].concat()
            } else {
                state
            }
        })
    }

    /// A snapshot taken while using host RAM remains read-only for battery
    /// saves, even when reopened in a different player after disconnecting.
    pub fn load_state(&self, data: &[u8]) -> bool {
        let guest = data.strip_prefix(Self::GUEST_STATE);
        self.with_machine(|m| {
            if self.net_active() || !m.load_state(guest.unwrap_or(data)) {
                return false;
            }
            self.shared.discard_audio();
            self.shared.sram_borrowed.store(guest.is_some(), Relaxed);
            true
        })
    }

    fn start_net(&self, session: Session, relay: Option<Arc<Mutex<Relay>>>) {
        let old = lock(&self.shared.net).replace(Net {
            session,
            relay,
            credit: 0,
        });
        if let Some(mut n) = old {
            n.session.end(netplay::REASON_STOPPED);
        }
        lock(&self.shared.audio).bias = 0.0;
    }

    /// Host rollback netplay over UDP for `devices` devices (2-4) on `port`
    /// (0 picks one). `users` is this device's player mask (0 = player 1);
    /// `delay` frames of input delay (0-8; 1-2 hide most LAN latency). The
    /// session starts once every guest has joined; returns the bound port.
    pub fn net_host(&self, port: u16, devices: u8, users: u8, delay: u8) -> Option<u16> {
        let t = Udp::listen(port).ok()?;
        let port = netplay::Transport::port(&t);
        let s = Session::host(Box::new(t), devices, users, delay, self.game());
        self.start_net(s, None);
        Some(port)
    }

    /// Join a host at `address` (`host:port`, default port 7845) as `users`
    /// (0 = next free player).
    pub fn net_join(&self, address: &str, users: u8) -> bool {
        let Ok(t) = Udp::connect(address) else {
            return false;
        };
        self.start_guest(Session::join(Box::new(t), users, self.game()), None)
    }

    /// The content fingerprint devices compare when they connect
    /// ([`Machine::content_hash`]).
    fn game(&self) -> u64 {
        lock(&self.shared.machine).content_hash()
    }

    /// Keep the last local frame and the transition to the guest session
    /// atomic. A failed write leaves the machine on its own battery RAM.
    fn start_guest(&self, session: Session, relay: Option<Arc<Mutex<Relay>>>) -> bool {
        let _writer = lock(&self.sram_writer);
        self.with_machine(|m| {
            if let Some(path) = &self.sram_path
                && !self.shared.sram_borrowed.load(Relaxed)
                && let Some(ram) = m.memory(SAVE_RAM)
                && !write_atomic(path, ram)
            {
                return false;
            }
            self.start_net(session, relay);
            true
        })
    }

    /// Like [`Self::net_host`]/[`Self::net_join`], but the app carries the
    /// packets ([`Self::net_next_packet`], [`Self::net_receive`]), e.g. over a
    /// relay server. A guest's host is endpoint 0.
    /// A failed pre-join battery save leaves the relay idle.
    pub fn net_relay(&self, host: bool, devices: u8, users: u8, delay: u8) {
        let relay = Arc::new(Mutex::new(Relay::default()));
        let t = Box::new(RelayTransport(relay.clone()));
        if host {
            self.start_net(
                Session::host(t, devices, users, delay, self.game()),
                Some(relay),
            );
        } else if !self.start_guest(Session::join(t, users, self.game()), Some(relay)) {
            self.net_stop();
        }
    }

    fn relay(&self) -> Option<Arc<Mutex<Relay>>> {
        lock(&self.shared.net).as_ref()?.relay.clone()
    }

    /// Deliver a packet from relay `endpoint`.
    pub fn net_receive(&self, endpoint: u32, data: &[u8]) {
        if let Some(r) = self.relay() {
            let mut q = lock(&r);
            if q.inbox.len() < 1024 {
                q.inbox.push_back((endpoint, data.to_vec()));
            }
        }
    }

    /// Next packet to send through the relay: (endpoint, length) copied into
    /// `buf` (dropped if it does not fit).
    pub fn net_next_packet(&self, buf: &mut [u8]) -> Option<(u32, usize)> {
        let r = self.relay()?;
        let mut q = lock(&r);
        while let Some((ep, data)) = q.outbox.pop_front() {
            if data.len() <= buf.len() {
                buf[..data.len()].copy_from_slice(&data);
                return Some((ep, data.len()));
            }
        }
        None
    }

    /// Leave the session (the game keeps running locally).
    pub fn net_stop(&self) {
        if let Some(mut n) = lock(&self.shared.net).take() {
            n.session.end(netplay::REASON_STOPPED);
        }
        lock(&self.shared.audio).bias = 0.0;
    }

    pub fn net_status(&self) -> Status {
        lock(&self.shared.net)
            .as_ref()
            .map_or_else(Status::default, |n| n.session.status())
    }

    /// Write battery RAM to `<save_dir>/<name>.srm`; true if there is none.
    /// A netplay guest holds the host's battery RAM, which would replace its
    /// own save, so it writes nothing (and returns true) until it loads a
    /// local state.
    pub fn save_sram(&self) -> bool {
        let Some(path) = &self.sram_path else {
            return true;
        };
        // Serialize snapshots and writes with guest joins, so an older
        // in-flight save cannot replace the final pre-join save.
        let _writer = lock(&self.sram_writer);
        // Copy under the lock; write without holding up the emulation thread.
        let ram = self.with_machine(|m| {
            if self.shared.sram_borrowed.load(Relaxed) {
                return None;
            }
            m.memory(SAVE_RAM).map(|ram| ram.to_vec())
        });
        ram.is_none_or(|ram| write_atomic(path, &ram))
    }

    fn shutdown(&self) {
        {
            let mut run = lock(&self.shared.run);
            if run.quit {
                return;
            }
            run.quit = true;
            self.shared.run_cv.notify_all();
        }
        {
            let _a = lock(&self.shared.audio);
            self.shared.audio_cv.notify_all();
        }
        {
            let _v = lock(&self.shared.video);
            self.shared.video_cv.notify_all();
        }
        let workers = std::mem::take(&mut *lock(&self.threads));
        for t in workers {
            let _ = t.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shutdown();
        self.save_sram();
    }
}

/// Write through `<path>.tmp` and a rename, so a crash or power loss while
/// saving leaves the previous file rather than a truncated one.
fn write_atomic(path: &Path, data: &[u8]) -> bool {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = std::fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    // Make the rename itself durable where directories can be synced.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    true
}

enum NetRun {
    Offline,
    Ran(Vec<i16>),
    /// Nothing ran; sleep, and with `true` also push the frame timer back.
    Idle(Duration, bool),
}

/// One netplay iteration on the emulation thread (machine lock held).
fn net_frame(
    sh: &Shared,
    m: &mut Machine,
    users: &[u16; USERS],
    ptr: u64,
    publish: bool,
) -> NetRun {
    let mut g = lock(&sh.net);
    let Some(net) = g.as_mut() else {
        return NetRun::Offline;
    };
    let s = &mut net.session;
    let was_guest = s.adopted_host_state();
    s.poll(m);
    if !was_guest && s.adopted_host_state() {
        sh.discard_audio();
        sh.sram_borrowed.store(true, Relaxed);
    }
    match s.phase() {
        Phase::Ended => {
            lock(&sh.audio).bias = 0.0;
            NetRun::Offline
        }
        Phase::Running => {
            let ahead = s.ahead();
            let mut audio = lock(&sh.audio);
            if audio.active() {
                audio.bias = -(ahead.clamp(0.0, 4.0) as f64) * 0.0025;
            } else if ahead >= 1.0 && net.credit == 0 {
                net.credit = 10;
                return NetRun::Idle(Duration::from_secs_f64(1.0 / sh.fps), true);
            }
            drop(audio);
            net.credit = net.credit.saturating_sub(1);
            let input = Input {
                pads: *users,
                pointer: ptr,
            };
            match s.step(m, input, publish) {
                Step::Ran(a) => NetRun::Ran(a),
                Step::Stall => NetRun::Idle(Duration::from_millis(1), false),
            }
        }
        _ => NetRun::Idle(Duration::from_millis(2), false),
    }
}

fn quit(sh: &Shared) -> bool {
    lock(&sh.run).quit
}

fn emulate(sh: &Shared) {
    let period = Duration::from_secs_f64(1.0 / sh.fps);
    let mut next = Instant::now();
    let mut frame = Vec::new();
    let mut samples = Vec::new();
    loop {
        {
            let mut run = lock(&sh.run);
            loop {
                if run.quit {
                    return;
                }
                let done = run.stop_at.is_some_and(|n| sh.frames.load(Relaxed) >= n);
                if !run.paused && !done {
                    break;
                }
                run = sh.run_cv.wait(run).unwrap_or_else(|e| e.into_inner());
                next = Instant::now();
            }
        }
        let start = Instant::now();
        let users = sh.pads.each_ref().map(|p| p.load(Relaxed) as u16);
        let ptr = sh.pointer.load(Relaxed);
        let pointer = (ptr as i16, (ptr >> 16) as i16, ptr >> 32 & 1 != 0);
        let n = sh.frames.load(Relaxed) + 1;
        let publish = n.is_multiple_of(sh.frameskip.load(Relaxed) as u64 + 1);
        let mut netplay = false;
        let (w, h, ff) = {
            let mut m = lock(&sh.machine);
            m.recycle_audio(std::mem::take(&mut samples));
            let audio = match net_frame(sh, &mut m, &users, ptr, publish) {
                NetRun::Offline => {
                    m.set_draw(publish);
                    let pads = m.route_users(&users);
                    m.run(pads, pointer)
                }
                NetRun::Ran(a) => {
                    netplay = true;
                    a
                }
                NetRun::Idle(d, push_back) => {
                    drop(m);
                    std::thread::sleep(d);
                    if push_back {
                        next += period;
                    }
                    continue;
                }
            };
            let (src, w, h) = m.video();
            if publish {
                frame.clear();
                for row in src.chunks(MAX_W).take(h) {
                    frame.extend_from_slice(&row[..w]);
                }
            }
            sh.frames.store(n, Relaxed);
            sh.frame_hook.call(|hook| {
                IN_FRAME.with(|c| c.set(&*m));
                // SAFETY: host-registered callback; the pointer it reads is
                // valid while the guard is held.
                let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
                    (hook.f)(hook.user as *mut c_void, n)
                }));
                IN_FRAME.with(|c| c.set(std::ptr::null()));
            });
            let mut a = lock(&sh.audio);
            let ff = sh.fast_forward.load(Relaxed) && !netplay;
            a.enqueue(&audio, ff);
            samples = audio;
            (w, h, ff)
        };
        {
            let mut v = lock(&sh.video);
            if publish {
                std::mem::swap(&mut v.pixels, &mut frame);
                (v.w, v.h, v.seq) = (w, h, n);
            }
            v.ran = n;
            sh.video_cv.notify_all();
        }
        sh.busy_ns.store(start.elapsed().as_nanos() as u64, Relaxed);
        if ff {
            continue;
        }
        // Never wait for the device while holding the machine lock.
        let mut a = lock(&sh.audio);
        if a.active() {
            while a.queue.len() > a.target() && a.active() && !quit(sh) {
                a = sh
                    .audio_cv
                    .wait_timeout(a, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                if sh.fast_forward.load(Relaxed) && !netplay {
                    break;
                }
            }
            next = Instant::now();
        } else {
            drop(a);
            next += period;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > period * 4 {
                next = now;
            }
        }
    }
}

fn present(sh: &Shared) {
    let mut seen = 0;
    loop {
        let (w, h) = {
            let mut v = lock(&sh.video);
            while v.seq == seen && !quit(sh) {
                v = sh.video_cv.wait(v).unwrap_or_else(|e| e.into_inner());
            }
            if quit(sh) {
                return;
            }
            seen = v.seq;
            (v.w as u32, v.h as u32)
        };
        sh.present_hook.call(|hook| {
            // SAFETY: host-registered callback; only its own slot is locked.
            let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
                (hook.f)(hook.user as *mut c_void, w, h)
            }));
        });
    }
}

// ---- C API (`include/sega_player.h`) ----

fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// # Safety
/// `p` must be null or a live pointer from [`smp_open`].
unsafe fn player<'a>(p: *mut Player) -> Option<&'a Player> {
    // SAFETY: caller contract.
    unsafe { p.as_ref() }
}

/// # Safety
/// `s` must be null or a NUL-terminated string.
unsafe fn path<'a>(s: *const c_char) -> Option<&'a Path> {
    // SAFETY: caller contract.
    (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_str().ok().map(Path::new))?
}

/// Open content; returns null on failure. `save_dir` may be null.
///
/// # Safety
/// Arguments are NUL-terminated strings (or null for `save_dir`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn smp_open(
    content: *const c_char,
    system_dir: *const c_char,
    save_dir: *const c_char,
) -> *mut Player {
    guard(std::ptr::null_mut(), || {
        // SAFETY: caller contract.
        let (Some(c), sys, save) = (
            unsafe { path(content) },
            unsafe { path(system_dir) },
            unsafe { path(save_dir) },
        ) else {
            return std::ptr::null_mut();
        };
        Player::open(c, sys.unwrap_or(Path::new(".")), save)
            .map_or(std::ptr::null_mut(), |p| Box::into_raw(Box::new(p)))
    })
}

/// Stop threads, write SRAM and free the player.
///
/// # Safety
/// The host must finish its calls before closing and never use `p` again.
/// Do not close from either worker callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn smp_close(p: *mut Player) {
    if !p.is_null() {
        guard((), || {
            // A worker callback may still be reading through the C handle.
            // Join it before reclaiming exclusive ownership of the Box.
            unsafe { &*p }.shutdown();
            // SAFETY: caller contract, and both workers have stopped.
            drop(unsafe { Box::from_raw(p) });
        });
    }
}

macro_rules! api {
    ($(#[$m:meta])* fn $name:ident($($a:ident: $t:ty),*) -> $r:ty = $d:expr, |$p:ident| $body:expr) => {
        $(#[$m])*
        ///
        /// # Safety
        /// `p` is null or a live player from `smp_open`; pointer arguments
        /// are valid for the lengths given.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(p: *mut Player $(, $a: $t)*) -> $r {
            // SAFETY: caller contract.
            guard($d, || match unsafe { player(p) } {
                Some($p) => $body,
                None => $d,
            })
        }
    };
}

api!(/// Start the emulation and presenter threads.
    fn smp_start() -> () = (), |p| p.start());
api!(fn smp_set_paused(paused: bool) -> () = (), |p| p.set_paused(paused));
api!(fn smp_set_fast_forward(on: bool) -> () = (), |p| p.set_fast_forward(on));
api!(fn smp_set_frameskip(n: u32) -> () = (), |p| p.set_frameskip(n));
api!(fn smp_set_buttons(user: u32, buttons: u32) -> () = (), |p| p.set_buttons(user as usize, buttons as u16));
api!(fn smp_set_port_device(port: u32, device: u32) -> bool = false, |p| p.set_port_device(port as usize, device));
api!(fn smp_user_count() -> u32 = 0, |p| p.user_count() as u32);
api!(fn smp_set_pointer(x: i16, y: i16, pressed: bool) -> () = (), |p| p.set_pointer(x, y, pressed));
api!(fn smp_frame_count() -> u64 = 0, |p| p.frame_count());
api!(fn smp_fps() -> f64 = 0.0, |p| p.fps());
api!(/// Last frame's emulation time / frame period.
    fn smp_load() -> f64 = 0.0, |p| p.load());
api!(fn smp_console_id() -> u32 = 0, |p| p.console_id());
api!(fn smp_reset() -> () = (), |p| p.reset());
api!(fn smp_save_sram() -> bool = false, |p| p.save_sram());
api!(fn smp_set_audio_rate(rate: u32) -> () = (), |p| p.set_audio_rate(rate));
api!(fn smp_video_size(w: *mut u32, h: *mut u32) -> () = (), |p| {
    let (vw, vh) = p.video_size();
    // SAFETY: caller contract (null pointers are skipped).
    unsafe {
        if let Some(w) = w.as_mut() { *w = vw as u32; }
        if let Some(h) = h.as_mut() { *h = vh as u32; }
    }
});
api!(/// Copy the latest frame; returns its frame number (0 = none).
    fn smp_copy_frame(dst: *mut u8, size: usize, pitch: usize, format: u32) -> u64 = 0, |p| {
    if dst.is_null() { return 0; }
    // SAFETY: caller contract.
    p.copy_frame(unsafe { std::slice::from_raw_parts_mut(dst, size) }, pitch, format)
});
api!(/// Fill `frames` interleaved stereo frames at the device rate.
    fn smp_read_audio(out: *mut i16, frames: usize) -> usize = 0, |p| {
    let Some(samples) = frames.checked_mul(2) else { return 0; };
    if out.is_null() || samples > isize::MAX as usize / std::mem::size_of::<i16>() { return 0; }
    // SAFETY: caller contract.
    p.read_audio(unsafe { std::slice::from_raw_parts_mut(out, samples) })
});
api!(/// rcheevos `read_memory` for the console of `smp_console_id`.
    fn smp_read_memory(addr: u32, buf: *mut u8, len: u32) -> u32 = 0, |p| {
    if buf.is_null() { return 0; }
    // SAFETY: caller contract.
    p.read_memory(addr, unsafe { std::slice::from_raw_parts_mut(buf, len as usize) }) as u32
});
api!(fn smp_set_frame_callback(cb: Option<FrameCallback>, user: *mut c_void) -> () = (), |p| {
    p.set_frame_callback(cb.map(|f| (f, user)))
});
api!(fn smp_set_present_callback(cb: Option<PresentCallback>, user: *mut c_void) -> () = (), |p| {
    p.set_present_callback(cb.map(|f| (f, user)))
});
api!(fn smp_save_state(file: *const c_char) -> bool = false, |p| {
    // SAFETY: caller contract.
    unsafe { path(file) }.is_some_and(|f| write_atomic(f, &p.save_state()))
});
api!(fn smp_load_state(file: *const c_char) -> bool = false, |p| {
    // SAFETY: caller contract.
    unsafe { path(file) }
        .and_then(|f| std::fs::read(f).ok())
        .is_some_and(|d| p.load_state(&d))
});

api!(/// Host UDP netplay; returns the bound port (0 on failure).
    fn smp_net_host(port: u16, devices: u32, users: u32, delay: u32) -> u32 = 0, |p| {
    p.net_host(port, devices as u8, users as u8, delay as u8).map_or(0, u32::from)
});
api!(/// Join a UDP netplay host at `address` (`host[:port]`).
    fn smp_net_join(address: *const c_char, users: u32) -> bool = false, |p| {
    if address.is_null() { return false; }
    // SAFETY: caller contract.
    unsafe { CStr::from_ptr(address) }.to_str().is_ok_and(|a| p.net_join(a, users as u8))
});
api!(/// Netplay whose packets the host app carries (relay servers).
    fn smp_net_relay(host: bool, devices: u32, users: u32, delay: u32) -> () = (), |p| {
    p.net_relay(host, devices as u8, users as u8, delay as u8)
});
api!(fn smp_net_receive(endpoint: u32, data: *const u8, len: usize) -> () = (), |p| {
    if data.is_null() { return; }
    // SAFETY: caller contract.
    p.net_receive(endpoint, unsafe { std::slice::from_raw_parts(data, len) })
});
api!(/// Pop the next relay packet into `buf`; returns its length (0 = none).
    fn smp_net_next_packet(endpoint: *mut u32, buf: *mut u8, cap: usize) -> usize = 0, |p| {
    if buf.is_null() { return 0; }
    // SAFETY: caller contract.
    let out = unsafe { std::slice::from_raw_parts_mut(buf, cap) };
    p.net_next_packet(out).map_or(0, |(ep, n)| {
        // SAFETY: caller contract (null is skipped).
        if let Some(e) = unsafe { endpoint.as_mut() } { *e = ep; }
        n
    })
});
api!(fn smp_net_stop() -> () = (), |p| p.net_stop());
api!(/// Fill `out` (may be null); returns the session state (0 = none).
    fn smp_net_status(out: *mut Status) -> u32 = 0, |p| {
    let s = p.net_status();
    // SAFETY: caller contract (null is skipped).
    if let Some(o) = unsafe { out.as_mut() } { *o = s; }
    s.state
});

#[cfg(test)]
mod tests;
