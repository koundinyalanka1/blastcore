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

/// Backup RAM without a volume is formatted before the first frame, as GPGX
/// does and as the boot ROM's memory manager would when asked to.
#[test]
fn backup_ram_without_a_volume_is_formatted_at_power_on() {
    let bram = |g: &Genesis| g.hw.scd.as_ref().unwrap().hw.bram.clone();
    let start = |fill: &dyn Fn(&mut [u8])| {
        let mut g = Genesis::new_cd(BOOT, None).unwrap();
        fill(&mut g.hw.scd.as_mut().unwrap().hw.bram);
        g.run_frame();
        g
    };
    let label = 0x1fc0;
    for fill in [0x00, 0xff, 0x5a] {
        let mut g = start(&|ram| ram.fill(fill));
        let ram = bram(&g);
        assert!(ram[1..label].iter().all(|&b| b == 0), "{fill:#x}: cleared");
        assert_eq!(&ram[label..label + 16], b"___________\0\0\0\0\x40");
        // 125 of the 128 blocks are free; the count is there four times.
        assert_eq!(ram[label + 16..label + 24], [0, 125].repeat(4));
        assert_eq!(&ram[label + 32..label + 43], b"SEGA_CD_ROM");
        assert_eq!(&ram[label + 48..], b"RAM_CARTRIDGE___");
        // Only at power-on: what a game leaves there later stays.
        g.hw.scd.as_mut().unwrap().hw.bram[label..].fill(0);
        g.run_frame();
        assert!(bram(&g)[label..].iter().all(|&b| b == 0));
    }
    // A volume with saves in it, as a frontend loads it, is left alone.
    let mut saved = vec![0; 0x2000];
    format_bram(&mut saved);
    saved[0x40..0x80].fill(0xa5);
    saved[label + 16..label + 24].copy_from_slice(&[0, 124].repeat(4));
    let g = start(&|ram| ram.copy_from_slice(&saved));
    assert_eq!(bram(&g)[1..], saved[1..]);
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

    // DMA to PRG-RAM $1000: halted while Main-CPU holds BUSREQ (ctrl bit 1).
    s.hw.pending = 0;
    wreg(&mut s, 4, 5);
    wreg(&mut s, 0x0a, 0x02);
    wreg(&mut s, 0x0b, 0x00);
    cdc_w(&mut s, 2, &[0xff, 0x07]);
    cdc_w(&mut s, 4, &dac.to_le_bytes());
    cdc_w(&mut s, 6, &[0]);
    s.clock_devices(2048 * 16);
    assert_eq!(s.hw.cd.dd & 0x80, 0, "PRG DMA halted under Main BUSREQ");
    assert!(s.hw.prg[0x1000..0x1800].iter().all(|&b| b == 0));
    // Release Sub-CPU BUSREQ so PRG-RAM DMA proceeds.
    s.hw.main_write8(0xa1_2001, 1);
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
    assert!(
        cd::Disc::cue(cue, |_| None::<Vec<u8>>).is_none(),
        "missing file"
    );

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
fn opening_the_drive_cancels_seeks_and_keeps_controller_memory() {
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    s.insert(Some(Disc::iso(iso()).unwrap()));
    s.hw.cd.ram[123] = 0xaa;
    s.hw.cd.fader = [500, 200];
    let play = [3, 0, 0, 0, 0, 2, 0, 2, 0, 0];
    cdd(&mut s, play);
    cdd(&mut s, [0xd, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for _ in 0..16 {
        s.clock_devices(CDD_PERIOD);
    }
    assert_eq!(s.hw.cd.status, cd::CD_OPEN);
    assert_eq!(cdd(&mut s, play), [cd::CD_OPEN, 0, 0, 0, 0, 0, 0, 0, 0, 10]);
    assert_eq!(s.hw.cd.lba, 0);
    assert_eq!(s.hw.cd.ram[123], 0xaa);
    assert_eq!(s.hw.cd.fader, [500, 200]);
    s.reset();
    assert_eq!(cdd(&mut s, [0; 10])[0], cd::CD_OPEN);
    cdd(&mut s, [0xc, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(cdd(&mut s, [0; 10])[0], cd::CD_TOC);
}

#[test]
fn damaged_cue_sheets_are_refused() {
    let open = |_: &str| Some(vec![0u8; 4 * 2352]);
    for time in ["99999999:00:00", "-1:00:00", "00:100:00", "00:00", "a:b:c"] {
        let cue = format!("FILE a.bin BINARY\nTRACK 01 MODE1/2352\nINDEX 01 {time}\n");
        assert!(cd::Disc::cue(&cue, open).is_none(), "{time}");
    }
    // Enough pregaps to overflow a frame count.
    let mut cue = String::from("FILE a.bin BINARY\nTRACK 01 MODE1/2352\n");
    cue += &"PREGAP 99:99:99\n".repeat(5000);
    cue += "INDEX 01 00:00:00\n";
    assert!(cd::Disc::cue(&cue, open).is_none(), "pregaps");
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

#[test]
fn scd_1m_views_registers_cd_scan_cue_bom_and_constant_state_size() {
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    // Main writes WP ($A12002); Sub 16-bit write to $FF8002 must preserve WP.
    s.hw.main_write8(0xa1_2002, 0x55);
    SubBus(&mut s.hw).write16(0xff_8002, 0x0005); // mode1m=1, ret=1
    assert_eq!(s.hw.wp, 0x55, "Sub write to $FF8002 does not clobber WP");
    assert!(s.hw.mode1m && s.hw.ret);

    // Main 1M Cell view ($220000-$23FFFF) and Sub 1M Dot view ($080000-$0BFFFF).
    s.hw.main_write8(0x22_0004, 0xab);
    assert_eq!(s.hw.main_read8(0x22_0004), 0xab);
    assert_eq!(s.hw.word[wm1(true, cell_offset(0x22_0004))], 0xab);
    // Sub owns bank 0 (!ret): dot view writes low nibble with PM priority modes.
    wreg(&mut s, 3, 0x05); // PM = 0 (replace), mode1m=1, ret=1
    SubBus(&mut s.hw).write8(0x08_0000, 0x03);
    SubBus(&mut s.hw).write8(0x08_0001, 0x04);
    assert_eq!(SubBus(&mut s.hw).read8(0x08_0000), 0x03);
    assert_eq!(SubBus(&mut s.hw).read8(0x08_0001), 0x04);
    assert_eq!(s.hw.word[wm1(false, 0)], 0x34);
    // PM = 1 (underwrite: only writes into pixel 0).
    wreg(&mut s, 3, 0x0d);
    SubBus(&mut s.hw).write8(0x08_0000, 0x09); // non-zero destination -> ignored
    assert_eq!(SubBus(&mut s.hw).read8(0x08_0000), 0x03);
    // PM = 2 (overwrite: only non-zero source overwrites).
    wreg(&mut s, 3, 0x15);
    SubBus(&mut s.hw).write8(0x08_0000, 0x00); // zero source -> ignored
    assert_eq!(SubBus(&mut s.hw).read8(0x08_0000), 0x03);
    SubBus(&mut s.hw).write8(0x08_0000, 0x07);
    assert_eq!(SubBus(&mut s.hw).read8(0x08_0000), 0x07);

    // Stopwatch increments every 384 sub clocks and resets on Sub write.
    s.clock_devices(TICK * 5);
    assert_eq!(
        u16::from_be_bytes([reg(&mut s, 0x0c), reg(&mut s, 0x0d)]),
        5
    );
    wreg(&mut s, 0x0d, 0x99);
    assert_eq!(
        u16::from_be_bytes([reg(&mut s, 0x0c), reg(&mut s, 0x0d)]),
        0
    );

    // $FF8033 mask write clears only Level 1 pending and preserves Level 2 (ifl2) & Level 3-6.
    s.hw.pending = 0x3e; // L1..L5 pending
    s.hw.ifl2 = true;
    wreg(&mut s, 0x33, 0x00);
    assert_eq!(s.hw.pending, 0x3c, "only Level 1 cleared");
    assert!(s.hw.ifl2, "IFL2 preserved");

    // Constant save-state size before and after CD-DA starts, plus CUE BOM/blank lines & CD_SCAN.
    let cue = "\u{feff}\nFILE a.bin BINARY\n\n  TRACK 01 AUDIO\n    INDEX 0 00:00:00\n    INDEX 1 00:00:02\n";
    let mut audio = vec![0u8; 40 * 2352];
    audio[2 * 2352..2 * 2352 + 4].copy_from_slice(&[0x34, 0x12, 0x78, 0x56]);
    let disc = cd::Disc::cue(cue, |_| Some(audio.clone())).unwrap();
    let mut out = [0xffu8; 2352];
    disc.audio(0, 40, &mut out);
    assert!(out.iter().all(|&b| b == 0), "past track end yields silence");
    s.insert(Some(disc));
    let size_before = {
        let mut w = crate::state::StateWriter::new();
        s.save(&mut w);
        w.buf.len()
    };
    cdd(&mut s, [3, 0, 0, 0, 0, 2, 0, 2, 0, 0]);
    for _ in 0..40 {
        s.clock_devices(CDD_PERIOD);
        if s.hw.cd.dm == 0 {
            break;
        }
    }
    assert_eq!(s.hw.cd.dm, 0);
    let size_after = {
        let mut w = crate::state::StateWriter::new();
        s.save(&mut w);
        w.buf.len()
    };
    assert_eq!(size_before, size_after, "constant CD-DA state size");
    // Fast-forward scan sets dm = 1 and advances LBA.
    let lba_before = s.hw.cd.lba;
    let scan_st = cdd(&mut s, [8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(scan_st[0], cd::CD_SCAN);
    assert_eq!(s.hw.cd.dm, 1);
    s.clock_devices(CDD_PERIOD);
    assert!(s.hw.cd.lba > lba_before);
}

#[test]
fn without_a_disc_the_drive_answers_from_an_empty_toc() {
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    // Power-on (GPGX `scd_reset`): RS0-RS8 clear with a valid checksum, and
    // the H-INT vector reads $FFFF.
    let rs: [u8; 10] = std::array::from_fn(|i| reg(&mut s, 0x38 + i as u32));
    assert_eq!(rs, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0f]);
    assert_eq!([s.hw.main_read8(0x72), s.hw.main_read8(0x73)], [0xff, 0xff]);
    // Stop reports CD_STOP once; status reads then give NO_DISC and keep RS1-RS8.
    assert_eq!(
        cdd(&mut s, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0])[..2],
        [cd::CD_STOP, 0x0f]
    );
    let no_disc = [cd::NO_DISC, 0x0f, 0, 0, 0, 0, 0, 0, 0, 5];
    assert_eq!(cdd(&mut s, [0; 10]), no_disc);
    // The TOC: 00:02:00 long, tracks 01-00, and no track 1.
    let toc = |s: &mut Scd, n| cdd(s, [2, 0, 0, n, 1, 0, 0, 0, 0, 0])[..9].to_vec();
    assert_eq!(toc(&mut s, 3), [cd::NO_DISC, 3, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(toc(&mut s, 4), [cd::NO_DISC, 4, 0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(toc(&mut s, 5), [cd::NO_DISC, 0x0f, 0, 0, 0, 0, 0, 0, 0]);
    // Play seeks, then ends at once: there is nothing to read.
    assert_eq!(
        cdd(&mut s, [3, 0, 0, 0, 0, 2, 0, 0, 0, 0])[..2],
        [cd::CD_SEEK, 0x0f]
    );
    for _ in 0..20 {
        s.clock_devices(CDD_PERIOD);
    }
    assert_eq!(cdd(&mut s, [0; 10])[0], cd::CD_END);
}

#[test]
fn the_cd_unit_model_follows_the_boot_rom_name() {
    let unit = |name: &[u8; 16]| {
        let mut bios = vec![0u8; 0x200];
        bios[0x120..0x130].copy_from_slice(name);
        Scd::new(&bios, 53_693_175)
    };
    // The CDX's LC89513K has 32 controller registers; the upper 16 read $FF.
    let mut s = unit(b"CDX BOOT ROM    ");
    assert_eq!(s.hw.cd.model, cd::Model::Cdx);
    wreg(&mut s, 5, 0x1f);
    assert_eq!((reg(&mut s, 7), s.hw.cd.ar), (0xff, 0));
    let mut s = unit(b"SEGA-CD BOOT ROM");
    wreg(&mut s, 5, 0x1f);
    assert_eq!(s.hw.cd.ar, 0x0f);
    // WonderMega: a 7-bit volume in the upper byte.
    let mut s = unit(b"WONDER-MEGA BOOT");
    SubBus(&mut s.hw).write16(0xff_8034, 0x7fff);
    assert_eq!(s.hw.cd.fader[1], 1024);
    SubBus(&mut s.hw).write16(0xff_8034, 0x40ff);
    assert_eq!(s.hw.cd.fader[1], 516);
    // WonderMega M2: bit 0 clear sets a bit-reversed attenuation.
    let mut s = unit(b"WONDERMEGA2 BOOT");
    SubBus(&mut s.hw).write16(0xff_8034, 0x0200);
    assert_eq!(s.hw.cd.fader[1], 507);
    SubBus(&mut s.hw).write16(0xff_8034, 0x0300);
    assert_eq!(s.hw.cd.fader[1], 507, "a command, not a volume");
    SubBus(&mut s.hw).write16(0xff_8034, 0xfe00);
    assert_eq!(s.hw.cd.fader[1], 0);
}

#[cfg(any(feature = "libretro", feature = "player"))]
#[test]
fn a_boot_rom_loaded_as_content_starts_a_mega_cd_without_a_disc() {
    let mut rom = BOOT.to_vec();
    rom.resize(rom.len().max(0x200), 0);
    rom[0x180..0x182].copy_from_slice(b"BR");
    let Some(crate::machine::Machine::Md(g)) =
        crate::machine::Machine::load(&rom, Some("bios.bin"))
    else {
        panic!("not a Mega Drive");
    };
    let s = g.hw.scd.as_ref().expect("Mega-CD hardware");
    assert!(s.hw.cd.disc.is_none());
    assert_eq!(s.hw.bios[..], rom[..]);
    rom[0x180..0x182].copy_from_slice(b"GM");
    let Some(crate::machine::Machine::Md(g)) =
        crate::machine::Machine::load(&rom, Some("game.bin"))
    else {
        panic!("not a Mega Drive");
    };
    assert!(g.hw.scd.is_none());
}

#[test]
fn a_wave_track_in_a_cue_plays_its_data_chunk() {
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
    wav.extend([1, 0, 2, 0, 0x44, 0xac, 0, 0, 0x10, 0xb1, 2, 0, 4, 0, 16, 0]);
    // An odd-sized chunk is padded to an even length.
    wav.extend(b"LIST\x03\0\0\0abc\0data");
    wav.extend(4704u32.to_le_bytes());
    let pcm: Vec<u8> = (0..4704u32).map(|i| (i * 7) as u8).collect();
    wav.extend(&pcm);
    let cue = "FILE \"game.iso\" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n\
               FILE \"song.wav\" WAVE\n TRACK 02 AUDIO\n  INDEX 01 00:00:00\n";
    let open = |raw: bool| {
        let (wav, pcm) = (&wav, &pcm);
        move |name: &str| match name {
            "game.iso" => Some(vec![0; 2048 * 4]),
            "song.wav" if raw => Some(pcm.clone()),
            "song.wav" => Some(wav.clone()),
            _ => None,
        }
    };
    let disc = Disc::cue(cue, open(false)).unwrap();
    assert_eq!((disc.tracks[1].start, disc.tracks[1].end), (4, 6));
    let mut frame = [0; 2352];
    disc.audio(1, 5, &mut frame);
    assert_eq!(frame[..], pcm[2352..]);
    // Raw PCM declared as WAVE plays as it is.
    let disc = Disc::cue(cue, open(true)).unwrap();
    disc.audio(1, 4, &mut frame);
    assert_eq!(frame[..], pcm[..2352]);
    // A damaged file of endless empty chunks is refused without a long scan.
    let mut junk = wav[..12].to_vec();
    junk.extend(b"JUNK\0\0\0\0".repeat(2000));
    junk.extend(b"data\0\0\0\0");
    let open = |name: &str| {
        Some(if name == "song.wav" {
            junk.clone()
        } else {
            vec![0; 2048]
        })
    };
    assert!(Disc::cue(cue, open).is_none());
}

#[test]
fn a_disc_fingerprint_follows_its_tracks_and_sampled_data() {
    let print = |d: &Disc| {
        let mut v = Vec::new();
        d.fingerprint(&mut |b: &[u8]| v.extend_from_slice(b));
        v
    };
    let data = iso();
    let audio: Vec<u8> = (0..10 * 2352u32).map(|i| (i * 3) as u8).collect();
    let cue = |data: &[u8], audio: &[u8]| {
        let cue = "FILE data.iso BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
                   FILE a.bin BINARY\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
        let (data, audio) = (data.to_vec(), audio.to_vec());
        Disc::cue(cue, |n| {
            Some(if n == "a.bin" {
                audio.clone()
            } else {
                data.clone()
            })
        })
        .unwrap()
    };
    let base = print(&cue(&data, &audio));
    // The same disc as raw sectors and a WAVE file.
    let mut raw = Vec::new();
    for s in data.chunks(2048) {
        raw.extend([
            0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 2, 0, 1,
        ]);
        raw.extend(s);
        raw.extend([0; 288]);
    }
    let mut wav = b"RIFF\0\0\0\0WAVEdata".to_vec();
    wav.extend((audio.len() as u32).to_le_bytes());
    wav.extend(&audio);
    let raw_cue = "FILE data.bin BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:00:00\n\
                   FILE a.wav WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
    let raw_disc = Disc::cue(raw_cue, |n| {
        Some(if n == "a.wav" {
            wav.clone()
        } else {
            raw.clone()
        })
    });
    assert_eq!(print(&raw_disc.unwrap()), base);
    // A sampled data sector, the middle CD-DA frame, or the track table.
    let mut other = data.clone();
    other[20 * 2048 + 7] ^= 1;
    assert_ne!(print(&cue(&other, &audio)), base, "data");
    let mut other = audio.clone();
    other[5 * 2352 + 9] ^= 1;
    assert_ne!(print(&cue(&data, &other)), base, "audio");
    assert_ne!(print(&cue(&data[..39 * 2048], &audio)), base, "tracks");
}

#[test]
fn an_opened_disc_reads_as_it_would_from_memory() {
    let dir = std::env::temp_dir().join(format!("blastcore-stream-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Ten raw mode-1 sectors and ten audio frames in one file, then a
    // WAVE file with a chunk before its samples.
    let mut bin: Vec<u8> = (0..20 * 2352u32)
        .map(|i| (i * 13 + i / 2352) as u8)
        .collect();
    for s in bin.chunks_mut(2352).take(10) {
        s[..12].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
    }
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
    wav.extend([1, 0, 2, 0, 0x44, 0xac, 0, 0, 0x10, 0xb1, 2, 0, 4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((3 * 2352u32).to_le_bytes());
    wav.extend((0..3 * 2352u32).map(|i| (i * 5) as u8));
    std::fs::write(dir.join("game.bin"), &bin).unwrap();
    std::fs::write(dir.join("song.wav"), &wav).unwrap();
    let cue = "FILE game.bin BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n\
               TRACK 02 AUDIO\n  INDEX 01 00:00:10\nFILE song.wav WAVE\n TRACK 03 AUDIO\n\
               INDEX 01 00:00:00\n";
    let opened = Disc::cue(cue, |name| cd::Image::open(&dir.join(name))).unwrap();
    let memory = Disc::cue(cue, |name| std::fs::read(dir.join(name)).ok()).unwrap();
    assert_eq!(opened.tracks, memory.tracks);
    assert_eq!(opened.end(), 23);
    for lba in -1..25 {
        let (mut a, mut b) = ([1; 2048], [2; 2048]);
        opened.read(lba, &mut a);
        memory.read(lba, &mut b);
        assert_eq!(a, b, "sector {lba}");
        for track in 0..3 {
            let (mut a, mut b) = ([1; 2352], [2; 2352]);
            opened.audio(track, lba, &mut a);
            memory.audio(track, lba, &mut b);
            assert_eq!(a, b, "track {track} frame {lba}");
        }
    }
    let mut sector = [0; 2048];
    opened.read(3, &mut sector);
    assert_eq!(sector[..], bin[3 * 2352 + 16..][..2048]);
    let mut frame = [0; 2352];
    opened.audio(2, 21, &mut frame);
    assert_eq!(frame[..], wav[44 + 2352..][..2352]);
    let iso = Disc::iso(cd::Image::open(&dir.join("game.bin")).unwrap()).unwrap();
    assert_eq!(
        (iso.tracks[0].start, iso.tracks[0].end),
        (0, 20),
        "raw sectors"
    );
    iso.read(3, &mut sector);
    assert_eq!(sector[..], bin[3 * 2352 + 16..][..2048]);
    // A file cut short while the disc is in reads as silence.
    let song = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("song.wav"));
    song.unwrap().set_len(100).unwrap();
    opened.audio(2, 21, &mut frame);
    assert!(frame.iter().all(|&b| b == 0));
    assert!(cd::Image::open(&dir).is_none(), "a directory");
    assert!(cd::Image::open(&dir.join("missing.bin")).is_none());
    drop((opened, iso));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Sub-CPU program at PRG-RAM `$100`: count loop passes until the main
/// CPU's flag (`$FF800E`) is set, then store the count at `$200`.
const FLAG_WAIT: [u8; 20] = [
    0x70, 0x00, // MOVEQ #0,D0
    0x52, 0x80, // ADDQ.L #1,D0
    0x4a, 0x39, 0x00, 0xff, 0x80, 0x0e, // TST.B $FF800E
    0x67, 0xf6, // BEQ.S *-8
    0x23, 0xc0, 0x00, 0x00, 0x02, 0x00, // MOVE.L D0,$200
    0x60, 0xfe, // BRA.S *
];

#[test]
fn the_sub_cpu_sees_a_main_cpu_write_when_it_happens() {
    let passes = |at: u32| {
        let mut s = Scd::new(&[0; 0x200], 53_693_175);
        s.hw.prg[..8].copy_from_slice(&[0, 0, 0x80, 0, 0, 0, 1, 0]);
        s.hw.prg[0x100..0x114].copy_from_slice(&FLAG_WAIT);
        s.main_write8_at(0xa1_2001, 1, 0); // release /RESET, no bus request
        s.main_write8_at(0xa1_200e, 1, at);
        s.run(3420);
        u32::from_be_bytes(s.hw.prg[0x200..0x204].try_into().unwrap())
    };
    // The sub-CPU runs up to the write before it sees the flag, so the
    // count follows the write's time: a pass is 34 sub-CPU cycles, 146 main
    // clocks. (Run after the main CPU's line, it would count 1 for both.)
    assert_eq!((passes(400), passes(3000)), (4, 22));
}

#[test]
fn the_peripheral_reset_clears_the_cd_hardware_but_not_the_communication() {
    let mut s = Scd::new(&[0; 0x200], 53_693_175);
    wreg(&mut s, 0x31, 5);
    wreg(&mut s, 0x33, 0x3c);
    wreg(&mut s, 0x35, 0x40);
    s.hw.pending = 0x3e;
    s.clock_devices(TICK * 3);
    wreg(&mut s, 0x20, 0x12);
    wreg(&mut s, 0x0f, 0x34);
    s.hw.main_write8(0xa1_2010, 0x56);
    wreg(&mut s, 0x03, 0x04); // 1M mode
    wreg(&mut s, 0x01, 0);
    assert_eq!(
        (reg(&mut s, 0x31), reg(&mut s, 0x33), s.hw.pending),
        (0, 0, 0)
    );
    assert_eq!((reg(&mut s, 0x0c), reg(&mut s, 0x0d)), (0, 0), "stopwatch");
    assert_eq!(
        (reg(&mut s, 0x0a), reg(&mut s, 0x0b)),
        (0xff, 0xff),
        "DMA address"
    );
    assert_eq!(s.hw.cd.fader, [0x400; 2]);
    assert_eq!(reg(&mut s, 0x01), 1);
    let kept = [reg(&mut s, 0x20), reg(&mut s, 0x0f), reg(&mut s, 0x10)];
    assert_eq!(kept, [0x12, 0x34, 0x56]);
    assert!(s.hw.mode1m);
}

#[cfg(any(feature = "libretro", feature = "player"))]
#[test]
fn a_cartridge_takes_the_mega_cd_for_its_header_or_a_cue_beside_it() {
    use crate::machine::Machine;
    let dir = std::env::temp_dir().join(format!("blastcore-mode1-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bios_CD_U.bin"), BOOT).unwrap();
    let cart = |io: &[u8; 4], name: &str| {
        let mut rom = vec![0u8; 0x2_0000];
        rom[..8].copy_from_slice(&[0, 0xff, 0xfe, 0, 0, 0, 2, 0]);
        rom[0x100..0x110].copy_from_slice(b"SEGA MEGA DRIVE ");
        rom[0x190..0x194].copy_from_slice(io);
        rom[0x1f0] = b'U';
        let path = dir.join(name);
        std::fs::write(&path, &rom).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let mut m = Machine::load(&rom, Some(&path)).unwrap();
        m.attach_cd(Some(&path), &dir);
        let Machine::Md(g) = m else {
            panic!("not a Mega Drive")
        };
        g.hw.scd.map(|s| (s.mode1, s.hw.cd.disc.is_some()))
    };
    assert_eq!(cart(b"JC  ", "a.bin"), Some((true, false)));
    assert_eq!(cart(b"J   ", "b.bin"), None);
    let iso = "FILE \"b.iso\" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n";
    std::fs::write(dir.join("b.iso"), vec![0; 2048 * 2]).unwrap();
    std::fs::write(dir.join("b.cue"), iso).unwrap();
    assert_eq!(cart(b"J   ", "b.bin"), Some((true, true)));
    // A MegaSD cue (REM LOOP) is not for the Mega-CD.
    std::fs::write(dir.join("b.cue"), format!("REM LOOP\n{iso}")).unwrap();
    assert_eq!(cart(b"J   ", "b.bin"), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
