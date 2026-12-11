use super::*;
use crate::genesis::io::button;

/// In-memory star network: node 0 is the host and sees guest `i` as
/// endpoint `i`; guests see the host as endpoint 0. Delivery takes `latency`
/// ticks and every `drop_every`th input packet is lost.
#[derive(Default)]
struct Wire {
    tick: u64,
    queue: Vec<(u64, usize, u32, Vec<u8>)>,
    sent: u64,
}

struct Mem {
    node: usize,
    wire: Arc<Mutex<Wire>>,
    latency: u64,
    drop_every: u64,
}

impl Transport for Mem {
    fn send(&mut self, ep: u32, data: &[u8]) {
        let mut w = self.wire.lock().unwrap();
        let (to, from) = if self.node == 0 {
            (ep as usize, 0)
        } else {
            (0, self.node as u32)
        };
        w.sent += 1;
        if data[4] == INPUT && self.drop_every > 0 && w.sent.is_multiple_of(self.drop_every) {
            return;
        }
        let at = w.tick + self.latency;
        w.queue.push((at, to, from, data.to_vec()));
    }

    fn recv(&mut self, buf: &mut [u8; MAX_PACKET]) -> Option<(u32, usize)> {
        let mut w = self.wire.lock().unwrap();
        let tick = w.tick;
        let i = w
            .queue
            .iter()
            .position(|q| q.1 == self.node && q.0 <= tick)?;
        let (_, _, from, data) = w.queue.remove(i);
        buf[..data.len()].copy_from_slice(&data);
        Some((from, data.len()))
    }
}

fn machine() -> Machine {
    let rom = std::fs::read("tests/roms/genesis_smoke.bin").unwrap();
    Machine::load(&rom, Some("smoke.md")).unwrap()
}

/// Scripted local input of `node` at local frame `f`: every user's pad changes
/// every few frames, so mispredictions are frequent.
fn local(node: usize, f: u32) -> Input {
    let seed = (node as u32 * 7919 + f / 5).wrapping_mul(2_654_435_761);
    let b = [
        button::A,
        button::B,
        button::C,
        button::START,
        button::RIGHT,
    ][seed as usize >> 29 & 3]
        | if seed & 0x100 != 0 { button::UP } else { 0 };
    Input {
        pads: [b; USERS],
        pointer: 0,
    }
}

struct Node {
    s: Session,
    m: Machine,
}

fn network(
    devices: usize,
    latency: u64,
    drop_every: u64,
    delay: u8,
) -> (Vec<Node>, Arc<Mutex<Wire>>) {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let t = |node| {
        Box::new(Mem {
            node,
            wire: wire.clone(),
            latency,
            drop_every,
        })
    };
    let mut nodes = vec![Node {
        s: Session::host(t(0), devices as u8, 0, delay, 42),
        m: machine(),
    }];
    for i in 1..devices {
        nodes.push(Node {
            s: Session::join(t(i), 0, 42),
            m: machine(),
        });
    }
    (nodes, wire)
}

