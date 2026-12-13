//! Sega CD drive (CDD command/status protocol), the LC8951 CD controller (CDC)
//! with its 16 KiB sector buffer, CD-DA playback through the fader, and
//! CUE/ISO disc images. Not emulated yet: subcode and mode-2 sectors.
use crate::state::{StateReader, StateWriter};
use std::path::Path;
use std::sync::Arc;

pub const CD_STOP: u8 = 0x00;
pub const CD_PLAY: u8 = 0x01;
pub const CD_SEEK: u8 = 0x02;
pub const CD_SCAN: u8 = 0x03;
pub const CD_PAUSE: u8 = 0x04;
pub const CD_OPEN: u8 = 0x05;
pub const CD_TOC: u8 = 0x09;
pub const NO_DISC: u8 = 0x0b;
pub const CD_END: u8 = 0x0c;

const DTEI: u8 = 0x40;
const DECI: u8 = 0x20;
const DTBSY: u8 = 0x08;
const DTEN: u8 = 0x02;
const DTEIEN: u8 = 0x40;
const DECIEN: u8 = 0x20;
const DOUTEN: u8 = 0x02;
const DECEN: u8 = 0x80;
const AUTORQ: u8 = 0x10;
const WRRQ: u8 = 0x04;
const MODRQ: u8 = 0x08;
const FORMRQ: u8 = 0x04;
const SHDREN: u8 = 0x01;
const VALST: u8 = 0x80;
/// Sub-CPU clocks (12.5 MHz) a decoder interrupt stays asserted (GPGX 267000 / 4).
const DECI_CLOCKS: u64 = 66_750;
pub const MAIN_ACCESS: u8 = 0x42;
pub const SUB_ACCESS: u8 = 0x43;
const SYNC: [u8; 12] = [
    0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0,
];

/// The CD unit, told apart by its boot ROM's name as GPGX does (`load_bios`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Model {
    #[default]
    Standard,
    /// Victor WonderMega: a CXD2554M filter takes a 7-bit volume.
    WonderMega,
    /// WonderMega M2 / X'Eye: an SM5841A filter and an LC89513K controller.
    WonderMega2,
    /// CDX / Multi-Mega: an LC89513K controller.
    Cdx,
}

impl Model {
    pub fn detect(bios: &[u8]) -> Self {
        match bios.get(0x120..0x130) {
            Some(b"WONDER-MEGA BOOT") => Self::WonderMega,
            Some(b"WONDERMEGA2 BOOT") => Self::WonderMega2,
            Some(b"CDX BOOT ROM    ") => Self::Cdx,
            _ => Self::Standard,
        }
    }

