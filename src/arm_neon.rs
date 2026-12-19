use crate::genesis::vdp::MAX_W;

// Some ARMv7 phones and TVs lack NEON. Keep the ordinary VFPv3-D16
// build and select the optional vector loop only when the OS allows it.
pub fn available() -> bool {
    static NEON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEON.get_or_init(|| {
        unsafe extern "C" {
            fn getauxval(kind: usize) -> usize;
        }
        const AT_HWCAP: usize = 16;
        const HWCAP_NEON: usize = 1 << 12;
        // SAFETY: getauxval takes just a numeric selector.
        unsafe { getauxval(AT_HWCAP) & HWCAP_NEON != 0 }
    })
}

#[cfg(feature = "libretro")]
// SAFETY: the caller checks the NEON capability before entering.
#[inline(always)]
pub unsafe fn pack<'a>(row: &'a [u32], dst: &'a mut [u8]) -> (&'a [u32], &'a mut [u8]) {
    let (src, rest) = row.as_chunks::<16>();
    let (out, tail) = dst.as_chunks_mut::<32>();
    for (pixels, packed) in src.iter().zip(out) {
        // SAFETY: read exactly 64 bytes into B,G,R,X vectors, then
        // interleave the two packed bytes of each of the 16 pixels.
        // VLD4 and VST2 here have no additional alignment requirement.
        unsafe {
            core::arch::asm!(
                ".fpu neon",
                "vld4.8 {{d0,d2,d4,d6}}, [{input}]!",
                "vld4.8 {{d1,d3,d5,d7}}, [{input}]",
                "vsri.8 q2, q1, #5",
                "vshl.i8 q1, q1, #3",
                "vsri.8 q1, q0, #3",
                "vst2.8 {{d2,d3,d4,d5}}, [{output}]",
                input = inout(reg) pixels.as_ptr() => _,
                output = in(reg) packed.as_mut_ptr(),
                out("d0") _, out("d1") _, out("d2") _, out("d3") _,
                out("d4") _, out("d5") _, out("d6") _, out("d7") _,
                options(nostack, preserves_flags),
            );
        }
    }
    (rest, tail)
}

/// Resolve one 8-bit VDP scanline in groups of eight pixels. Indices 0..31
/// are normal colours and index 64 selects the backdrop. The palette
/// entries all share the same high byte.
pub unsafe fn expand_sms(dst: &mut [u32; 256], indices: &[u8; 256], lut: &[u32; 256]) {
    let [b, g, r, _] = lut[64].to_le_bytes();
    let alpha = lut[0] >> 24;
    // SAFETY: the caller has checked NEON support. The initial four loads
    // read exactly 32 palette entries. Each of the 32 iterations reads
    // 8 indices and writes 8 pixels using byte-aligned operations.
    unsafe {
        core::arch::asm!(
            ".fpu neon",
            "vld4.8 {{d0,d2,d4,d6}}, [{pal}]!",
            "vld4.8 {{d1,d3,d5,d7}}, [{pal}]!",
            "vld4.8 {{d8,d10,d12,d14}}, [{pal}]!",
            "vld4.8 {{d9,d11,d13,d15}}, [{pal}]",
            // Regroup blue in d0..3, red in d4..7 and green in d8..11.
            "vswp d2, d8", "vswp d3, d9", "vswp d6, d12", "vswp d7, d13",
            "2:",
            "vld1.8 {{d15}}, [{idx}]!",
            "vdup.8 d12, {blue}",
            "vdup.8 d13, {green}",
            "vdup.8 d14, {red}",
            "vtbx.8 d12, {{d0-d3}}, d15",
            "vtbx.8 d13, {{d8-d11}}, d15",
            "vtbx.8 d14, {{d4-d7}}, d15",
            "vdup.8 d15, {alpha}",
            "vst4.8 {{d12-d15}}, [{out}]!",
            "subs {count}, {count}, #1",
            "bne 2b",
            pal = inout(reg) lut.as_ptr() => _,
            idx = inout(reg) indices.as_ptr() => _,
            out = inout(reg) dst.as_mut_ptr() => _,
            count = inout(reg) 32usize => _,
            blue = in(reg) u32::from(b),
            green = in(reg) u32::from(g),
            red = in(reg) u32::from(r),
            alpha = in(reg) alpha,
            out("d0") _, out("d1") _, out("d2") _, out("d3") _,
            out("d4") _, out("d5") _, out("d6") _, out("d7") _,
            out("d8") _, out("d9") _, out("d10") _, out("d11") _,
            out("d12") _, out("d13") _, out("d14") _, out("d15") _,
            options(nostack),
        );
    }
}

