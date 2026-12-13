//! Rollback netplay for the threaded player. Every device runs the whole
//! machine; a frame's input is the union of each device's local players
//! (disjoint user masks). Local input is scheduled `delay` frames ahead,
//! remote input that has not arrived yet is predicted to repeat, and when the
//! real input differs the machine is restored from the state ring and the
//! frames since are re-run. A device never runs more than [`MAX_ROLLBACK`]
//! frames past the last frame whose inputs all arrived. Every [`SYNC_EVERY`]
//! confirmed frames the devices compare a hash of the save state.
//!
//! Topology is a star of up to [`MAX_PEERS`] devices: guests talk only to the
//! host, which forwards every device's input to the others. Before frame 0 the
//! host sends its save state (which carries SRAM) and port devices, so every
//! device starts identical. Packets go over UDP or through the app ([`Relay`]),
//! e.g. a relay server for devices that cannot reach each other directly.

use crate::machine::{Machine, PortDevice, USERS};
use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_PEERS: usize = 4;
pub const MAX_ROLLBACK: u32 = 8;
pub const SYNC_EVERY: u32 = 60;
pub const DEFAULT_PORT: u16 = 7845;
/// Largest packet: input packets stay below a 1,280-byte IPv6 MTU.
pub const MAX_PACKET: usize = 1280;
const WINDOW: u32 = 256;
const MAX_BLOCK: u32 = 12;
const CHUNK: usize = 1024;
const CHUNK_WINDOW: usize = 64;
const MAX_STATE: u32 = 4 * 1024 * 1024;
const RESEND: Duration = Duration::from_millis(40);
const TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MAGIC: [u8; 4] = *b"SMN1";
/// 2: the game check compares the loaded content, not the file's first MiB.
const VERSION: u8 = 2;

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const REJECT: u8 = 3;
const STATE: u8 = 4;
const READY: u8 = 5;
const INPUT: u8 = 6;
const HASH: u8 = 7;
const BYE: u8 = 8;

/// Why a session ended ([`Status::reason`]).
pub const REASON_NONE: u32 = 0;
pub const REASON_TIMEOUT: u32 = 1;
pub const REASON_LEFT: u32 = 2;
pub const REASON_REJECTED: u32 = 3;
pub const REASON_STOPPED: u32 = 4;

/// Why a session ended with [`REASON_REJECTED`] ([`Status::reject`]). The
/// host's REJECT packet carries [`REJECT_VERSION`], [`REJECT_GAME`],
/// [`REJECT_FULL`] or [`REJECT_PLAYERS`]; one from an earlier build carries
/// none, which reads as [`REJECT_UNKNOWN`].
pub const REJECT_UNKNOWN: u32 = 0;
/// The host's build speaks another netplay protocol version.
pub const REJECT_VERSION: u32 = 1;
/// The host plays another game (or the same game as another console).
pub const REJECT_GAME: u32 = 2;
/// The session already has all its devices.
pub const REJECT_FULL: u32 = 3;
/// The players asked for are taken, or no player is free.
pub const REJECT_PLAYERS: u32 = 4;
/// A state did not load: the host's, when joining, or a saved frame that a
/// rollback needed.
pub const REJECT_STATE: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Connecting = 1,
    Syncing = 2,
    Running = 3,
    Ended = 4,
}

/// One frame of input from one device: pad masks for its users and, from the
/// host only, the pointer (packed as in the player).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Input {
    pub pads: [u16; USERS],
    pub pointer: u64,
}

impl Input {
    fn masked(mut self, users: u8, pointer: bool) -> Self {
        for (u, p) in self.pads.iter_mut().enumerate() {
            if users >> u & 1 == 0 {
                *p = 0;
            }
        }
        if !pointer {
            self.pointer = 0;
        }
        self
    }
}

