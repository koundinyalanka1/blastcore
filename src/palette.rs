//! Convert an indexed scanline to 32-bit pixels. The Mega Drive uses
//! indices 0..=63 with its backdrop at 0. The 8-bit VDPs also use 64 for
//! the backdrop. Entries 0..=63 share their high byte (0xff or 0).

/// In TMS modes the sprite flag does not change the palette, and
/// index 0 maps to the same backdrop as index 64.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(crate) fn expand_tms(frame: &mut [u32], indices: &[u8; 256], lut: &[u32; 256]) {
    use std::arch::aarch64::*;
    debug_assert!(
        indices
            .iter()
            .all(|&i| lut[i as usize] == lut[(i & 15) as usize])
    );
    let dst: &mut [u32; 256] = frame.try_into().unwrap();
    // SAFETY: NEON is enabled, the table covers sixteen u32 entries
    // and each iteration reads and writes sixteen complete pixels.
    unsafe {
        let table = vld4q_u8(lut.as_ptr().cast());
        for (out, src) in dst
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip(indices.as_chunks::<16>().0)
        {
            let x = vandq_u8(vld1q_u8(src.as_ptr()), vdupq_n_u8(15));
            let pixels = uint8x16x4_t(
                vqtbl1q_u8(table.0, x),
                vqtbl1q_u8(table.1, x),
                vqtbl1q_u8(table.2, x),
                table.3,
            );
            vst4q_u8(out.as_mut_ptr().cast(), pixels);
        }
    }
}

/// TMS indices below 128 use only their low nibble. PSHUFB
/// ignores bits 4..6, so tile, sprite and backdrop entries can
/// share a table. Each palette entry has the same high byte.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
pub(crate) unsafe fn expand_tms(frame: &mut [u32], indices: &[u8; 256], lut: &[u32; 256]) {
    use std::arch::x86_64::*;
    debug_assert!(
        indices
            .iter()
            .all(|&i| i < 128 && lut[i as usize] == lut[(i & 15) as usize])
    );
    let dst: &mut [u32; 256] = frame.try_into().unwrap();
    // SAFETY: the four loads read exactly 16 palette entries. All
    // other accesses stay within full 16-pixel chunks. Unaligned
    // addresses are supported for both loads and stores.
    unsafe {
        let order = _mm_setr_epi8(0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15);
        let pal = lut.as_ptr().cast::<__m128i>();
        let [a, b, c, d] =
            [0, 1, 2, 3].map(|i| _mm_shuffle_epi8(_mm_loadu_si128(pal.add(i)), order));
        let bg0 = _mm_unpacklo_epi32(a, b);
        let bg1 = _mm_unpacklo_epi32(c, d);
        let blue = _mm_unpacklo_epi64(bg0, bg1);
        let green = _mm_unpackhi_epi64(bg0, bg1);
        let red = _mm_unpacklo_epi64(_mm_unpackhi_epi32(a, b), _mm_unpackhi_epi32(c, d));
        let alpha = _mm_set1_epi8((lut[0] >> 24) as i8);
        for (out, src) in dst
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip(indices.as_chunks::<16>().0)
        {
            let x = _mm_loadu_si128(src.as_ptr().cast());
            let b = _mm_shuffle_epi8(blue, x);
            let g = _mm_shuffle_epi8(green, x);
            let r = _mm_shuffle_epi8(red, x);
            let bg0 = _mm_unpacklo_epi8(b, g);
            let bg1 = _mm_unpackhi_epi8(b, g);
            let ra0 = _mm_unpacklo_epi8(r, alpha);
            let ra1 = _mm_unpackhi_epi8(r, alpha);
            let p = out.as_mut_ptr().cast::<__m128i>();
            _mm_storeu_si128(p, _mm_unpacklo_epi16(bg0, ra0));
            _mm_storeu_si128(p.add(1), _mm_unpackhi_epi16(bg0, ra0));
            _mm_storeu_si128(p.add(2), _mm_unpacklo_epi16(bg1, ra1));
            _mm_storeu_si128(p.add(3), _mm_unpackhi_epi16(bg1, ra1));
        }
    }
}

