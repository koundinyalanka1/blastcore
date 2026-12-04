use super::*;
use crate::genesis::Genesis;

const BOOT: &[u8] = include_bytes!("../../tests/roms/scd_boot.bin");

fn word(g: &Genesis, a: usize) -> u16 {
    u16::from_be_bytes([g.hw.ram[a ^ 1], g.hw.ram[(a + 1) ^ 1]])
}

#[test]
fn boot_rom_drives_sub_cpu_comm_irqs_word_ram_pcm_and_bram() {
    let mut g = Genesis::new_cd(BOOT, None).unwrap();
    for _ in 0..60 {
        g.run_frame();
    }
    assert_eq!(
        word(&g, 0x20),
        0,
        "sub reset vector high word via PRG window"
    );
    assert_eq!(word(&g, 0x22), 0x100);
    assert_eq!(word(&g, 0x10), 0xcafe, "word RAM handed over by DMNA/RET");
    assert_eq!(word(&g, 0x12), 0x1235, "COMCMD0 + 1 in COMSTAT0");
    assert_eq!(word(&g, 0x14), 1, "one IFL2 level-2 interrupt");
    assert_eq!(g.hw.ram[0x18 ^ 1], 0x01, "RET set, DMNA clear");
    let vints = word(&g, 0);
    assert!((55..=60).contains(&vints), "{vints}");
    // Timer: (29 + 1) * 384 clocks at 12.5 MHz is about 18 interrupts per frame.
    let timer = word(&g, 0x16);
    assert!((900..=1100).contains(&timer), "{timer}");
    let s = g.hw.scd.as_ref().unwrap();
    assert_eq!((s.hw.bram[0], s.hw.sub_flag), (0x5a, 3));
    let peak = g.audio.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(peak > 3000, "PCM {peak}");

    let prg = s.hw.prg.as_ptr();
    let state = g.save_state();
    g.run_frame();
    let after = g.save_state();
    assert!(g.load_state(&state));
    g.run_frame();
    assert_eq!(g.save_state(), after);
    assert_eq!(g.hw.scd.as_ref().unwrap().hw.prg.as_ptr(), prg);
    assert!(!g.load_state(&state[..state.len() - 1]));
}

#[test]
fn word_ram_1m_banks_interleave_by_word() {
    assert_eq!(
        [wm1(false, 0), wm1(true, 0), wm1(true, 1), wm1(false, 2)],
        [0, 2, 3, 4]
    );
    assert!(Genesis::new_cd(&[0; 0x100], None).is_err());
}

fn iso() -> Vec<u8> {
    let mut v = vec![0u8; 2048 * 40];
    for (i, b) in v.iter_mut().enumerate() {
        *b = (i / 2048 * 7 + i) as u8;
    }
    v[..14].copy_from_slice(b"SEGADISCSYSTEM");
    v[0x1f0] = b'U';
    v
}

fn reg(s: &mut Scd, r: u32) -> u8 {
    SubBus(&mut s.hw).read8(0xff_8000 + r)
}

fn wreg(s: &mut Scd, r: u32, v: u8) {
    SubBus(&mut s.hw).write8(0xff_8000 + r, v)
}

fn cdc_w(s: &mut Scd, ar: u8, v: &[u8]) {
    wreg(s, 5, ar);
    for &b in v {
        wreg(s, 7, b);
    }
}

fn cdc_r(s: &mut Scd, ar: u8, n: usize) -> Vec<u8> {
    wreg(s, 5, ar);
    (0..n).map(|_| reg(s, 7)).collect()
}

fn cdd(s: &mut Scd, cmd: [u8; 10]) -> [u8; 10] {
    for (i, v) in cmd.into_iter().enumerate() {
        wreg(s, 0x42 + i as u32, v);
    }
    std::array::from_fn(|i| reg(s, 0x38 + i as u32))
}