/// Session counters for the app (C `smp_net_status`).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Status {
    /// 0 idle, else a [`Phase`].
    pub state: u32,
    pub peer: u32,
    pub peers: u32,
    /// This device's user mask.
    pub users: u32,
    pub delay: u32,
    pub reason: u32,
    pub frame: u64,
    pub rollbacks: u64,
    pub rollback_frames: u64,
    pub stalls: u64,
    pub syncs: u32,
    pub desyncs: u32,
    pub rtt_ms: u32,
    /// Local UDP port (0 for relayed sessions).
    pub port: u32,
    /// With [`REASON_REJECTED`], why: a `REJECT_*` value.
    pub reject: u32,
}

pub trait Transport: Send {
    fn send(&mut self, endpoint: u32, data: &[u8]);
    /// Next received packet as (endpoint, length), or None when drained.
    fn recv(&mut self, buf: &mut [u8; MAX_PACKET]) -> Option<(u32, usize)>;
    fn port(&self) -> u16 {
        0
    }
}

/// Non-blocking UDP; endpoints index the addresses packets came from (a
/// guest's endpoint 0 is the host), each with the socket that reaches it.
pub struct Udp {
    socks: Vec<UdpSocket>,
    peers: Vec<(usize, SocketAddr)>,
}

impl Udp {
    /// Listen on `port` (0 picks one) over IPv6 and IPv4, so guests on
    /// IPv6-only networks can join. The IPv6 socket also takes IPv4 where the
    /// system makes it dual-stack (the default on Linux, Android, macOS and
    /// iOS); an IPv4 socket is added on the same port where one can still be
    /// bound (Windows makes IPv6 sockets IPv6-only). Without IPv6, IPv4 alone.
    pub fn listen(port: u16) -> io::Result<Self> {
        let mut socks = Vec::new();
        match UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)) {
            Ok(v6) => {
                let port = v6.local_addr()?.port();
                socks.push(v6);
                if let Ok(v4) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
                    socks.push(v4);
                }
            }
            Err(_) => socks.push(UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?),
        }
        for s in &socks {
            s.set_nonblocking(true)?;
        }
        Ok(Self {
            socks,
            peers: Vec::new(),
        })
    }

    /// `address` is `host:port`, `[v6]:port` or a bare host ([`DEFAULT_PORT`]).
    pub fn connect(address: &str) -> io::Result<Self> {
        let target = address
            .to_socket_addrs()
            .or_else(|_| (address, DEFAULT_PORT).to_socket_addrs())?
            .next()
            .ok_or(io::ErrorKind::NotFound)?;
        let any: SocketAddr = if target.is_ipv4() {
            (Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let sock = UdpSocket::bind(any)?;
        sock.set_nonblocking(true)?;
        Ok(Self {
            socks: vec![sock],
            peers: vec![(0, target)],
        })
    }
}

impl Transport for Udp {
    fn send(&mut self, endpoint: u32, data: &[u8]) {
        if let Some(&(s, a)) = self.peers.get(endpoint as usize) {
            let _ = self.socks[s].send_to(data, a);
        }
    }

    fn recv(&mut self, buf: &mut [u8; MAX_PACKET]) -> Option<(u32, usize)> {
        for _ in 0..16 {
            let mut idle = true;
            for (s, sock) in self.socks.iter().enumerate() {
                match sock.recv_from(buf) {
                    Ok((n, a)) => {
                        let ep = match self.peers.iter().position(|&p| p == (s, a)) {
                            Some(i) => i,
                            None if self.peers.len() < 64 => {
                                self.peers.push((s, a));
                                self.peers.len() - 1
                            }
                            None => {
                                idle = false;
                                continue;
                            }
                        };
                        return Some((ep as u32, n));
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    // ICMP port-unreachable surfaces as ConnectionReset on some OSes.
                    Err(_) => idle = false,
                }
            }
            if idle {
                return None;
            }
        }
        None
    }

    fn port(&self) -> u16 {
        self.socks[0].local_addr().map_or(0, |a| a.port())
    }
}

/// Packet queues for an app-provided transport: the app moves `outbox`
/// packets to the endpoint they name and pushes what it receives to `inbox`.
#[derive(Default)]
pub struct Relay {
    pub inbox: VecDeque<(u32, Vec<u8>)>,
    pub outbox: VecDeque<(u32, Vec<u8>)>,
}

pub struct RelayTransport(pub Arc<Mutex<Relay>>);

impl RelayTransport {
    fn queues(&self) -> std::sync::MutexGuard<'_, Relay> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Transport for RelayTransport {
    fn send(&mut self, endpoint: u32, data: &[u8]) {
        let mut q = self.queues();
        if q.outbox.len() >= 1024 {
            q.outbox.pop_front();
        }
        q.outbox.push_back((endpoint, data.to_vec()));
    }

    fn recv(&mut self, buf: &mut [u8; MAX_PACKET]) -> Option<(u32, usize)> {
        let mut q = self.queues();
        while let Some((ep, data)) = q.inbox.pop_front() {
            if data.len() <= MAX_PACKET {
                buf[..data.len()].copy_from_slice(&data);
                return Some((ep, data.len()));
            }
        }
        None
    }
}

/// Inputs of one device: `known` holds frames below `have`; `used` is what
/// each frame actually ran with (to detect mispredictions).
struct Track {
    have: u32,
    known: Vec<Input>,
    used: Vec<Input>,
}

impl Track {
    fn new(delay: u32) -> Self {
        Self {
            have: delay,
            known: vec![Input::default(); WINDOW as usize],
            used: vec![Input::default(); WINDOW as usize],
        }
    }

    fn at(&self, f: u32) -> Input {
        match f.min(self.have.wrapping_sub(1)) {
            _ if self.have == 0 => Input::default(),
            g => self.known[(g % WINDOW) as usize],
        }
    }
}

struct Link {
    endpoint: u32,
    peer: u8,
    /// The neighbour's `have` per origin.
    acks: [u32; MAX_PEERS],
    last_rx: Instant,
    remote_frame: u32,
    remote_adv: i32,
    echo: u32,
    rtt_ms: u32,
    /// Host side: bytes of the start state the guest has.
    ready: Option<u32>,
    /// When and from which offset the last state window went out.
    sent: Option<(Instant, u32)>,
}

impl Link {
    fn new(endpoint: u32, peer: u8, delay: u32) -> Self {
        Self {
            endpoint,
            peer,
            acks: [delay; MAX_PEERS],
            last_rx: Instant::now(),
            remote_frame: 0,
            remote_adv: 0,
            echo: 0,
            rtt_ms: 0,
            ready: None,
            sent: None,
        }
    }
}

pub enum Step {
    /// Audio of the newly run frame.
    Ran(Vec<i16>),
    /// Waiting for remote input (too far ahead) or not running.
    Stall,
}

pub struct Session {
    t: Box<dyn Transport>,
    host: bool,
    me: u8,
    peers: u8,
    users: [u8; MAX_PEERS],
    want_users: u8,
    delay: u32,
    game: u64,
    devices: [u8; 2],
    phase: Phase,
    reason: u32,
    reject: u32,
    tracks: Vec<Track>,
    links: Vec<Link>,
    frame: u32,
    states: VecDeque<(u32, Vec<u8>)>,
    rollback: Option<u32>,
    blob: Vec<u8>,
    total: u32,
    hashed: u32,
    local_hashes: VecDeque<(u32, u64)>,
    remote_hashes: VecDeque<(u32, u64)>,
    epoch: Instant,
    last_send: Instant,
    last_hello: Option<Instant>,
    stats: Status,
    /// A guest loaded the host's state, battery RAM included.
    adopted: bool,
}

fn header(kind: u8, sender: u8) -> Vec<u8> {
    let mut w = Vec::with_capacity(64);
    w.extend_from_slice(&MAGIC);
    w.extend_from_slice(&[kind, sender]);
    w
}

trait Put {
    fn u8(&mut self, v: u8);
    fn u32(&mut self, v: u32);
    fn u64(&mut self, v: u64);
    fn input(&mut self, v: &Input);
}

impl Put for Vec<u8> {
    fn u8(&mut self, v: u8) {
        self.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn input(&mut self, v: &Input) {
        for p in v.pads {
            self.extend_from_slice(&p.to_le_bytes());
        }
        self.u64(v.pointer);
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn input(&mut self) -> Option<Input> {
        let mut v = Input::default();
        for p in &mut v.pads {
            *p = u16::from_le_bytes(self.take(2)?.try_into().ok()?);
        }
        v.pointer = self.u64()?;
        Some(v)
    }
}

/// FNV-1a over a save state, for desync detection.
fn hash(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

impl Session {
    /// Host for `devices` devices in total (2-4). `users` is the host's user
    /// mask (0 = player 1); `game` identifies the content (0 skips the check).
    pub fn host(t: Box<dyn Transport>, devices: u8, users: u8, delay: u8, game: u64) -> Self {
        let mut s = Self::new(t, true, game);
        s.peers = devices.clamp(2, MAX_PEERS as u8);
        s.users[0] = if users == 0 { 1 } else { users };
        s.delay = delay.min(MAX_ROLLBACK as u8) as u32;
        s.reset_tracks();
        s
    }

    /// Join the host at transport endpoint 0, asking for `users` (0 = the
    /// lowest free player).
    pub fn join(t: Box<dyn Transport>, users: u8, game: u64) -> Self {
        let mut s = Self::new(t, false, game);
        s.want_users = users;
        s.links.push(Link::new(0, 0, 0));
        s
    }

    fn new(t: Box<dyn Transport>, host: bool, game: u64) -> Self {
        let now = Instant::now();
        Self {
            t,
            host,
            me: 0,
            peers: 0,
            users: [0; MAX_PEERS],
            want_users: 0,
            delay: 0,
            game,
            devices: [0; 2],
            phase: Phase::Connecting,
            reason: REASON_NONE,
            reject: REJECT_UNKNOWN,
            tracks: Vec::new(),
            links: Vec::new(),
            frame: 0,
            states: VecDeque::new(),
            rollback: None,
            blob: Vec::new(),
            total: 0,
            hashed: 0,
            local_hashes: VecDeque::new(),
            remote_hashes: VecDeque::new(),
            epoch: now,
            last_send: now,
            last_hello: None,
            stats: Status::default(),
            adopted: false,
        }
    }

    fn reset_tracks(&mut self) {
        self.tracks = (0..MAX_PEERS).map(|_| Track::new(self.delay)).collect();
        for l in &mut self.links {
            l.acks = [self.delay; MAX_PEERS];
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether this guest has loaded the host's state, so its battery RAM
    /// is now the host's.
    pub fn adopted_host_state(&self) -> bool {
        self.adopted
    }

    /// This device's user mask and whether it supplies the pointer.
    pub fn local_users(&self) -> u8 {
        self.users[self.me as usize]
    }

    pub fn status(&self) -> Status {
        Status {
            state: self.phase as u32,
            peer: self.me as u32,
            peers: self.peers as u32,
            users: self.local_users() as u32,
            delay: self.delay,
            reason: self.reason,
            frame: self.frame as u64,
            rtt_ms: self.links.iter().map(|l| l.rtt_ms).max().unwrap_or(0),
            port: self.t.port() as u32,
            reject: self.reject,
            ..self.stats
        }
    }

    /// Frames this device runs ahead of the slowest neighbour, from both
    /// sides' frame advantage (positive = should slow down).
    pub fn ahead(&self) -> f32 {
        self.links
            .iter()
            .map(|l| {
                let local = self.frame as i64 - l.remote_frame as i64;
                (local - l.remote_adv as i64) as f32 / 2.0
            })
            .fold(0.0, f32::max)
    }

    fn now_ms(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32 | 1
    }

    fn send(&mut self, endpoint: u32, data: &[u8]) {
        self.t.send(endpoint, data);
    }

    fn broadcast(&mut self, data: &[u8]) {
        for i in 0..self.links.len() {
            let ep = self.links[i].endpoint;
            self.t.send(ep, data);
        }
    }

    /// End the session, telling neighbours (no-op once ended).
    pub fn end(&mut self, reason: u32) {
        if self.phase == Phase::Ended {
            return;
        }
        let bye = header(BYE, self.me);
        if reason != REASON_REJECTED {
            for _ in 0..3 {
                self.broadcast(&bye);
            }
        }
        self.phase = Phase::Ended;
        self.reason = reason;
    }

    /// End the session as rejected, for `why` (a `REJECT_*` value).
    fn rejected(&mut self, why: u32) {
        if self.phase != Phase::Ended {
            self.reject = why;
            self.end(REASON_REJECTED);
        }
    }

    /// Receive packets and drive the handshake, state transfer, resends and
    /// timeouts. Call every frame and while stalled.
    pub fn poll(&mut self, m: &mut Machine) {
        let mut buf = [0u8; MAX_PACKET];
        while self.phase != Phase::Ended {
            let Some((ep, n)) = self.t.recv(&mut buf) else {
                break;
            };
            self.handle(ep, &buf[..n], m);
        }
        if self.phase != Phase::Ended {
            self.timers();
        }
    }

    fn handle(&mut self, ep: u32, data: &[u8], m: &mut Machine) -> Option<()> {
        let mut r = Reader(data);
        if r.take(4)? != MAGIC {
            return None;
        }
        let kind = r.u8()?;
        let _sender = r.u8()?;
        let li = self.links.iter().position(|l| l.endpoint == ep);
        if kind == HELLO && self.host {
            return self.on_hello(ep, li, &mut r, m);
        }
        let li = li?;
        self.links[li].last_rx = Instant::now();
        match kind {
            WELCOME if !self.host => self.on_welcome(&mut r),
            REJECT if !self.host => {
                // A reason this build does not know reads as unknown.
                let why = match r.u8().map(u32::from) {
                    Some(why @ REJECT_VERSION..=REJECT_PLAYERS) => why,
                    _ => REJECT_UNKNOWN,
                };
                self.rejected(why);
                Some(())
            }
            STATE if !self.host => self.on_state(&mut r, m),
            READY if self.host => {
                let n = r.u32()?;
                let l = &mut self.links[li];
                l.ready = Some(l.ready.map_or(n, |r| r.max(n)));
                Some(())
            }
            INPUT => self.on_input(li, &mut r),
            HASH => {
                let (f, h) = (r.u32()?, r.u64()?);
                if self.remote_hashes.len() >= 64 {
                    self.remote_hashes.pop_front();
                }
                self.remote_hashes.push_back((f, h));
                self.compare_hashes();
                Some(())
            }
            BYE => {
                self.end(REASON_LEFT);
                Some(())
            }
            _ => None,
        }
    }

    fn on_hello(
        &mut self,
        ep: u32,
        li: Option<usize>,
        r: &mut Reader,
        m: &mut Machine,
    ) -> Option<()> {
        let version = r.u8()?;
        if let Some(li) = li {
            self.links[li].last_rx = Instant::now();
            return Some(());
        }
        // Another version's HELLO may differ after its version byte.
        let (want, game) = if version == VERSION {
            (r.u8()?, r.u64()?)
        } else {
            (0, 0)
        };
        let taken = self.users.iter().fold(0, |a, &u| a | u);
        let mask = if want == 0 {
            1u8.checked_shl((!taken).trailing_zeros()).unwrap_or(0)
        } else {
            want
        };
        let refuse = if version != VERSION {
            Some(REJECT_VERSION)
        } else if game != 0 && self.game != 0 && game != self.game {
            Some(REJECT_GAME)
        } else if self.phase != Phase::Connecting {
            Some(REJECT_FULL)
        } else if mask == 0 || mask & taken != 0 {
            Some(REJECT_PLAYERS)
        } else {
            None
        };
        if let Some(why) = refuse {
            let mut reject = header(REJECT, 0);
            reject.u8(why as u8);
            self.send(ep, &reject);
            return Some(());
        }
        let peer = self.links.len() as u8 + 1;
        self.users[peer as usize] = mask;
        self.links.push(Link::new(ep, peer, self.delay));
        if self.links.len() + 1 == self.peers as usize {
            self.blob = m.save_state();
            self.total = self.blob.len() as u32;
            self.devices = m.port_devices().map(PortDevice::code);
            self.phase = Phase::Syncing;
        }
        Some(())
    }

    fn on_welcome(&mut self, r: &mut Reader) -> Option<()> {
        if self.phase != Phase::Connecting {
            return Some(());
        }
        let (me, peers, delay) = (r.u8()?, r.u8()?, r.u8()?);
        let users: [u8; MAX_PEERS] = r.take(MAX_PEERS)?.try_into().ok()?;
        let devices: [u8; 2] = r.take(2)?.try_into().ok()?;
        let total = r.u32()?;
        if me == 0
            || me >= peers
            || peers as usize > MAX_PEERS
            || delay as u32 > MAX_ROLLBACK
            || total == 0
            || total > MAX_STATE
        {
            return None;
        }
        (self.me, self.peers, self.delay) = (me, peers, delay as u32);
        (self.users, self.devices, self.total) = (users, devices, total);
        self.blob = Vec::with_capacity(total as usize);
        self.reset_tracks();
        self.phase = Phase::Syncing;
        self.send_ready();
        Some(())
    }

    fn send_ready(&mut self) {
        let mut w = header(READY, self.me);
        w.u32(self.blob.len() as u32);
        self.send(0, &w);
    }

    fn on_state(&mut self, r: &mut Reader, m: &mut Machine) -> Option<()> {
        if self.phase == Phase::Syncing {
            let offset = r.u32()? as usize;
            if offset == self.blob.len() {
                let left = self.total as usize - offset;
                self.blob.extend_from_slice(&r.0[..r.0.len().min(left)]);
            }
            if self.blob.len() == self.total as usize {
                for (p, &d) in self.devices.iter().enumerate() {
                    match PortDevice::from_code(d as u32) {
                        Some(PortDevice::WayPlay) if p == 1 => {}
                        Some(d) => {
                            m.set_port_device(p, d);
                        }
                        None => {}
                    }
                }
                if !m.load_state(&self.blob) {
                    self.rejected(REJECT_STATE);
                    return None;
                }
                self.adopted = true;
                self.blob = Vec::new();
                self.phase = Phase::Running;
            }
        }
        if self.phase == Phase::Running {
            let mut w = header(READY, self.me);
            w.u32(self.total);
            self.send(0, &w);
        } else {
            self.send_ready();
        }
        Some(())
    }

    fn on_input(&mut self, li: usize, r: &mut Reader) -> Option<()> {
        if self.phase == Phase::Connecting {
            return None;
        }
        let frame = r.u32()?;
        let adv = r.u32()? as i32;
        let ts = r.u32()?;
        let echo = r.u32()?;
        let now = self.now_ms();
        let n = r.u8()? as usize;
        let l = &mut self.links[li];
        let expected_origin = l.peer as usize;
        // Read all n acks even when a sender lists more peers than we track.
        for k in 0..n {
            let a = r.u32()?;
            if let Some(ack) = l.acks.get_mut(k) {
                *ack = (*ack).max(a);
            }
        }
        if frame >= l.remote_frame {
            (l.remote_frame, l.remote_adv, l.echo) = (frame, adv, ts);
        }
        if echo != 0 {
            l.rtt_ms = now.wrapping_sub(echo);
        }
        for _ in 0..r.u8()? {
            let (origin, start, count) = (r.u8()? as usize, r.u32()?, r.u8()? as u32);
            let end = start.checked_add(count)?;
            for f in start..end {
                let v = r.input()?;
                if origin >= self.peers as usize || origin == self.me as usize {
                    continue;
                }
                if self.host && origin != expected_origin {
                    continue;
                }
                let v = v.masked(self.users[origin], origin == 0);
                let t = &mut self.tracks[origin];
                if f != t.have {
                    continue;
                }
                t.known[(f % WINDOW) as usize] = v;
                t.have += 1;
                if f < self.frame && t.used[(f % WINDOW) as usize] != v {
                    self.rollback = Some(self.rollback.map_or(f, |g| g.min(f)));
                }
            }
        }
        Some(())
    }

    fn timers(&mut self) {
        let now = Instant::now();
        let due = |t: Option<Instant>| t.is_none_or(|t| now - t >= RESEND);
        match self.phase {
            Phase::Connecting if !self.host => {
                if now - self.epoch > CONNECT_TIMEOUT {
                    return self.end(REASON_TIMEOUT);
                }
                if due(self.last_hello) {
                    self.last_hello = Some(now);
                    let mut w = header(HELLO, 0);
                    w.u8(VERSION);
                    w.u8(self.want_users);
                    w.u64(self.game);
                    self.send(0, &w);
                }
                return;
            }
            Phase::Syncing if self.host => self.send_states(now),
            Phase::Running if now - self.last_send >= RESEND => self.send_inputs(),
            _ => {}
        }
        let guest_waiting = !self.host
            && (self.phase == Phase::Syncing
                || (self.phase == Phase::Running && self.links.iter().all(|l| l.echo == 0)));
        let limit = if guest_waiting {
            CONNECT_TIMEOUT
        } else {
            TIMEOUT
        };
        if self.links.iter().any(|l| now - l.last_rx > limit) {
            self.end(REASON_TIMEOUT);
        }
    }

    fn send_states(&mut self, now: Instant) {
        for i in 0..self.links.len() {
            let l = &self.links[i];
            let have = l.ready.unwrap_or(0) as usize;
            let half = (CHUNK * CHUNK_WINDOW / 2) as u32;
            let fresh = l
                .sent
                .is_some_and(|(t, from)| now - t < RESEND && (have as u32) < from + half);
            if l.ready == Some(self.total) || fresh {
                continue;
            }
            let ep = l.endpoint;
            if l.ready.is_none() {
                let mut w = header(WELCOME, 0);
                w.extend_from_slice(&[l.peer, self.peers, self.delay as u8]);
                w.extend_from_slice(&self.users);
                w.extend_from_slice(&self.devices);
                w.u32(self.total);
                self.send(ep, &w);
            }
            let end = (have + CHUNK * CHUNK_WINDOW).min(self.blob.len());
            for off in (have..end).step_by(CHUNK) {
                let mut w = header(STATE, 0);
                w.u32(off as u32);
                w.extend_from_slice(&self.blob[off..(off + CHUNK).min(end)]);
                self.t.send(ep, &w);
            }
            self.links[i].sent = Some((now, have as u32));
        }
        if self.links.iter().all(|l| l.ready == Some(self.total)) {
            self.blob = Vec::new();
            self.phase = Phase::Running;
        }
    }

    fn send_inputs(&mut self) {
        let now = self.now_ms();
        for i in 0..self.links.len() {
            let l = &self.links[i];
            let mut w = header(INPUT, self.me);
            w.u32(self.frame);
            w.u32((self.frame as i64 - l.remote_frame as i64).clamp(-1000, 1000) as i32 as u32);
            w.u32(now);
            w.u32(l.echo);
            w.u8(self.peers);
            for t in &self.tracks[..self.peers as usize] {
                w.u32(t.have);
            }
            let origins: Vec<usize> = (0..self.peers as usize)
                .filter(|&k| k != l.peer as usize && self.tracks[k].have > l.acks[k])
                .collect();
            w.u8(origins.len() as u8);
            for k in origins {
                let t = &self.tracks[k];
                let start = l.acks[k].max(t.have.saturating_sub(WINDOW - 1));
                let count = (t.have - start).min(MAX_BLOCK);
                w.u8(k as u8);
                w.u32(start);
                w.u8(count as u8);
                for f in start..start + count {
                    w.input(&t.known[(f % WINDOW) as usize]);
                }
            }
            let ep = l.endpoint;
            self.t.send(ep, &w);
        }
        self.last_send = Instant::now();
    }

    fn min_have(&self) -> u32 {
        self.tracks[..self.peers as usize]
            .iter()
            .map(|t| t.have)
            .min()
            .unwrap_or(0)
    }

    fn run_frame(&mut self, m: &mut Machine, f: u32) -> Vec<i16> {
        let mut input = Input::default();
        for t in &mut self.tracks[..self.peers as usize] {
            let v = t.at(f);
            t.used[(f % WINDOW) as usize] = v;
            for (a, b) in input.pads.iter_mut().zip(v.pads) {
                *a |= b;
            }
            input.pointer |= v.pointer;
        }
        let pads = m.route_users(&input.pads);
        let p = input.pointer;
        m.run(pads, (p as i16, (p >> 16) as i16, p >> 32 & 1 != 0))
    }

    fn save(&mut self, m: &Machine, f: u32) {
        // Reuse the oldest slot once it falls outside the rollback window.
        let mut buf = if self.states.len() > MAX_ROLLBACK as usize + 1 {
            self.states.pop_front().expect("nonempty history").1
        } else {
            Vec::new()
        };
        m.save_state_into(&mut buf);
        self.states.push_back((f, buf));
    }

    #[cfg(test)]
    fn settle(&mut self, m: &mut Machine) {
        self.resimulate(m);
    }

    /// Re-run from the earliest mispredicted frame with the inputs known now.
    fn resimulate(&mut self, m: &mut Machine) {
        let Some(g) = self.rollback.take() else {
            return;
        };
        if g >= self.frame {
            return;
        }
        let Some(pos) = self.states.iter().position(|s| s.0 == g) else {
            return self.rejected(REJECT_STATE);
        };
        if !m.load_state(&self.states[pos].1) {
            return self.rejected(REJECT_STATE);
        }
        self.stats.rollbacks += 1;
        self.stats.rollback_frames += (self.frame - g) as u64;
        // The snapshot at g already precedes the wrong input. Replace
        // only its successors, in place, keeping the history allocations.
        // Replayed frames are never presented. Clock collision flags,
        // input and audio as usual, without composing unseen pictures.
        m.set_draw(false);
        for (slot, f) in (pos..).zip(g..self.frame) {
            debug_assert_eq!(self.states[slot].0, f);
            if f != g {
                m.save_state_into(&mut self.states[slot].1);
            }
            let audio = self.run_frame(m, f);
            m.recycle_audio(audio);
        }
        m.set_draw(true);
    }

    /// Hash newly confirmed sync-point states and compare with neighbours.
    fn check_sync(&mut self) {
        let confirmed = self.min_have();
        let mut out = Vec::new();
        for (f, st) in &self.states {
            if *f > self.hashed && *f <= confirmed && f % SYNC_EVERY == 0 {
                out.push((*f, hash(st)));
            }
        }
        for (f, h) in out {
            self.hashed = f;
            if self.local_hashes.len() >= 32 {
                self.local_hashes.pop_front();
            }
            self.local_hashes.push_back((f, h));
            let mut w = header(HASH, self.me);
            w.u32(f);
            w.u64(h);
            self.broadcast(&w);
        }
        self.compare_hashes();
    }

    fn compare_hashes(&mut self) {
        let local = &self.local_hashes;
        let stats = &mut self.stats;
        self.remote_hashes
            .retain(|&(f, h)| match local.iter().find(|l| l.0 == f) {
                Some(&(_, lh)) => {
                    if lh == h {
                        stats.syncs += 1;
                    } else {
                        stats.desyncs += 1;
                    }
                    false
                }
                None => true,
            });
    }

    /// Run the next frame with `local` as this device's input, after any
    /// rollback that newly arrived input requires.
    pub fn step(&mut self, m: &mut Machine, local: Input, draw: bool) -> Step {
        if self.phase != Phase::Running {
            return Step::Stall;
        }
        self.resimulate(m);
        if self.phase != Phase::Running {
            return Step::Stall;
        }
        self.check_sync();
        if self.frame >= self.min_have() + MAX_ROLLBACK {
            self.stats.stalls += 1;
            return Step::Stall;
        }
        let me = self.me as usize;
        let local = local.masked(self.users[me], me == 0);
        let t = &mut self.tracks[me];
        let f = self.frame + self.delay;
        t.known[(f % WINDOW) as usize] = local;
        t.have = f + 1;
        let frame = self.frame;
        self.save(m, frame);
        m.set_draw(draw);
        let audio = self.run_frame(m, frame);
        self.frame += 1;
        self.send_inputs();
        Step::Ran(audio)
    }
}

#[cfg(test)]
mod tests;
