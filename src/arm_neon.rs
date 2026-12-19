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
