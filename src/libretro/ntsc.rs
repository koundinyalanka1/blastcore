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

    pub fn render_into(
        self,
        frame: &[u32],
        stride: usize,
        width: usize,
        height: usize,
        output_width: usize,
        out: &mut Vec<u32>,
    ) {
        let width = width.min(320);
        let output_width = output_width.min(640);
        out.resize(output_width * height, 0);
        if width == 0 || output_width == 0 || height == 0 {
            return;
        }
        let mut row = [[0i32; 3]; 320];
        let mut decoded = [[0i32; 3]; 320];
        let mut positions = [(0usize, 0usize, 0i32); 640];
        let last_in = width - 1;
        let last_out = (output_width - 1).max(1);
        for (x, pos_slot) in positions[..output_width].iter_mut().enumerate() {
            let pos = x * last_in * 256 / last_out;
            let i = pos / 256;
            *pos_slot = (i, (i + 1).min(last_in), (pos & 255) as i32);
        }
        let row = &mut row[..width];
        let decoded = &mut decoded[..width];
        let positions = &positions[..output_width];
        for (line, (src, dst_line)) in frame
            .chunks(stride)
            .take(height)
            .zip(out.chunks_exact_mut(output_width))
            .enumerate()
        {
            for (color, &pixel) in row.iter_mut().zip(src) {
                let r = (pixel >> 16 & 255) as i32;
                let g = (pixel >> 8 & 255) as i32;
                let b = (pixel & 255) as i32;
                let y = (77 * r + 150 * g + 29 * b + 128) >> 8;
                *color = [y, b - y, r - y];
            }
            for (x, dst) in decoded.iter_mut().enumerate() {
                let left = row[x.saturating_sub(1)];
                let right = row[(x + 1).min(last_in)];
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
            for (dst, &(i, i_next, fraction)) in dst_line.iter_mut().zip(positions) {
                let a = decoded[i];
                let b = decoded[i_next];
                let r = (a[0] + (((b[0] - a[0]) * fraction) >> 8)).clamp(0, 255) as u32;
                let g = (a[1] + (((b[1] - a[1]) * fraction) >> 8)).clamp(0, 255) as u32;
                let bl = (a[2] + (((b[2] - a[2]) * fraction) >> 8)).clamp(0, 255) as u32;
                *dst = (r << 16) | (g << 8) | bl;
            }
        }
    }

    #[cfg(test)]
    pub fn render(
        self,
        frame: &[u32],
        stride: usize,
        width: usize,
        height: usize,
        output_width: usize,
    ) -> Vec<u32> {
        let mut out = Vec::new();
        self.render_into(frame, stride, width, height, output_width, &mut out);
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