    /// The controller's register index: the LC89513K has 32 registers (the
    /// upper 16 read $FF), the LC8951 16.
    pub fn ar_mask(self) -> u8 {
        match self {
            Self::WonderMega2 | Self::Cdx => 0x1f,
            Self::Standard | Self::WonderMega => 0x0f,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub data: bool,
    /// Disc LBA of INDEX 01 and of the first sector after the track.
    pub start: i32,
    pub end: i32,
    file: usize,
    offset: u64,
    sector: u32,
}

#[derive(Clone, Default)]
pub struct Disc {
    pub tracks: Vec<Track>,
    files: Vec<Image>,
}

/// A file of a disc image, or the samples of a WAVE file. An opened file is
/// read a sector at a time as the drive reaches it, so a disc never has to
/// fit in memory; the bytes must not change while the disc is in.
#[derive(Clone)]
pub struct Image {
    src: Source,
    start: u64,
    len: u64,
}

#[derive(Clone)]
enum Source {
    Memory(Arc<[u8]>),
    #[cfg(any(unix, windows))]
    File(Arc<std::fs::File>),
}

impl From<Vec<u8>> for Image {
    fn from(bytes: Vec<u8>) -> Self {
        Self {
            start: 0,
            len: bytes.len() as u64,
            src: Source::Memory(bytes.into()),
        }
    }
}

impl Image {
    /// The file at `path`, kept open for reads at an offset (or read whole
    /// where the platform has none).
    pub fn open(path: &Path) -> Option<Self> {
        #[cfg(any(unix, windows))]
        {
            let file = std::fs::File::open(path).ok()?;
            let meta = file.metadata().ok()?;
            meta.is_file().then(|| Self {
                start: 0,
                len: meta.len(),
                src: Source::File(Arc::new(file)),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            std::fs::read(path).ok().map(Self::from)
        }
    }

    /// Fill `dst` from byte `at`. A read past the end, or one that fails,
    /// leaves `dst` zeroed and returns false.
    fn read(&self, at: u64, dst: &mut [u8]) -> bool {
        let ok = at
            .checked_add(dst.len() as u64)
            .is_some_and(|end| end <= self.len)
            && self.read_at(self.start + at, dst);
        if !ok {
            dst.fill(0);
        }
        ok
    }

    fn read_at(&self, pos: u64, dst: &mut [u8]) -> bool {
        match &self.src {
            Source::Memory(b) => {
                let start = pos as usize;
                dst.copy_from_slice(&b[start..start + dst.len()]);
                true
            }
            #[cfg(unix)]
            Source::File(f) => std::os::unix::fs::FileExt::read_exact_at(&**f, dst, pos).is_ok(),
            #[cfg(windows)]
            Source::File(f) => {
                let mut done = 0;
                while done < dst.len() {
                    let at = pos + done as u64;
                    match std::os::windows::fs::FileExt::seek_read(&**f, &mut dst[done..], at) {
                        Ok(0) => return false,
                        Ok(n) => done += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => return false,
                    }
                }
                true
            }
        }
    }
}

/// The 'data' chunk of a RIFF WAVE file as (offset, length) (16-bit stereo
/// at 44.1 kHz is assumed, as GPGX does). Real files carry a handful of
/// chunks; the scan stops at 1024 so a damaged one cannot stall the load.
fn wave_data(file: &Image) -> Option<(u64, u64)> {
    let mut riff = [0; 12];
    if !file.read(0, &mut riff) || riff[8..] != *b"WAVE" {
        return None;
    }
    let mut at = 12u64;
    let mut head = [0; 8];
    for _ in 0..1024 {
        if !file.read(at, &mut head) {
            break;
        }
        let len = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        at += 8;
        if head[..4] == *b"data" {
            return Some((at, len.min(file.len - at)));
        }
        at = at.checked_add(len + (len & 1))?;
    }
    None
}

/// A cue sheet's `mm:ss:ff` in frames. Each field has two digits at most, as
/// in GPGX's parser, so a damaged sheet cannot overflow the sums below.
fn msf(s: &str) -> Option<i32> {
    let mut p = s
        .split(':')
        .map(|x| x.parse::<u8>().ok().filter(|&v| v < 100).map(i32::from));
    let (m, s, f) = (p.next()??, p.next()??, p.next()??);
    Some((m * 60 + s) * 75 + f)
}

impl Disc {
    /// A single data track in 2048-byte (ISO) or raw 2352-byte sectors.
    pub fn iso(file: impl Into<Image>) -> Option<Self> {
        let file = file.into();
        let mut sync = [0; 12];
        let sector = if file.len >= 2352 && file.read(0, &mut sync) && sync == SYNC {
            2352
        } else {
            2048
        };
        let end = i32::try_from(file.len / u64::from(sector)).ok()?;
        (end > 0).then(|| Self {
            tracks: vec![Track {
                data: true,
                start: 0,
                end,
                file: 0,
                offset: 0,
                sector,
            }],
            files: vec![file],
        })
    }

    /// Parse a CUE sheet; `open` returns each referenced FILE, as bytes or
    /// as an opened [`Image`].
    pub fn cue<T: Into<Image>>(
        text: &str,
        mut open: impl FnMut(&str) -> Option<T>,
    ) -> Option<Self> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut d = Self::default();
        let (mut origin, mut shift, mut gap) = (0, 0, 0);
        let mut kind = None;
        for line in text.lines() {
            let line = line.trim();
            let mut words = line.split_whitespace();
            let Some(cmd) = words.next() else {
                continue;
            };
            match cmd.to_ascii_uppercase().as_str() {
                "FILE" => {
                    origin = d.close_file(origin, shift)?;
                    let rest = line[4..].trim_start();
                    let (name, kind) = match rest.strip_prefix('"') {
                        Some(q) => q.split_once('"')?,
                        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
                    };
                    let mut file = open(name)?.into();
                    // Like GPGX, look into anything not declared raw for a
                    // WAVE file, and play its 'data' chunk.
                    let kind = kind.trim().to_ascii_uppercase();
                    let mut magic = [0; 4];
                    if kind != "BINARY"
                        && kind != "MOTOROLA"
                        && file.read(0, &mut magic)
                        && magic == *b"RIFF"
                    {
                        let (start, len) = wave_data(&file)?;
                        file.start += start;
                        file.len = len;
                    }
                    d.files.push(file);
                }
                "TRACK" => {
                    let mode = words.nth(1)?.to_ascii_uppercase();
                    kind = Some(match mode.as_str() {
                        "AUDIO" => (false, 2352),
                        "MODE1/2048" => (true, 2048),
                        "MODE1/2352" | "MODE2/2352" => (true, 2352),
                        _ => return None,
                    });
                    gap = 0;
                }
                "PREGAP" => {
                    gap = msf(words.next()?)?;
                    shift = shift.checked_add(gap)?;
                }
                "INDEX" => match words.next()? {
                    "00" | "0" => {
                        msf(words.next()?)?;
                    }
                    "01" | "1" => {
                        let idx = msf(words.next()?)?;
                        let (data, sector) = kind.take()?;
                        let file = d.files.len().checked_sub(1)?;
                        let start = origin.checked_add(shift)?.checked_add(idx)?;
                        if let Some(prev) = d.tracks.last_mut().filter(|t| t.file == file) {
                            prev.end = start - gap;
                        }
                        let offset = idx as u64 * sector as u64;
                        d.tracks.push(Track {
                            data,
                            start,
                            end: start,
                            file,
                            offset,
                            sector,
                        });
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        d.close_file(origin, shift)?;
        (!d.tracks.is_empty() && d.tracks.len() < 100).then_some(d)
    }

    fn close_file(&mut self, origin: i32, shift: i32) -> Option<i32> {
        let Some(fi) = self.files.len().checked_sub(1) else {
            return Some(origin);
        };
        let len = self.files[fi].len;
        let t = self.tracks.last_mut().filter(|t| t.file == fi)?;
        let sectors = i32::try_from(len.checked_sub(t.offset)? / t.sector as u64).ok()?;
        t.end = t.start.checked_add(sectors)?;
        Some(t.end - shift)
    }

    pub fn end(&self) -> i32 {
        self.tracks.last().map_or(0, |t| t.end)
    }

    /// The 2048 user bytes of a mode-1 sector of track 1 (zeros where the
    /// image has none, or cannot be read).
    pub fn read(&self, lba: i32, dst: &mut [u8]) {
        let t = &self.tracks[0];
        if !t.data || lba < t.start || lba >= t.end {
            dst.fill(0);
            return;
        }
        let raw = if t.sector == 2352 { 16 } else { 0 };
        let pos = t.offset + (lba - t.start) as u64 * u64::from(t.sector) + raw;
        self.files[t.file].read(pos, dst);
    }

    /// The raw 2352-byte CD-DA frame at `lba` of audio track `index`.
    pub(super) fn audio(&self, index: usize, lba: i32, dst: &mut [u8]) {
        let t = &self.tracks[index];
        if t.data || t.sector != 2352 || lba < t.start || lba >= t.end {
            dst.fill(0);
            return;
        }
        let pos = t.offset + (lba - t.start) as u64 * 2352;
        self.files[t.file].read(pos, dst);
    }

    /// Feed what tells discs apart to `feed`: the track table, the data
    /// track's system area (sectors 0-15) and 16 sectors spread over it, and
    /// a CD-DA frame from the middle of each audio track. The bytes do not
    /// depend on the image format (raw or 2048-byte sectors, BIN or WAVE).
    pub fn fingerprint(&self, feed: &mut impl FnMut(&[u8])) {
        for t in &self.tracks {
            feed(&[u8::from(t.data)]);
            feed(&t.start.to_le_bytes());
            feed(&t.end.to_le_bytes());
        }
        // Between a track's start and end, so back in i32 range.
        let at = |t: &Track, k: i64| {
            (i64::from(t.start) + (i64::from(t.end) - i64::from(t.start)) * k / 16) as i32
        };
        let mut sector = [0; 2048];
        if let Some(t) = self.tracks.first().filter(|t| t.data) {
            let spread = (0..16).map(|k| at(t, k));
            for lba in (t.start..t.start.saturating_add(16)).chain(spread) {
                self.read(lba, &mut sector);
                feed(&sector);
            }
        }
        let mut frame = [0; 2352];
        for (i, t) in self.tracks.iter().enumerate().filter(|(_, t)| !t.data) {
            self.audio(i, at(t, 8), &mut frame);
            feed(&frame);
        }
    }

    /// Region letter (`J`, `U`, `E`) from the disc's system header.
    pub fn region(&self) -> Option<u8> {
        let mut s = [0u8; 2048];
        self.read(0, &mut s);
        (s.starts_with(b"SEGADISCSYSTEM")).then_some(s[0x1f0])
    }
}

fn bcd(rs: &mut [u8], i: usize, v: i32) {
    rs[i] = ((v / 10) % 10) as u8;
    rs[i + 1] = (v % 10) as u8;
}

fn put_msf(rs: &mut [u8; 10], lba: i32) {
    let lba = lba.max(0);
    bcd(rs, 2, lba / 75 / 60);
    bcd(rs, 4, (lba / 75) % 60);
    bcd(rs, 6, lba % 75);
}

#[derive(Clone)]
pub struct Cd {
    pub disc: Option<Disc>,
    pub status: u8,
    index: usize,
    pub lba: i32,
    latency: u32,
    pending: u8,
    /// Sub `$FF8036` bit 0: set unless audio is playing.
    pub dm: u8,
    /// CD-DA fader (LC7883): current and target volume, 0-1024.
    pub fader: [u16; 2],
    fader_reg: u16,
    /// Fixed-size 2352-byte CD-DA frame (588 stereo samples) so save-state size is invariant.
    cdda: Vec<u8>,
    cdda_pos: u32,
    scan_dir: i8,
    pub ram: Vec<u8>,
    ifstat: u8,
    ifctrl: u8,
    dbc: u16,
    dac: u16,
    pt: u16,
    wa: u16,
    ctrl: [u8; 2],
    stat: [u8; 4],
    head: [[u8; 4]; 2],
    irq: u8,
    deci_until: u64,
    /// Sub `$FF8004`: bits 0-2 destination, 6 DSR, 7 EDT; `ar` is the CDC register.
    pub dd: u8,
    pub ar: u8,
    pub host: u16,
    /// The word last returned by a host data read (its low byte reads at +1).
    pub out: u16,
    pub dma_addr: u16,
    pub cycles: u64,
    dma_clock: u32,
    /// Set when a level-5 interrupt should be raised.
    pub irq5: bool,
    pub model: Model,
}

impl Cd {
    pub fn new(disc: Option<Disc>, model: Model) -> Self {
        let status = if disc.is_some() { CD_TOC } else { NO_DISC };
        let mut c = Self {
            model,
            disc,
            status,
            index: 0,
            lba: 0,
            latency: 0,
            pending: 0,
            dm: 1,
            fader: [0x400; 2],
            fader_reg: 0,
            cdda: vec![0; 2352],
            cdda_pos: 0,
            scan_dir: 0,
            ram: vec![0; 0x4000 + 2352],
            ifstat: 0,
            ifctrl: 0,
            dbc: 0,
            dac: 0,
            pt: 0,
            wa: 0,
            ctrl: [0; 2],
            stat: [0; 4],
            head: [[0; 4]; 2],
            irq: 0,
            deci_until: 0,
            dd: 0,
            ar: 0,
            host: 0,
            out: 0,
            dma_addr: 0xffff,
            cycles: 0,
            dma_clock: 0,
            irq5: false,
        };
        c.cdc_reset();
        c
    }

    /// The drive part of the sub-CPU's peripheral reset (GPGX `cdd_reset`):
    /// it stops at the start of the disc, with the fader at full volume.
    pub fn drive_reset(&mut self) {
        self.set_tray_open(self.status == CD_OPEN);
        self.fader = [0x400; 2];
        self.fader_reg = 0;
    }

    /// A tray change cancels seeks and silences buffered audio immediately.
    /// Keep the CDC, its RAM and the fader intact across a disc change.
    pub(crate) fn set_tray_open(&mut self, open: bool) {
        self.status = if open {
            CD_OPEN
        } else if self.disc.is_some() {
            CD_TOC
        } else {
            NO_DISC
        };
        (self.index, self.lba, self.latency, self.pending) = (0, 0, 0, 0);
        (self.dm, self.scan_dir) = (1, 0);
        self.cdda.fill(0);
        self.cdda_pos = 0;
    }

    pub fn cdc_reset(&mut self) {
        self.ar = 0;
        self.dd &= 7;
        self.ifstat = 0xff;
        self.ifctrl = 0;
        self.ctrl = [0; 2];
        self.stat = [0, 0, 0, 0x80];
        self.head = [[0, 0, 0, 1], [0; 4]];
        self.irq = 0;
        self.irq5 = false;
    }

    fn data_track(&self) -> bool {
        self.disc
            .as_ref()
            .is_some_and(|d| d.tracks.get(self.index).is_some_and(|t| t.data))
    }

    fn last(&self) -> usize {
        self.disc.as_ref().map_or(0, |d| d.tracks.len())
    }

    /// Execute the command in `cmd` (sub `$FF8042-$FF804B`) and update `rs`.
    pub fn process(&mut self, rs: &mut [u8; 10], cmd: &[u8; 10]) {
        if self.status == CD_OPEN && cmd[0] != 0x0c {
            // A disc resting in the open tray cannot be read or played.
            *rs = [CD_OPEN, 0, 0, 0, 0, 0, 0, 0, 0, !CD_OPEN & 15];
            return;
        }
        let rs8 = if self.data_track() { 4 } else { 0 };
        let track_start = self
            .disc
            .as_ref()
            .and_then(|d| d.tracks.get(self.index))
            .map_or(0, |t| t.start);
        match cmd[0] {
            0 => {
                if self.latency <= 3 {
                    rs[0] = self.status;
                    if self.status != CD_STOP && self.status <= CD_PAUSE {
                        match rs[1] {
                            0x0f | 0 => {
                                rs[1] = 0;
                                put_msf(rs, self.lba + 150);
                                rs[8] = rs8;
                            }
                            1 => {
                                put_msf(rs, (self.lba - track_start).abs());
                                rs[8] = rs8;
                            }
                            2 => self.track_number(rs),
                            _ => {}
                        }
                    }
                }
            }
            1 => {
                self.status = if self.disc.is_some() { CD_TOC } else { NO_DISC };
                *rs = [CD_STOP, 0x0f, 0, 0, 0, 0, 0, 0, 0, 0];
                (self.index, self.lba, self.dm, self.scan_dir) = (0, 0, 1, 0);
            }
            2 => {
                *rs = [self.status, cmd[3], 0, 0, 0, 0, 0, 0, 0, 0];
                match cmd[3] {
                    0 => {
                        put_msf(rs, self.lba + 150);
                        rs[8] = rs8;
                    }
                    1 => {
                        put_msf(rs, (self.lba - track_start).abs());
                        rs[8] = rs8;
                    }
                    2 => self.track_number(rs),
                    3 => put_msf(rs, self.disc.as_ref().map_or(0, Disc::end) + 150),
                    4 => {
                        bcd(rs, 2, 1);
                        bcd(rs, 4, self.last() as i32);
                    }
                    5 => {
                        let n = (cmd[4] * 10 + cmd[5]) as usize;
                        match self
                            .disc
                            .as_ref()
                            .and_then(|d| d.tracks.get(n.wrapping_sub(1)))
                        {
                            Some(t) => {
                                put_msf(rs, t.start + 150);
                                if t.data {
                                    rs[6] |= 8;
                                }
                                rs[8] = (n % 10) as u8;
                            }
                            None => rs[1] = 0x0f,
                        }
                    }
                    6 => {}
                    _ => return,
                }
            }
            3 | 4 => {
                *rs = [CD_SEEK, 0x0f, 0, 0, 0, 0, 0, 0, 0, 0];
                self.pending = if cmd[0] == 3 { CD_PLAY } else { CD_PAUSE };
                self.dm = 1;
                self.scan_dir = 0;
            }
            6 | 0x0a => {
                self.status = CD_PAUSE;
                self.dm = 1;
                self.scan_dir = 0;
                rs[0] = CD_PAUSE;
            }
            7 => {
                self.status = CD_PLAY;
                self.scan_dir = 0;
                rs[0] = CD_PLAY;
            }
            8 | 9 => {
                self.status = CD_SCAN;
                self.dm = 1;
                self.scan_dir = if cmd[0] == 8 { 10 } else { -10 };
                rs[0] = CD_SCAN;
            }
            0x0c => {
                self.set_tray_open(false);
                *rs = [CD_STOP, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            }
            0x0d => {
                self.set_tray_open(true);
                rs[0] = CD_OPEN;
            }
            _ => {}
        }
        // Without a disc the drive answers from an empty TOC, as GPGX does.
        let sum = rs[..9].iter().fold(0u8, |s, &n| s.wrapping_add(n));
        rs[9] = !sum & 15;
    }

    fn track_number(&self, rs: &mut [u8; 10]) {
        if self.index < self.last() {
            bcd(rs, 2, self.index as i32 + 1);
        } else {
            (rs[2], rs[3]) = (0x0a, 0x0a);
        }
    }

    /// The 75 Hz drive tick: read or skip one sector, then start pending seeks.
    pub fn update(&mut self, cmd: &[u8; 10]) {
        let mut played_audio = false;
        if self.latency > 0 {
            self.latency -= 1;
            self.decode([0; 4]);
        } else if self.status == CD_PLAY {
            if self.index >= self.last() {
                self.status = CD_END;
                self.dm = 1;
                self.cdda.fill(0);
                self.cdda_pos = 0;
                return;
            }
            let t = self.disc.as_ref().unwrap().tracks[self.index].clone();
            if t.data {
                self.dm = 1;
                let m = self.lba + 150;
                let h = |v: i32| (((v / 10) << 4) | (v % 10)) as u8;
                self.decode([h(m / 75 / 60), h((m / 75) % 60), h(m % 75), 1]);
            } else {
                if self.lba >= t.start {
                    self.dm = 0;
                }
                let disc = self.disc.as_ref().unwrap();
                disc.audio(self.index, self.lba, &mut self.cdda);
                // Keep fractional phase across consecutive 75 Hz frames to avoid clicks.
                self.cdda_pos &= 0xffff;
                played_audio = true;
                self.decode([0; 4]);
            }
            self.lba += 1;
            if self.lba >= t.end {
                self.index += 1;
                self.dm = 1;
            }
        } else if self.status == CD_SCAN {
            if let Some(disc) = &self.disc {
                let end = disc.end();
                self.lba = (self.lba + self.scan_dir as i32).clamp(0, end);
                self.index = disc
                    .tracks
                    .iter()
                    .position(|t| t.end > self.lba)
                    .unwrap_or(disc.tracks.len());
                if self.lba >= end {
                    self.status = CD_END;
                }
            }
            self.dm = 1;
            self.decode([0; 4]);
        } else {
            self.decode([0; 4]);
        }
        if !played_audio {
            self.cdda.fill(0);
            self.cdda_pos = 0;
        }
        if self.pending != 0 && self.status != CD_OPEN {
            let d = |i: usize| (cmd[i] * 10 + cmd[i + 1]) as i32;
            let end = self.disc.as_ref().map_or(0, Disc::end);
            let lba = ((d(2) * 60 + d(4)) * 75 + d(6) - 150).clamp(0, end);
            if self.latency == 0 {
                self.latency = 12;
            }
            self.latency += (lba - self.lba).unsigned_abs() * 120 / 270_000;
            self.lba = lba;
            let tracks = self.disc.as_ref().map_or(&[][..], |d| &d.tracks[..]);
            self.index = tracks
                .iter()
                .position(|t| t.end > lba)
                .unwrap_or(tracks.len());
            self.dm = 1;
            self.status = std::mem::take(&mut self.pending);
        }
    }

    fn decode(&mut self, header: [u8; 4]) {
        if self.ctrl[0] & DECEN == 0 {
            return;
        }
        self.head[0] = header;
        self.stat[3] = 0;
        self.ifstat &= !DECI;
        self.deci_until = self.cycles + DECI_CLOCKS;
        if self.ifctrl & DECIEN != 0 {
            if self.irq & DTEI == 0 {
                self.irq5 = true;
            }
            self.irq |= DECI;
        }
        if self.ctrl[0] & WRRQ != 0 {
            self.pt = self.pt.wrapping_add(2352);
            self.wa = self.wa.wrapping_add(2352);
            let mut off = (self.pt & 0x3fff) as usize;
            self.ram[off..off + 4].copy_from_slice(&header);
            off += 4;
            if header[3] == 1 {
                if let Some(d) = &self.disc {
                    d.read(self.lba, &mut self.ram[off..off + 2048]);
                }
                off += 2048;
            }
            if off > 0x4000 {
                self.ram.copy_within(0x4000..off, 0);
            }
        }
    }

    fn deci_expired(&mut self) {
        if self.cycles > self.deci_until {
            self.ifstat |= DECI;
            self.irq &= !DECI;
        }
    }

    fn transfer_end(&mut self) {
        self.dbc = 0xffff;
        self.ifstat |= DTBSY | DTEN;
        self.ifstat &= !DTEI;
        if self.ifctrl & DTEIEN != 0 {
            if self.irq & DECI != 0 {
                self.deci_expired();
            }
            if self.irq == 0 {
                self.irq5 = true;
            }
            self.irq |= DTEI;
        }
        self.dd |= 0x80;
    }

    fn host_next(&mut self) {
        let a = (self.dac & 0x3ffe) as usize;
        self.host = u16::from_be_bytes([self.ram[a], self.ram[a + 1]]);
        self.dac = self.dac.wrapping_add(2);
        self.dbc = self.dbc.wrapping_sub(2);
        if (self.dbc as i16) < 0 {
            self.transfer_end();
        }
    }

    /// Host data port read by the main (`MAIN_ACCESS`) or sub CPU.
    pub fn host_read(&mut self, access: u8) -> u16 {
        let data = self.host;
        self.out = data;
        if self.dd & 0x47 == access {
            if self.dd & 0x80 != 0 {
                self.dd &= !0x40;
            } else {
                self.host_next();
            }
        }
        data
    }

    pub fn dma_init(&mut self) {
        if self.ifstat & DTEN != 0 {
            return;
        }
        self.dma_clock = 0;
        if matches!(self.dd & 7, 2 | 3) {
            self.dd |= 0x40;
            self.host_next();
        }
    }

    /// Destination (4 PCM, 5 PRG-RAM, 7 word RAM) of an active DMA.
    pub fn dma_dest(&self) -> Option<u8> {
        (self.ifstat & DTEN == 0 && self.dd & 0x80 == 0)
            .then_some(self.dd & 7)
            .filter(|d| matches!(d, 4 | 5 | 7))
    }

    /// Bytes due after `c` more sub clocks (4 sub-CPU clocks per byte in 8-byte
    /// bursts, GPGX `DMA_CYCLES_PER_BYTE = 16` at 50 MHz), as (buffer address,
    /// count). Call `dma_done` after copying them.
    pub fn dma_due(&mut self, c: u32) -> (u16, usize) {
        self.dma_clock += c;
        let n = ((self.dma_clock / 4) & !7) as usize;
        let n = n.min(self.dbc as usize + 1);
        self.dma_clock -= n as u32 * 4;
        (self.dac, n)
    }

    pub fn dma_done(&mut self, n: usize) {
        self.dac = self.dac.wrapping_add(n as u16);
        if n > self.dbc as usize {
            self.transfer_end();
            self.dd = (self.dd & 7) | 0x80;
        } else {
            self.dbc -= n as u16;
        }
    }

    pub fn reg_write(&mut self, v: u8) {
        match self.ar {
            0x01 => {
                let mut prev = self.irq;
                if self.cycles > self.deci_until {
                    self.ifstat |= DECI;
                    prev &= !DECI;
                }
                self.irq = !self.ifstat & v & (DTEIEN | DECIEN);
                if self.irq != 0 && prev == 0 {
                    self.irq5 = true;
                }
                if v & DOUTEN == 0 {
                    self.ifstat |= DTBSY | DTEN;
                }
                self.ifctrl = v;
            }
            0x02 => self.dbc = (self.dbc & 0xff00) | v as u16,
            0x03 => self.dbc = (self.dbc & 0xff) | ((v & 15) as u16) << 8,
            0x04 => self.dac = (self.dac & 0xff00) | v as u16,
            0x05 => self.dac = (self.dac & 0xff) | (v as u16) << 8,
            0x06 => {
                if self.ifctrl & DOUTEN != 0 {
                    self.ifstat &= !(DTBSY | DTEN);
                    self.dd &= 7;
                    self.dma_init();
                }
            }
            0x07 => {
                self.ifstat |= DTEI;
                self.irq &= !DTEI;
            }
            0x08 => self.wa = (self.wa & 0xff00) | v as u16,
            0x09 => self.wa = (self.wa & 0xff) | (v as u16) << 8,
            0x0a => {
                self.stat[0] = v & DECEN;
                if v & DECEN == 0 {
                    self.ifstat |= DECI;
                    self.irq &= !DECI;
                }
                self.ctrl[0] = v;
                self.stat2();
            }
            0x0b => {
                self.ctrl[1] = v;
                self.stat2();
            }
            0x0c => self.pt = (self.pt & 0xff00) | v as u16,
            0x0d => self.pt = (self.pt & 0xff) | (v as u16) << 8,
            0x0f => self.cdc_reset(),
            _ => {}
        }
        self.next_ar();
    }

    fn stat2(&mut self) {
        self.stat[2] = if self.ctrl[0] & AUTORQ != 0 {
            (self.ctrl[1] & MODRQ) | ((self.head[1][2] & 0x20) >> 3)
        } else {
            self.ctrl[1] & (MODRQ | FORMRQ)
        };
    }

    fn next_ar(&mut self) {
        if self.ar != 0 {
            self.ar = (self.ar + 1) & self.model.ar_mask();
        }
    }

    pub fn reg_read(&mut self) -> u8 {
        let head = self.head[(self.ctrl[1] & SHDREN) as usize];
        let v = match self.ar {
            0x01 => {
                self.deci_expired();
                self.ifstat
            }
            0x02 => self.dbc as u8,
            0x03 => (self.dbc >> 8) as u8,
            0x04..=0x07 => head[self.ar as usize - 4],
            0x08 => self.pt as u8,
            0x09 => (self.pt >> 8) as u8,
            0x0a => self.wa as u8,
            0x0b => (self.wa >> 8) as u8,
            0x0c => self.stat[0],
            0x0d => 0,
            0x0e => self.stat[2],
            0x0f => {
                let v = self.stat[3];
                self.stat[3] = VALST;
                self.ifstat |= DECI;
                self.irq &= !DECI;
                v
            }
            _ => 0xff,
        };
        self.next_ar();
        v
    }

    /// Sub `$FF8034/5` byte write: the LC7883 takes the upper 12 bits; the
    /// WonderMegas' 8-bit filters latch only the upper byte (GPGX `scd.c`).
    pub fn fader_write(&mut self, hi: bool, v: u8) {
        let sh = if hi { 8 } else { 0 };
        self.fader_reg = (self.fader_reg & !(0xff << sh)) | (v as u16) << sh;
        match self.model {
            Model::Standard | Model::Cdx => self.fader[1] = self.fader_reg >> 4,
            // CXD2554M: a 7-bit volume.
            Model::WonderMega if hi => self.fader[1] = ((v & 0x7f) as u32 * 1024 / 127) as u16,
            // SM5841A: bit 0 clear sets the attenuation, bits 1-7 LSB first.
            Model::WonderMega2 if hi && v & 1 == 0 => {
                let att = (v.reverse_bits() & 0x7f) as u32;
                self.fader[1] = ((127 - att) * 1024 / 127) as u16;
            }
            _ => {}
        }
    }

    /// One CD-DA output sample at `rate` Hz, resampled from 44.1 kHz and
    /// faded one step per CD sample (GPGX `cdd_read_audio`).
    pub fn cdda_sample(&mut self, rate: u32) -> (i32, i32) {
        let i = (self.cdda_pos >> 16) as usize * 4;
        if self.dm != 0 || i + 4 > self.cdda.len() {
            return (0, 0);
        }
        let step = ((44_100u64 << 16) / rate.max(1) as u64) as u32;
        let before = self.cdda_pos >> 16;
        self.cdda_pos += step;
        let [cur, end] = &mut self.fader;
        for _ in before..self.cdda_pos >> 16 {
            if *cur < *end {
                *cur += 1;
            } else if *cur > *end {
                *cur -= 1;
            }
        }
        let mul = if *cur & 0x7fc != 0 {
            *cur & 0x7fc
        } else {
            *cur & 3
        } as i32;
        let f = &self.cdda[i..i + 4];
        let l = i16::from_le_bytes([f[0], f[1]]) as i32;
        let r = i16::from_le_bytes([f[2], f[3]]) as i32;
        (l * mul / 1024, r * mul / 1024)
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        let b = [
            self.status,
            self.pending,
            self.dm,
            self.ifstat,
            self.ifctrl,
            self.irq,
            self.dd,
            self.ar,
        ];
        w.bytes(&b);
        w.bytes(&self.ctrl);
        w.bytes(&self.stat);
        w.bytes(&self.head[0]);
        w.bytes(&self.head[1]);
        for v in [
            self.dbc,
            self.dac,
            self.pt,
            self.wa,
            self.host,
            self.out,
            self.dma_addr,
        ] {
            w.u16(v);
        }
        for v in [
            self.index as u32,
            self.lba as u32,
            self.latency,
            self.dma_clock,
        ] {
            w.u32(v);
        }
        w.u64(self.deci_until);
        w.u64(self.cycles);
        w.bool(self.irq5);
        w.u16s(&[self.fader[0], self.fader[1], self.fader_reg]);
        w.bytes(&self.cdda);
        w.u32(self.cdda_pos);
        w.u8(self.scan_dir as u8);
    }

    pub fn load(&mut self, r: &mut StateReader) -> bool {
        r.bytes_into(&mut self.ram);
        let mut b = [0u8; 8];
        r.bytes_into(&mut b);
        [
            self.status,
            self.pending,
            self.dm,
            self.ifstat,
            self.ifctrl,
            self.irq,
            self.dd,
            self.ar,
        ] = b;
        r.bytes_into(&mut self.ctrl);
        r.bytes_into(&mut self.stat);
        r.bytes_into(&mut self.head[0]);
        r.bytes_into(&mut self.head[1]);
        [
            self.dbc,
            self.dac,
            self.pt,
            self.wa,
            self.host,
            self.out,
            self.dma_addr,
        ] = [
            r.u16(),
            r.u16(),
            r.u16(),
            r.u16(),
            r.u16(),
            r.u16(),
            r.u16(),
        ];
        let [index, lba, latency, dma_clock] = [r.u32(), r.u32(), r.u32(), r.u32()];
        (self.index, self.lba, self.latency, self.dma_clock) =
            (index as usize, lba as i32, latency, dma_clock);
        self.deci_until = r.u64();
        self.cycles = r.u64();
        self.irq5 = r.bool();
        let mut f = [0u16; 3];
        r.u16s_into(&mut f);
        [self.fader[0], self.fader[1], self.fader_reg] = f;
        r.bytes_into(&mut self.cdda);
        self.cdda_pos = r.u32();
        self.scan_dir = r.u8() as i8;
        !r.bad
            && self.cdda.len() == 2352
            && self.index <= self.last()
            && self.ar <= self.model.ar_mask()
            && self.fader[0] <= 0x400
            && self.fader[1] <= 0x400
    }
}
