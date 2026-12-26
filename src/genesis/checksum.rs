//! Hacks and translations often leave the original's checksum in the header.
//! A game that adds itself up then stops, on a console too. The right sum in
//! the header cures that, but some dumps need the wrong one: their test has
//! another range, or a pirate has reversed it. So the program decides, in a
//! trial of a few seconds of its time before it is first shown.
use super::{Genesis, button};
use std::collections::HashSet;

/// Frames without anything new after which a program counts as stopped.
const STILL: u32 = 60;

/// What a program does with one checksum in its header.
struct Trial {
    /// The last frame with a picture that no frame before it had. An error
    /// screen can flash.
    picture: u32,
    /// Nothing at all has happened for the last `STILL` frames.
    frozen: bool,
}

impl Trial {
    fn new(mut g: Genesis, sum: u16, frames: u32) -> Self {
        g.hw.cart.rom[0x18e..0x190].copy_from_slice(&sum.to_be_bytes());
        g.hw.vdp.skip_render = true;
        let mut seen = HashSet::new();
        let (mut picture, mut changed) = (0, 0);
        let mut before = (0, [0; 8], [0; 8]);
        for frame in 1..=frames {
            // Some games look only when they are past their title.
            let press = frame > 200 && frame % 60 < 6;
            g.hw.io.buttons[0] = if press { button::START } else { 0 };
            g.run_frame();
            g.audio.clear();
            let vdp = &g.hw.vdp;
            let colors = vdp.cram.map(u16::to_be_bytes);
            let shown = hash(colors.as_flattened(), hash(&vdp.vram[..], 0));
            if seen.insert(shown) {
                picture = frame;
            }
            let now = (hash(&g.hw.ram, shown), g.cpu.d, g.cpu.a);
            if now != before {
                (before, changed) = (now, frame);
            }
            if frame - changed == STILL {
                let frozen = true;
                return Self { picture, frozen };
            }
        }
        let frozen = false;
        Self { picture, frozen }
    }
}

fn hash(bytes: &[u8], seed: u64) -> u64 {
    let (words, _) = bytes.as_chunks::<8>();
    words.iter().fold(seed, |h, &w| {
        (h.rotate_left(23) ^ u64::from_le_bytes(w)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    })
}

/// Whether an instruction names the header's checksum: at an absolute address
/// of 16 or 32 bits, or by its distance. This is what all games use that look.
fn looks(rom: &[u8]) -> bool {
    let (words, _) = rom.as_chunks::<2>();
    let words = words.iter().map(|&w| u16::from_be_bytes(w));
    let mut before = 0;
    words.enumerate().skip(0x100).any(|(i, word)| {
        let target = match std::mem::replace(&mut before, word) {
            op if op == 0 || op & 0x3f == 0x38 => u32::from(word),
            op if op & 0x3f == 0x3a => {
                (2 * i as u32).wrapping_add_signed(word.cast_signed().into())
            }
            _ => 0,
        };
        target == 0x18e
    })
}

/// Whether the program stops because its header has the sum `old`, and would
/// run on with `right`. `power_on` gives a machine that has not run.
pub(super) fn stops_for(old: u16, right: u16, power_on: impl Fn() -> Genesis) -> bool {
    let g = power_on();
    if !looks(&g.hw.cart.rom) {
        return false;
    }
    // Time to add up the ROM, at 48 cycles a word, and to get to the title.
    let words = g.hw.cart.rom.len().min(0x40_0000) as u32 / 2;
    let frames = 420 + words / 2_663;
    let with_old = Trial::new(g, old, frames);
    let quiet = with_old.picture + STILL;
    if !with_old.frozen && quiet > frames {
        return false;
    }
    let with_right = Trial::new(power_on(), right, frames);
    with_right.picture >= quiet || with_old.frozen && !with_right.frozen
}