#[cfg(all(
    test,
    any(
        target_arch = "x86_64",
        all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ),
        all(
            target_arch = "arm",
            target_endian = "little",
            any(target_os = "linux", target_os = "android")
        )
    )
))]
#[test]
fn tms_palettes_match_the_shared_sprite_and_tile_colours() {
    for seed in 0..=255u32 {
        let lut = std::array::from_fn(|i| {
            ((seed & 1) * 0xff00_0000) | (((i as u32 & 15) * 0x053651 + seed * 127) & 0xff_ffff)
        });
        let idx: [u8; 256] = std::array::from_fn(|i| if i % 37 == 0 { 64 } else { (i % 32) as u8 });
        let mut buf = [123u32; 258];
        let line = &mut buf[1..=256];
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("ssse3") {
            // SAFETY: SSSE3 is available.
            unsafe {
                expand_tms(line, &idx, &lut);
            }
        } else {
            return;
        }
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        expand_tms(line, &idx, &lut);
        #[cfg(all(
            target_arch = "arm",
            target_endian = "little",
            any(target_os = "linux", target_os = "android")
        ))]
        if crate::arm_neon::available() {
            // SAFETY: NEON is available.
            unsafe {
                crate::arm_neon::expand_tms(line.try_into().unwrap(), &idx, &lut);
            }
        } else {
            return;
        }
        assert_eq!(line, &idx.map(|i| lut[i as usize]));
        assert_eq!((buf[0], buf[257]), (123, 123));
    }
}

/// The 8-bit systems use only 32 colours, plus index 64 for the
/// backdrop. Two NEON tables per component suffice for the whole line.
#[cfg_attr(target_arch = "arm", inline(always))]
pub(crate) fn expand_sms<const W: usize>(frame: &mut [u32], indices: &[u8; W], lut: &[u32; 256]) {
    debug_assert!(indices.iter().all(|&x| x < 32 || x == 64));
    #[cfg(all(
        target_arch = "arm",
        target_endian = "little",
        any(target_os = "linux", target_os = "android")
    ))]
    if W == 256 && crate::arm_neon::available() {
        let src = indices.as_slice().try_into().unwrap();
        // SAFETY: the CPU advertises NEON for this process.
        unsafe { crate::arm_neon::expand_sms(frame.try_into().unwrap(), src, lut) };
        return;
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    {
        use std::arch::aarch64::*;

        let dst: &mut [u32; W] = frame.try_into().unwrap();
        assert_eq!(W % 16, 0);
        // SAFETY: NEON is enabled. The two interleaved loads read the
        // first 32 palette entries. Both slices hold W / 16 complete chunks
        // and the loads and stores allow unaligned addresses.
        unsafe {
            let p = lut.as_ptr();
            let a = vld4q_u8(p.cast());
            // Only the first half needs alpha. LLVM otherwise lowers the
            // second load to multiple table shuffles for the three used
            // channels. A single LD4 reads the complete second half.
            let (b0, b1, b2): (uint8x16_t, uint8x16_t, uint8x16_t);
            core::arch::asm!(
                "ld4 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [{ptr}]",
                ptr = in(reg) p.add(16),
                lateout("v0") b0, lateout("v1") b1, lateout("v2") b2, lateout("v3") _,
                options(readonly, nostack, preserves_flags),
            );
            let blue = uint8x16x2_t(a.0, b0);
            let green = uint8x16x2_t(a.1, b1);
            let red = uint8x16x2_t(a.2, b2);
            let [b, g, r, _] = lut[64].to_le_bytes().map(|v| vdupq_n_u8(v));
            for (out, src) in dst
                .as_chunks_mut::<16>()
                .0
                .iter_mut()
                .zip(indices.as_chunks::<16>().0)
            {
                let x = vld1q_u8(src.as_ptr());
                let pixels = uint8x16x4_t(
                    vqtbx2q_u8(b, blue, x),
                    vqtbx2q_u8(g, green, x),
                    vqtbx2q_u8(r, red, x),
                    a.3,
                );
                vst4q_u8(out.as_mut_ptr().cast(), pixels);
            }
        }
    }
    #[cfg(not(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    )))]
    expand(frame, indices, lut);
}

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(crate) fn expand(frame: &mut [u32], indices: &[u8], lut: &[u32; 256]) {
    use std::arch::aarch64::*;

    assert_eq!(frame.len(), indices.len());
    let (out, tail) = frame.as_chunks_mut::<16>();
    let (input, rest) = indices.as_chunks::<16>();
    // SAFETY: NEON is enabled at build time. Each interleaved load reads
    // 16 u32 entries of the 256-entry table. Each input and output chunk
    // contains exactly 16 pixels. These intrinsics allow unaligned memory.
    unsafe {
        let p = lut.as_ptr();
        let a = vld4q_u8(p.cast());
        let b = vld4q_u8(p.add(16).cast());
        let c = vld4q_u8(p.add(32).cast());
        let d = vld4q_u8(p.add(48).cast());
        let blue = uint8x16x4_t(a.0, b.0, c.0, d.0);
        let green = uint8x16x4_t(a.1, b.1, c.1, d.1);
        let red = uint8x16x4_t(a.2, b.2, c.2, d.2);
        // The first 16 palette entries supply the constant high byte.
        // Slot 64 may be unused on the Mega Drive.
        let alpha = a.3;
        let [b, g, r, _] = lut[64].to_le_bytes().map(|v| vdupq_n_u8(v));
        for (dst, src) in out.iter_mut().zip(input) {
            let x = vld1q_u8(src.as_ptr());
            // TBX keeps the backdrop in lanes outside the 64-entry table.
            let pixels = uint8x16x4_t(
                vqtbx4q_u8(b, blue, x),
                vqtbx4q_u8(g, green, x),
                vqtbx4q_u8(r, red, x),
                alpha,
            );
            vst4q_u8(dst.as_mut_ptr().cast(), pixels);
        }
    }
    for (dst, &index) in tail.iter_mut().zip(rest) {
        *dst = lut[index as usize];
    }
}

