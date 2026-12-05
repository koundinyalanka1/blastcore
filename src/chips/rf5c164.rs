//! Ricoh RF5C164 PCM (Sega CD): 8 channels, 64 KiB wave RAM, one output
//! sample every 384 sub-CPU clocks (32.55 kHz).
use crate::state::{StateReader, StateWriter};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Channel {
    env: u8,
    pan: u8,
    fd: u16,
    ls: u16,
    st: u8,
    /// 16.11 fixed-point wave RAM address.
    addr: u32,
}

#[derive(Clone)]
pub struct Pcm {
    pub ram: Vec<u8>,
    ch: [Channel; 8],
    /// Register 8: a 0 bit keys the channel on.
    off: u8,
    enabled: bool,
    bank: u8,
    cur: u8,
    pub out: (i32, i32),
}

impl Default for Pcm {
    fn default() -> Self {
        Self::new()
    }
}

impl Pcm {
    pub fn new() -> Self {
        let mut ch = [Channel::default(); 8];
        for c in &mut ch {
            c.pan = 0xff;
        }
        Self {
            ram: vec![0; 0x10000],
            ch,
            off: 0xff,
            enabled: false,
            bank: 0,
            cur: 0,
            out: (0, 0),
        }
    }

    /// `a` is the register/RAM index: 0-$1FFF from the odd bytes of $FF0000.
    pub fn read(&self, a: u32) -> u8 {
        if a & 0x1000 != 0 {
            return self.ram[(self.bank as usize) << 12 | (a & 0xfff) as usize];
        }
        match a {
            0x10..=0x1f => {
                let addr = self.ch[((a >> 1) & 7) as usize].addr >> 11;
                if a & 1 == 0 {
                    addr as u8
                } else {
                    (addr >> 8) as u8
                }
            }
            _ => 0xff,
        }
    }

    pub fn write(&mut self, a: u32, v: u8) {
        if a & 0x1000 != 0 {
            self.ram[(self.bank as usize) << 12 | (a & 0xfff) as usize] = v;
            return;
        }
        let cur = self.cur as usize;
        match a {
            0 => self.ch[cur].env = v,
            1 => self.ch[cur].pan = v,
            2 => self.ch[cur].fd = (self.ch[cur].fd & 0xff00) | v as u16,
            3 => self.ch[cur].fd = (self.ch[cur].fd & 0xff) | (v as u16) << 8,
            4 => self.ch[cur].ls = (self.ch[cur].ls & 0xff00) | v as u16,
            5 => self.ch[cur].ls = (self.ch[cur].ls & 0xff) | (v as u16) << 8,
            6 => {
                self.ch[cur].st = v;
                if self.off & (1 << cur) != 0 {
                    self.ch[cur].addr = (v as u32) << 19;
                }
            }
            7 => {
                self.enabled = v & 0x80 != 0;
                if v & 0x40 != 0 {
                    self.cur = v & 7;
                } else {
                    self.bank = v & 15;
                }
            }
            8 => {
                self.off = v;
                for (i, c) in self.ch.iter_mut().enumerate() {
                    if v & (1 << i) != 0 {
                        c.addr = (c.st as u32) << 19;
                    }
                }
            }
            _ => {}
        }
    }

    /// Advance one output sample.
    pub fn tick(&mut self) {
        if !self.enabled {
            self.out = (0, 0);
            return;
        }
        let (mut l, mut r) = (0i32, 0i32);
        for (i, c) in self.ch.iter_mut().enumerate() {
            if self.off & (1 << i) != 0 {
                continue;
            }
            let mut s = self.ram[(c.addr >> 11) as usize & 0xffff];
            if s == 0xff {
                c.addr = (c.ls as u32) << 11;
                s = self.ram[c.ls as usize];
            } else {
                c.addr = (c.addr + c.fd as u32) & 0x7ff_ffff;
            }
            if s == 0xff {
                continue;
            }
            let m = (s & 0x7f) as i32 * c.env as i32;
            let v = if s & 0x80 != 0 { m } else { -m };
            l += (v * (c.pan & 15) as i32) >> 5;
            r += (v * (c.pan >> 4) as i32) >> 5;
        }
        self.out = (l.clamp(-32768, 32767), r.clamp(-32768, 32767));
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        for c in &self.ch {
            for v in [c.env, c.pan, c.st] {
                w.u8(v);
            }
            w.u16(c.fd);
            w.u16(c.ls);
            w.u32(c.addr);
        }
        for v in [self.off, self.bank, self.cur] {
            w.u8(v);
        }
        w.bool(self.enabled);
        w.i32(self.out.0);
        w.i32(self.out.1);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.ram);
        for c in &mut self.ch {
            [c.env, c.pan, c.st] = [r.u8(), r.u8(), r.u8()];
            c.fd = r.u16();
            c.ls = r.u16();
            c.addr = r.u32() & 0x7ff_ffff;
        }
        [self.off, self.bank, self.cur] = [r.u8(), r.u8() & 15, r.u8() & 7];
        self.enabled = r.bool();
        self.out = (r.i32(), r.i32());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_and_loops_sign_magnitude_samples() {
        let mut p = Pcm::new();
        p.write(7, 0x80); // bank 0
        for i in 0..4 {
            p.write(0x1000 + i, if i < 2 { 0x80 | 0x40 } else { 0x40 });
        }
        p.write(0x1004, 0xff);
        p.write(7, 0xc0); // channel 0
        for (r, v) in [
            (0, 0xff),
            (1, 0x11),
            (2, 0x00),
            (3, 0x08),
            (4, 0),
            (5, 0),
            (6, 0),
        ] {
            p.write(r, v);
        }
        p.write(8, 0xfe);
        let mut seq = Vec::new();
        for _ in 0..6 {
            p.tick();
            seq.push(p.out.0.signum());
        }
        assert_eq!(seq, [1, 1, -1, -1, 1, 1]);
        assert_eq!(p.out.0, p.out.1);
        assert_eq!(p.read(0x10), 1, "address after the loop");
        assert_eq!(p.read(0x00), 0xff, "unused register reads $FF");
        // Keyed-off channel reloads address immediately on ST write.
        p.write(8, 0xff);
        p.write(6, 0x12);
        assert_eq!((p.read(0x10), p.read(0x11)), (0x00, 0x12));
        let mut w = StateWriter::new();
        p.save(&mut w);
        let mut q = Pcm::new();
        q.load(&mut StateReader::new(&w.buf));
        p.tick();
        q.tick();
        assert_eq!(p.out, q.out);
    }
}