/// Resolve 16 Mega Drive pixels at once. The caller has checked that
/// the CPU supports NEON. Each byte has priority in bit 6, palette in
/// bits 4–5 and a colour nibble. Colour zero is transparent.
pub unsafe fn merge_md(tags: &mut [u8], a: &[u8; MAX_W], b: &[u8; MAX_W], s: &[u8; MAX_W]) {
    assert!(tags.len() <= MAX_W && tags.len().is_multiple_of(16));
    if tags.is_empty() {
        return;
    }
    // SAFETY: the length checks above cover all loads and stores. No
    // row is accessed past the end of either H32 or H40 display.
    unsafe {
        core::arch::asm!(
            ".fpu neon",
            "vmov.i8 q6, #15",
            "vmov.i8 q7, #64",
            "2:",
            "vld1.8 {{d0,d1}}, [{a}]!",
            "vld1.8 {{d2,d3}}, [{b}]!",
            "vld1.8 {{d4,d5}}, [{s}]!",
            "vtst.8 q3, q0, q6",
            "vtst.8 q4, q1, q6",
            "vtst.8 q5, q2, q6",
            "vand q0, q0, q3",
            "vand q1, q1, q4",
            "vand q2, q2, q5",
            // An opaque pixel wins against a lower or equal priority.
            "vand q3, q1, q7",
            "vcgt.u8 q3, q0, q3",
            "vbsl q3, q0, q1",
            "vand q4, q3, q7",
            "vcgt.u8 q4, q2, q4",
            "vbsl q4, q2, q3",
            "vbic q4, q4, q7",
            "vst1.8 {{d8,d9}}, [{dst}]!",
            "subs {count}, {count}, #1",
            "bne 2b",
            a = inout(reg) a.as_ptr() => _,
            b = inout(reg) b.as_ptr() => _,
            s = inout(reg) s.as_ptr() => _,
            dst = inout(reg) tags.as_mut_ptr() => _,
            count = inout(reg) (tags.len() / 16) => _,
            out("d0") _, out("d1") _, out("d2") _, out("d3") _,
            out("d4") _, out("d5") _, out("d6") _, out("d7") _,
            out("d8") _, out("d9") _, out("d10") _, out("d11") _,
            out("d12") _, out("d13") _, out("d14") _, out("d15") _,
            options(nostack),
        );
    }
}

/// All differences between the page and the snapshot are significant.
/// Unlike memcmp, we never need to find or order the first mismatch.
#[inline(always)]
pub unsafe fn different<const N: usize>(page: &[u8; N], old: &[u8; N]) -> bool {
    const {
        assert!(N != 0 && N.is_multiple_of(32));
    }
    let bits: u32;
    // SAFETY: the caller checked NEON support. The loads accept byte
    // alignment and read exactly N bytes from each array.
    unsafe {
        core::arch::asm!(
            ".fpu neon",
            "veor q4, q4, q4",
            "2:",
            "vld1.8 {{d0-d3}}, [{a}]!",
            "vld1.8 {{d4-d7}}, [{b}]!",
            "veor q0, q0, q2",
            "veor q1, q1, q3",
            "vorr q0, q0, q1",
            "vorr q4, q4, q0",
            "subs {count}, {count}, #1",
            "bne 2b",
            "vorr d0, d8, d9",
            "vpmax.u8 d0, d0, d0",
            "vmov.32 {bits}, d0[0]",
            a = inout(reg) page.as_ptr() => _,
            b = inout(reg) old.as_ptr() => _,
            count = inout(reg) (N / 32) => _,
            bits = lateout(reg) bits,
            out("d0") _, out("d1") _, out("d2") _, out("d3") _,
            out("d4") _, out("d5") _, out("d6") _, out("d7") _,
            out("d8") _, out("d9") _,
            options(nostack, readonly, pure),
        );
    }
    bits != 0
}
