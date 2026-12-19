//! Reuse decoded background rows while their VRAM inputs are unchanged.
//!
//! VRAM is public between frames. Compare all 64 pages with a snapshot
//! just before active display, including changes made through a direct
//! memory pointer. During display only the VDP writes VRAM. Those writes
//! exclude the touched pages from both lookups and insertions until the
//! next snapshot. Sprite evaluation, palette changes and interrupts always
//! run, even on a cache hit.

#[derive(Clone)]
struct Row<K, const W: usize> {
    key: K,
    pages: u64,
    pixels: [u8; W],
}

pub(crate) struct Background<K, const W: usize, const PAGE: usize> {
    snapshot: Vec<[u8; PAGE]>,
    rows: Vec<Row<K, W>>,
    changed: u64,
    active: bool,
}

impl<K, const W: usize, const PAGE: usize> Default for Background<K, W, PAGE> {
    fn default() -> Self {
        Self {
            snapshot: Vec::new(),
            rows: Vec::new(),
            changed: 0,
            active: false,
        }
    }
}

// Save-state readers clone the VDP. The cache is derived and can start cold.
impl<K, const W: usize, const PAGE: usize> Clone for Background<K, W, PAGE> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// On 32-bit ARM a general memcmp can compare one byte at a
/// time when VRAM and the snapshot have different alignments.
#[inline(always)]
pub(crate) fn different<const N: usize>(page: &[u8; N], old: &[u8; N]) -> bool {
    #[cfg(all(
        target_arch = "arm",
        target_endian = "little",
        any(target_os = "linux", target_os = "android")
    ))]
    if N != 0 && N.is_multiple_of(64) {
        if crate::arm_neon::available() {
            // SAFETY: the CPU advertises NEON and both pages hold
            // a positive multiple of 64 bytes.
            return unsafe { crate::arm_neon::different(page, old) };
        }
        // Scalar ARM cores still benefit from testing several words
        // at once. Inspect every byte, even on misaligned pages.
        let blocks = page.as_chunks::<64>().0.iter().zip(old.as_chunks::<64>().0);
        for (a, b) in blocks {
            let mut bits = 0;
            for (&x, &y) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
                bits |= u32::from_ne_bytes(x) ^ u32::from_ne_bytes(y);
            }
            if bits != 0 {
                return true;
            }
        }
        return false;
    }
    old != page
}

impl<K: Eq + Copy + Default, const W: usize, const PAGE: usize> Background<K, W, PAGE> {
    pub fn begin(&mut self, vram: &[u8], rows: usize) {
        let (pages, rest) = vram.as_chunks::<PAGE>();
        assert!(pages.len() == 64 && rest.is_empty());
        if self.snapshot.is_empty() {
            self.snapshot.extend_from_slice(pages);
            self.rows.resize(
                rows,
                Row {
                    key: K::default(),
                    pages: 0,
                    pixels: [0; W],
                },
            );
        } else {
            let mut dirty = 0u64;
            for (i, (old, current)) in self.snapshot.iter_mut().zip(pages).enumerate() {
                if different(current, old) {
                    *old = *current;
                    dirty |= 1 << i;
                }
            }
            if dirty != 0 {
                for row in &mut self.rows {
                    if row.pages & dirty != 0 {
                        row.pages = 0;
                    }
                }
            }
        }
        self.changed = 0;
        self.active = true;
    }

    /// During active display, only the VDP writes its public memories.
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn end(&mut self) {
        self.active = false;
    }

    pub fn write(&mut self, addr: usize) {
        self.changed |= 1 << (addr / PAGE);
    }

    pub fn get(&self, index: usize, key: K) -> Option<&[u8; W]> {
        if !self.active {
            return None;
        }
        let row = &self.rows[index];
        (row.pages != 0 && row.pages & self.changed == 0 && row.key == key).then_some(&row.pixels)
    }

    pub fn put(&mut self, index: usize, key: K, pages: u64, pixels: &[u8]) -> bool {
        if self.active && pages & self.changed == 0 {
            let row = &mut self.rows[index];
            row.key = key;
            row.pages = pages;
            row.pixels.copy_from_slice(&pixels[..W]);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    fn check<const N: usize>() {
        let mut data = [0; 1040];
        for offset in 0..16 {
            let a = std::array::from_fn(|i| i.wrapping_mul(29) as u8);
            let b: &mut [u8; N] = (&mut data[offset..offset + N]).try_into().unwrap();
            *b = a;
            assert!(!super::different(&a, b));
            for i in 0..N {
                b[i] ^= 1 << (i % 8);
                assert!(super::different(&a, b));
                b[i] = a[i];
            }
        }
    }
    #[test]
    fn vram_compare_finds_changes_at_every_offset() {
        check::<256>();
        check::<1024>();
    }
}