/// Run every node to `frames` frames, then let late input arrive and settle.
fn play(nodes: &mut [Node], wire: &Arc<Mutex<Wire>>, frames: u32) {
    for round in 0.. {
        assert!(round < 200_000, "netplay did not converge");
        wire.lock().unwrap().tick += 1;
        let mut done = true;
        for (i, n) in nodes.iter_mut().enumerate() {
            n.s.poll(&mut n.m);
            assert_ne!(
                n.s.phase(),
                Phase::Ended,
                "node {i} ended: {:?}",
                n.s.status()
            );
            if n.s.phase() == Phase::Running && n.s.frame < frames {
                let input = local(i, n.s.frame);
                n.s.step(&mut n.m, input);
            }
            n.s.settle(&mut n.m);
            done &= n.s.frame == frames && n.s.min_have() >= frames;
        }
        if done {
            break;
        }
        if nodes.iter().all(|n| n.s.frame == frames) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn offline(devices: usize, users: &[u8], delay: u32, frames: u32) -> Machine {
    let mut m = machine();
    for f in 0..frames {
        let mut pads = [0u16; USERS];
        if f >= delay {
            for (node, &mask) in users.iter().enumerate().take(devices) {
                let v = local(node, f - delay).masked(mask, node == 0);
                for (a, b) in pads.iter_mut().zip(v.pads) {
                    *a |= b;
                }
            }
        }
        let p = m.route_users(&pads);
        m.run(p, (0, 0, false));
    }
    m
}

#[test]
fn two_devices_roll_back_to_the_offline_result() {
    let (mut nodes, wire) = network(2, 3, 0, 1);
    play(&mut nodes, &wire, 240);
    let users: Vec<u8> = nodes.iter().map(|n| n.s.local_users()).collect();
    assert_eq!(users, [1, 2]);
    let want = offline(2, &users, 1, 240).save_state();
    for n in &nodes {
        assert_eq!(n.m.save_state(), want, "device {}", n.s.me);
        let st = n.s.status();
        assert_eq!(st.desyncs, 0);
        assert!(st.syncs >= 3, "{st:?}");
    }
    assert!(
        nodes.iter().any(|n| n.s.status().rollbacks > 0),
        "latency forced rollbacks"
    );
}

#[test]
fn four_devices_with_packet_loss_stay_in_sync() {
    let (mut nodes, wire) = network(4, 2, 5, 2);
    play(&mut nodes, &wire, 300);
    let users: Vec<u8> = nodes.iter().map(|n| n.s.local_users()).collect();
    assert_eq!(users, [1, 2, 4, 8]);
    let want = offline(4, &users, 2, 300).save_state();
    for n in &nodes {
        assert_eq!(n.m.save_state(), want, "device {}", n.s.me);
        assert_eq!(n.s.status().desyncs, 0);
        assert!(n.s.status().frame == 300);
    }
}

#[test]
fn guest_mirrors_host_state_and_multitap() {
    let (mut nodes, wire) = network(2, 1, 0, 0);
    nodes[0].m.set_port_device(0, PortDevice::TeamPlayer);
    for _ in 0..30 {
        nodes[0].m.run([button::START, 0], (0, 0, false));
    }
    let host_state = nodes[0].m.save_state();
    for _ in 0..100 {
        wire.lock().unwrap().tick += 1;
        for n in &mut nodes {
            n.s.poll(&mut n.m);
        }
    }
    assert_eq!(nodes[1].s.phase(), Phase::Running);
    assert_eq!(nodes[1].m.save_state(), host_state);
    assert_eq!(nodes[1].m.port_devices()[0], PortDevice::TeamPlayer);
    assert_eq!(nodes[1].m.user_count(), 5);
}

#[test]
fn mismatched_game_is_rejected_and_bye_ends_the_host() {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let t = |node| {
        Box::new(Mem {
            node,
            wire: wire.clone(),
            latency: 0,
            drop_every: 0,
        })
    };
    let mut m = machine();
    let mut host = Session::host(t(0), 2, 0, 1, 1);
    let mut guest = Session::join(t(1), 0, 2);
    for _ in 0..4 {
        guest.poll(&mut m);
        host.poll(&mut m);
    }
    assert_eq!(guest.status().reason, REASON_REJECTED);
    assert_eq!(host.phase(), Phase::Connecting);

    let mut guest = Session::join(t(1), 0, 1);
    for _ in 0..4 {
        guest.poll(&mut m);
        host.poll(&mut m);
    }
    assert_eq!(host.phase(), Phase::Syncing);
    guest.end(REASON_STOPPED);
    host.poll(&mut m);
    assert_eq!(host.status().reason, REASON_LEFT);
}

#[test]
fn netplay_rejects_malformed_welcome_and_spoofed_guest_origin() {
    let relay = Arc::new(Mutex::new(Relay::default()));
    let mut m = machine();

    // 1) Guest ignores WELCOME with total == 0 or total > MAX_STATE (no OOM).
    let mut guest = Session::join(Box::new(RelayTransport(relay.clone())), 0, 42);
    for bad_total in [0u32, MAX_STATE + 1, u32::MAX] {
        let mut w = header(WELCOME, 0);
        w.extend_from_slice(&[1, 2, 1]);
        w.extend_from_slice(&[1, 2, 0, 0]);
        w.extend_from_slice(&[0, 0]);
        w.u32(bad_total);
        relay.lock().unwrap().inbox.push_back((0, w));
        guest.poll(&mut m);
        assert_eq!(guest.phase(), Phase::Connecting);
    }

    // 2) Host ignores guest INPUT claiming another peer's origin or overflowing start + count.
    let (mut nodes, wire) = network(3, 0, 0, 0);
    for _ in 0..40 {
        wire.lock().unwrap().tick += 1;
        for n in &mut nodes {
            n.s.poll(&mut n.m);
        }
    }
    assert_eq!(nodes[0].s.phase(), Phase::Running);
    // Craft an INPUT packet from endpoint 1 (peer 1) spoofing origin 2 (peer 2) and overflowing.
    let mut spoof = header(INPUT, 1);
    spoof.u32(0); // frame
    spoof.u32(0); // adv
    spoof.u32(1); // ts
    spoof.u32(0); // echo
    spoof.u8(3); // n acks
    for _ in 0..3 {
        spoof.u32(0);
    }
    spoof.u8(1); // 1 block
    spoof.u8(2); // spoofed origin = peer 2 (sender is peer 1!)
    spoof.u32(0); // start
    spoof.u8(1); // count
    spoof.input(&Input {
        pads: [button::START; USERS],
        pointer: 0,
    });
    let host = &mut nodes[0];
    host.s.handle(1, &spoof, &mut host.m);
    assert_eq!(host.s.tracks[2].have, 0, "spoofed peer 2 input ignored");

    let mut overflow = header(INPUT, 1);
    overflow.u32(0);
    overflow.u32(0);
    overflow.u32(1);
    overflow.u32(0);
    overflow.u8(3);
    for _ in 0..3 {
        overflow.u32(0);
    }
    overflow.u8(1);
    overflow.u8(1);
    overflow.u32(u32::MAX);
    overflow.u8(2);
    assert!(host.s.handle(1, &overflow, &mut host.m).is_none());
}

/// The next packet `t` receives, waiting up to 5 seconds.
fn receive(t: &mut Udp) -> Option<(u32, Vec<u8>)> {
    let mut buf = [0; MAX_PACKET];
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if let Some((ep, n)) = t.recv(&mut buf) {
            return Some((ep, buf[..n].to_vec()));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
fn a_udp_host_answers_guests_over_ipv4_and_ipv6() {
    let mut host = Udp::listen(0).unwrap();
    let port = host.port();
    let mut guests = vec![Udp::connect(&format!("127.0.0.1:{port}")).unwrap()];
    // Some containers have no IPv6; CI sets BLASTCORE_REQUIRE_IPV6.
    match Udp::connect(&format!("[::1]:{port}")) {
        Ok(g) => guests.push(g),
        Err(e) if std::env::var_os("BLASTCORE_REQUIRE_IPV6").is_some() => panic!("IPv6: {e}"),
        Err(e) => eprintln!("no IPv6 here ({e}); IPv4 only"),
    }
    for (i, g) in guests.iter_mut().enumerate() {
        g.send(0, &[i as u8; 3]);
        let (ep, data) = receive(&mut host).expect("host receives");
        assert_eq!((ep, data), (i as u32, vec![i as u8; 3]), "guest {i}");
    }
    for (i, g) in guests.iter_mut().enumerate() {
        host.send(i as u32, &[0x80 | i as u8]);
        assert_eq!(
            receive(g),
            Some((0, vec![0x80 | i as u8])),
            "reply to guest {i}"
        );
    }
}

#[test]
fn the_game_check_hashes_the_console_rom_and_disc() {
    let rom = std::fs::read("tests/roms/sms_smoke.bin").unwrap();
    let load = |rom: &[u8], name| Machine::load(rom, Some(name)).unwrap().content_hash();
    assert_eq!(load(&rom, "a.sms"), load(&rom, "b.sms"));
    assert_ne!(load(&rom, "a.sms"), load(&rom, "a.gg"));
    let mut late = rom.clone();
    *late.last_mut().unwrap() ^= 1;
    assert_ne!(load(&rom, "a.sms"), load(&late, "a.sms"));
    // A Sega CD's boot ROM and disc ([`Disc::fingerprint`] covers the disc).
    let cd = |bios: &[u8], iso: &[u8]| {
        let mut g = crate::genesis::Genesis::new_cd(bios, None).unwrap();
        let disc = crate::scd::cd::Disc::iso(iso.to_vec());
        g.hw.scd.as_mut().unwrap().insert(disc);
        Machine::Md(Box::new(g)).content_hash()
    };
    let bios = include_bytes!("../../tests/roms/scd_boot.bin");
    let mut iso = vec![0u8; 16 * 2048];
    iso[..14].copy_from_slice(b"SEGADISCSYSTEM");
    let base = cd(bios, &iso);
    let mut other = bios.to_vec();
    other[0x1000] ^= 1;
    assert_ne!(base, cd(&other, &iso), "boot ROM");
    let mut other = iso.clone();
    other[5 * 2048] ^= 1;
    assert_ne!(base, cd(bios, &other), "disc");
}
