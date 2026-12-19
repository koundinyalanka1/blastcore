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
                if old != current {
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