#[test]
fn cdd_plays_mode1_sectors_into_cdc_for_host_reads_and_prg_dma() {
    let disc = cd::Disc::iso(iso()).unwrap();
    assert_eq!(disc.region(), Some(b'U'));
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    s.insert(Some(disc));
    assert_eq!(
        cdd(&mut s, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0])[..2],
        [cd::CD_STOP, 0x0f]
    );
    assert_eq!(cdd(&mut s, [0; 10])[0], cd::CD_TOC);
    let toc = cdd(&mut s, [2, 0, 0, 4, 0, 0, 0, 0, 0, 0]);
    assert_eq!(toc[..6], [cd::CD_TOC, 4, 0, 1, 0, 1]);
    let sum = toc[..9].iter().sum::<u8>();
    assert_eq!(toc[9], !sum & 15, "status checksum");

    wreg(&mut s, 0x33, 0x30);
    wreg(&mut s, 0x37, 4);
    cdc_w(&mut s, 0x0a, &[0x84, 0x00]);
    cdc_w(&mut s, 0x01, &[0x62]);
    // Play from 00:02:05, i.e. LBA 5.
    cdd(&mut s, [3, 0, 0, 0, 0, 2, 0, 5, 0, 0]);
    let mut header = vec![];
    for _ in 0..40 {
        s.clock_devices(CDD_PERIOD);
        if std::mem::take(&mut s.hw.pending) & 0x20 != 0 {
            header = cdc_r(&mut s, 4, 4);
            cdc_r(&mut s, 0x0f, 1);
            if header[3] == 1 {
                break;
            }
        }
    }
    assert_eq!(
        header,
        [0x00, 0x02, 0x05, 1],
        "first data header after the seek"
    );
    assert_eq!(cdd(&mut s, [0; 10])[..2], [cd::CD_PLAY, 0]);
    let pt = cdc_r(&mut s, 8, 2);
    let dac = u16::from_le_bytes([pt[0], pt[1]]) + 4;
    let sector = iso()[5 * 2048..6 * 2048].to_vec();

    // Sub-CPU host reads through $FF8008.
    wreg(&mut s, 4, 3);
    cdc_w(&mut s, 2, &[0xff, 0x07]);
    cdc_w(&mut s, 4, &dac.to_le_bytes());
    cdc_w(&mut s, 6, &[0]);
    let mut got = vec![];
    for _ in 0..1024 {
        got.push(reg(&mut s, 8));
        got.push(reg(&mut s, 9));
    }
    assert!(got == sector, "host data");
    assert_eq!(s.hw.cd.dd & 0x80, 0x80, "EDT");
    assert_eq!(s.hw.pending & 0x20, 0x20, "transfer-end interrupt");
    cdc_w(&mut s, 7, &[0]);

    // DMA to PRG-RAM $1000.
    s.hw.pending = 0;
    wreg(&mut s, 4, 5);
    wreg(&mut s, 0x0a, 0x02);
    wreg(&mut s, 0x0b, 0x00);
    cdc_w(&mut s, 2, &[0xff, 0x07]);
    cdc_w(&mut s, 4, &dac.to_le_bytes());
    cdc_w(&mut s, 6, &[0]);
    s.clock_devices(1000);
    assert_eq!(s.hw.cd.dd & 0x80, 0, "DMA still running");
    s.clock_devices(2048 * 16);
    assert!(s.hw.prg[0x1000..0x1800] == sector[..], "PRG DMA data");
    assert_eq!((s.hw.cd.dd & 0x80, s.hw.pending & 0x20), (0x80, 0x20));
}

#[test]
fn cue_sheet_maps_files_tracks_pregaps_and_raw_sectors() {
    let mut bin = vec![0u8; 30 * 2352];
    bin[3 * 2352..3 * 2352 + 12]
        .copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
    bin[3 * 2352 + 16] = 0x42;
    let cue = "FILE \"game data.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:00:10\n    INDEX 01 00:00:12\nFILE t3.bin BINARY\n  TRACK 03 AUDIO\n    PREGAP 00:00:02\n    INDEX 01 00:00:00\n";
    let disc = cd::Disc::cue(cue, |name| match name {
        "game data.bin" => Some(bin.clone()),
        "t3.bin" => Some(vec![0; 15 * 2352]),
        _ => None,
    })
    .unwrap();
    let spans: Vec<_> = disc
        .tracks
        .iter()
        .map(|t| (t.data, t.start, t.end))
        .collect();
    assert_eq!(spans, [(true, 0, 12), (false, 12, 30), (false, 32, 47)]);
    let mut d = [0u8; 2048];
    disc.read(3, &mut d);
    assert_eq!(d[0], 0x42);
    assert!(cd::Disc::cue(cue, |_| None).is_none(), "missing file");

    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    s.insert(Some(disc));
    assert_eq!(
        cdd(&mut s, [2, 0, 0, 4, 0, 0, 0, 0, 0, 0])[2..6],
        [0, 1, 0, 3]
    );
    let t3 = cdd(&mut s, [2, 0, 0, 5, 0, 3, 0, 0, 0, 0]);
    assert_eq!(t3[1..9], [5, 0, 0, 0, 2, 3, 2, 3], "track 3 at 00:02:32");
    s.insert(None);
    assert_eq!(cdd(&mut s, [0; 10])[0], cd::NO_DISC);
}