#[cfg(not(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
)))]
#[inline(always)]
pub(crate) fn expand(frame: &mut [u32], indices: &[u8], lut: &[u32; 256]) {
    let (frame8, frame_rest) = frame.as_chunks_mut::<8>();
    let (top8, top_rest) = indices.as_chunks::<8>();
    for (dst, t) in frame8.iter_mut().zip(top8) {
        *dst = t.map(|t| lut[t as usize]);
    }
    for (dst, &t) in frame_rest.iter_mut().zip(top_rest) {
        *dst = lut[t as usize];
    }
}

#[cfg(test)]
#[test]
fn palette_expansion_matches_scalar_lookup() {
    for alpha in [0, 0xff00_0000] {
        let lut = std::array::from_fn(|i| alpha | ((i as u32 * 0x357ad) & 0xff_ffff));
        let input: [u8; 320] = std::array::from_fn(|i| (i % 65) as u8);
        for n in [0, 1, 15, 16, 17, 256, 319, 320] {
            let mut buf = [0u32; 322];
            expand(&mut buf[1..n + 1], &input[..n], &lut);
            assert_eq!(&buf[1..n + 1], &input.map(|x| lut[x as usize])[..n]);
            assert_eq!((buf[0], buf[n + 1]), (0, 0));
        }
    }
}

#[cfg(test)]
#[test]
fn mega_drive_expansion_needs_only_the_first_64_colours() {
    let mut lut = [0; 256];
    for (i, c) in lut[..64].iter_mut().enumerate() {
        *c = 0xff00_0000 | (i as u32 * 0x031711);
    }
    let indices: [u8; 65] = std::array::from_fn(|i| (i & 63) as u8);
    let mut pixels = [0; 65];
    expand(&mut pixels, &indices, &lut);
    assert_eq!(pixels, indices.map(|i| lut[i as usize]));
}

#[cfg(test)]
#[test]
fn sms_expansion_preserves_every_colour_and_backdrop() {
    let lut = std::array::from_fn(|i| i as u32 * 0x10001);
    let indices = std::array::from_fn(|i| if i % 7 == 0 { 64 } else { (i & 31) as u8 });
    let mut pixels = [0; 258];
    expand_sms::<256>(&mut pixels[1..257], &indices, &lut);
    let mut crop = [0; 162];
    let visible = indices[48..208].try_into().unwrap();
    expand_sms::<160>(&mut crop[1..161], visible, &lut);
    assert_eq!(crop[1..161], pixels[49..209]);
    assert_eq!((crop[0], crop[161]), (0, 0));
    assert_eq!(pixels[1..257], indices.map(|x| lut[x as usize]));
    assert_eq!((pixels[0], pixels[257]), (0, 0));
}
