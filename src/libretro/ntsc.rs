//! Horizontal NTSC display simulation for the libretro video callback.
//! Work in luma and two colour-difference channels. Composite couples edge
//! energy into the quadrature carrier, S-video keeps luma and chroma separate,
//! and RGB only resamples the scanline.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Ntsc {
    #[default]
    Disabled,
    Monochrome,
    Composite,
    Svideo,
    Rgb,
}

impl Ntsc {
    pub fn width(self, visible: usize, full: usize) -> usize {
        if self == Self::Disabled {
            return visible;
        }
        if full == 320 {
            (full - 3) / 4 * 8 + 8
        } else {
            (full / 3 + 1) * 7 - (full - visible) * 5 / 2
        }
    }

    pub fn render(
        self,
        frame: &[u32],
        stride: usize,
        width: usize,
        height: usize,
        output_width: usize,
    ) -> Vec<u32> {
        let mut out = Vec::with_capacity(output_width * height);
        let mut row = vec![[0; 3]; width];
        let mut decoded = vec![[0; 3]; width];
        let positions: Vec<_> = (0..output_width)
            .map(|x| {
                let pos = x * (width - 1) * 256 / (output_width - 1);
                (pos / 256, (pos % 256) as i32)
            })
            .collect();
        for (line, src) in frame.chunks(stride).take(height).enumerate() {
            for (color, &pixel) in row.iter_mut().zip(src) {
                let r = (pixel >> 16 & 255) as i32;
                let g = (pixel >> 8 & 255) as i32;
                let b = (pixel & 255) as i32;
                let y = (77 * r + 150 * g + 29 * b + 128) >> 8;
                *color = [y, b - y, r - y];
            }
            for (x, dst) in decoded.iter_mut().enumerate() {
                let left = row[x.saturating_sub(1)];
                let right = row[(x + 1).min(width - 1)];
                let [mut y, mut u, mut v] = row[x];
                if self != Self::Rgb {
                    u = (left[1] + 2 * u + right[1]) / 4;
                    v = (left[2] + 2 * v + right[2]) / 4;
                    if self != Self::Svideo {
                        y = (left[0] + 6 * y + right[0]) / 8;
                    }
                    match self {
                        Self::Monochrome => {
                            u = 0;
                            v = 0;
                        }
                        Self::Composite => {
                            // Line-alternating carrier phase. Luma transitions cause
                            // false colour, and chroma transitions leak back into luma.
                            let phase = (x + 2 * line) & 3;
                            let cos = [1, 0, -1, 0][phase];
                            let sin = [0, 1, 0, -1][phase];
                            let edge = (row[x][0] - left[0]) / 4;
                            y += (cos * (right[1] - left[1]) + sin * (right[2] - left[2])) / 8;
                            u += edge * cos;
                            v += edge * sin;
                        }
                        _ => {}
                    }
                }
                *dst = [y + v, y - (77 * v + 29 * u) / 150, y + u];
            }
            // Fixed-point linear resampling with exact endpoints at either edge.
            for &(i, fraction) in &positions {
                let a = decoded[i];
                let b = decoded[(i + 1).min(width - 1)];
                let mut rgb = 0;
                for (first, last) in a.into_iter().zip(b) {
                    let value = first + (((last - first) * fraction) >> 8);
                    rgb = (rgb << 8) | value.clamp(0, 255) as u32;
                }
                out.push(rgb);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ntsc_presets_separate_luma_chroma_and_keep_each_row_independent() {
        let src = [0x101010, 0xf00402, 0x000080, 0xffffff, 0x008000];
        let frames = [Ntsc::Monochrome, Ntsc::Composite, Ntsc::Svideo, Ntsc::Rgb]
            .map(|mode| mode.render(&src, 5, 5, 1, 14));
        assert!(
            frames[0]
                .iter()
                .all(|p| p & 255 == (p >> 8) & 255 && p & 255 == p >> 16)
        );
        for (i, frame) in frames.iter().enumerate() {
            assert!(frames[..i].iter().all(|other| other != frame));
        }
        assert_eq!(frames[3][0], src[0]);
        for (w, full, expected) in [
            (320, 320, 640),
            (256, 256, 602),
            (248, 256, 582),
            (240, 256, 562),
            (160, 160, 378),
        ] {
            assert_eq!(Ntsc::Composite.width(w, full), expected);
        }
    }
}