#[test]
fn cdda_tracks_play_through_the_fader() {
    let mut audio = Vec::new();
    for _ in 0..10 * 588 {
        audio.extend_from_slice(&0x2000i16.to_le_bytes());
        audio.extend_from_slice(&(-0x2000i16).to_le_bytes());
    }
    let cue = "FILE data.iso BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\nFILE a.bin BINARY\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
    let disc = cd::Disc::cue(cue, |n| match n {
        "data.iso" => Some(vec![0; 20 * 2048]),
        "a.bin" => Some(audio.clone()),
        _ => None,
    })
    .unwrap();
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    s.insert(Some(disc.clone()));
    // Play from 00:02:20 (LBA 20, the start of track 2).
    cdd(&mut s, [3, 0, 0, 0, 0, 2, 2, 0, 0, 0]);
    for _ in 0..40 {
        s.clock_devices(CDD_PERIOD);
        if s.hw.cd.dm == 0 {
            break;
        }
    }
    assert_eq!(s.hw.cd.dm, 0, "audio playing");
    assert_eq!(s.hw.cd.cdda_sample(44_100), (0x2000, -0x2000));
    let state = {
        let mut w = crate::state::StateWriter::new();
        s.save(&mut w);
        w.buf
    };

    wreg(&mut s, 0x34, 0);
    wreg(&mut s, 0x35, 0);
    let mut last = (1, 1);
    for _ in 0..3 {
        for _ in 0..588 {
            last = s.hw.cd.cdda_sample(44_100);
        }
        s.clock_devices(CDD_PERIOD);
    }
    assert_eq!((last, s.hw.cd.fader[0]), ((0, 0), 0), "faded out");
    let mut back = Scd::new(&[0; 0x200], 53_693_175);
    back.insert(Some(disc));
    assert!(back.load(&mut crate::state::StateReader::new(&state)));
    assert_eq!(back.hw.cd.cdda_sample(44_100), (0x2000, -0x2000));
    // Stopping silences CD-DA.
    cdd(&mut s, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    s.clock_devices(CDD_PERIOD);
    assert_eq!(s.hw.cd.cdda_sample(44_100), (0, 0));
}

#[test]
fn graphics_asic_draws_a_stamp_line_per_trace_vector() {
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    s.hw.ret = false;
    let w = &mut s.hw.word;
    w[0x80..0x100].fill(0x55); // stamp 1: 16x16 dots of colour 5
    w[0x80] = 0x12; // its top-left dots are 1 and 2
    w[0x1_0000..0x1_0002].copy_from_slice(&1u16.to_be_bytes()); // map (0,0) = stamp 1
    for line in 0..8u16 {
        let v = [0, line * 8, 0x800, 0]; // x, y in 1/8 dot; dx = one dot
        for (i, x) in v.into_iter().enumerate() {
            let a = 0x1_8000 + line as usize * 8 + i * 2;
            w[a..a + 2].copy_from_slice(&x.to_be_bytes());
        }
    }
    w[0x2_0000..0x2_0100].fill(0xff);
    wreg(&mut s, 0x33, 2);
    for (r, v) in [
        (0x58, 0),
        (0x5a, 0x4000),
        (0x5c, 0),
        (0x5e, 0x8000),
        (0x60, 0),
        (0x62, 24),
        (0x64, 8),
        (0x66, 0x6000),
    ] {
        SubBus(&mut s.hw).write16(0xff_8000 + (r & !1), v);
    }
    assert_eq!((reg(&mut s, 0x58), reg(&mut s, 0x65)), (0x80, 8), "busy");
    s.clock_devices(100);
    assert_eq!(reg(&mut s, 0x65), 8, "first line still drawing");
    s.clock_devices(2000);
    assert_eq!(
        (reg(&mut s, 0x58), reg(&mut s, 0x65), s.hw.pending & 2),
        (0, 0, 2)
    );
    let img = &s.hw.word[0x2_0000..0x2_0100];
    assert_eq!(img[..4], [0x12, 0x55, 0x55, 0x55], "line 0 of cell 0");
    assert!(img[4..0x40].iter().all(|&b| b == 0x55), "cells 0 and 1");
    assert!(
        img[0x40..0x60].iter().all(|&b| b == 0),
        "dots past the stamp"
    );
    assert!(img[0x60..].iter().all(|&b| b == 0xff), "untouched");
}
