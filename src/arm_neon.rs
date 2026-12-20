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

/// Add the two interpolated PSG impulse rows to 32 stereo samples.
/// The caller checks NEON support. The four scalar coefficients are
/// left A, left B, right A and right B, in that order.
#[unsafe(naked)]
pub unsafe extern "C" fn add_impulse(
    _dst: &mut [[i32; 2]; 32],
    _a: &[i32; 32],
    _b: &[i32; 32],
    _delta: &[i32; 4],
) {
    // AAPCS32 passes the four pointers in r0..r3. The 32-bit integer
    // multiply-adds wrap exactly like the scalar taps. Each group reads
    // four coefficients per row and updates four stereo pairs in place.
    // Only caller-saved registers are used. No extra alignment is needed.
    core::arch::naked_asm!(
        ".fpu neon",
        "vld1.32 {{d0,d1}}, [r3]",
        ".rept 8",
        "vld1.32 {{d2,d3}}, [r1]!",
        "vld1.32 {{d4,d5}}, [r2]!",
        "vld2.32 {{d16-d19}}, [r0]",
        "vmla.i32 q8, q1, d0[0]",
        "vmla.i32 q9, q1, d1[0]",
        "vmla.i32 q8, q2, d0[1]",
        "vmla.i32 q9, q2, d1[1]",
        "vst2.32 {{d16-d19}}, [r0]!",
        ".endr",
        "bx lr",
    );
}

/// Scalar ARMv7 palette lookup. Process eight byte indices at a
/// time, using two groups of four independent word loads. No NEON
/// capability is required.
#[inline(never)]
pub fn scalar_line(dst: &mut [u32; 256], indices: &[u8; 256], lut: &[u32; 256]) {
    // SAFETY: LDRB accepts any alignment and only produces indices
    // within the 256-word table. Both the palette and the output are
    // native u32 arrays. Every STMIA address is word-aligned, even
    // when the first pixel is not at an eight-byte boundary. Exactly
    // 32 groups of eight pixels are read and written.
    unsafe {
        core::arch::asm!(
            "2:",
            "ldrb r0, [{src}]",
            "ldrb r1, [{src}, #1]",
            "ldrb r2, [{src}, #2]",
            "ldrb r3, [{src}, #3]",
            "ldr r0, [{pal}, r0, lsl #2]",
            "ldr r1, [{pal}, r1, lsl #2]",
            "ldr r2, [{pal}, r2, lsl #2]",
            "ldr r3, [{pal}, r3, lsl #2]",
            "stmia {out}!, {{r0-r3}}",
            "ldrb r0, [{src}, #4]",
            "ldrb r1, [{src}, #5]",
            "ldrb r2, [{src}, #6]",
            "ldrb r3, [{src}, #7]",
            "ldr r0, [{pal}, r0, lsl #2]",
            "ldr r1, [{pal}, r1, lsl #2]",
            "ldr r2, [{pal}, r2, lsl #2]",
            "ldr r3, [{pal}, r3, lsl #2]",
            "stmia {out}!, {{r0-r3}}",
            "add {src}, {src}, #8",
            "subs {count}, {count}, #1",
            "bne 2b",
            src = inout(reg) indices.as_ptr() => _,
            out = inout(reg) dst.as_mut_ptr() => _,
            pal = in(reg) lut.as_ptr(),
            count = inout(reg) 32usize => _,
            out("r0") _, out("r1") _, out("r2") _, out("r3") _,
            options(nostack),
        );
    }
}

/// Mode 4 uses 32 normal colours and index 64 for the backdrop.
/// The caller has checked NEON support. All palette entries share
/// the same high byte.
pub unsafe fn expand_sms<const W: usize>(dst: &mut [u32; W], indices: &[u8; W], lut: &[u32; 256]) {
    const { assert!(W == 160 || W == 256) };
    // SAFETY: NEON is available. Both arrays hold W / 16 full groups.
    // The palette has the 32 colours and a separate backdrop entry.
    unsafe { mode4_line::<W>(dst.as_mut_ptr(), indices.as_ptr(), lut.as_ptr(), &lut[64]) }
}

// AAPCS32 passes all four pointers in r0..r3. Keep the extended NEON
// registers local to these leaf routines. LLVM reserves d16..d31 in
// the default D16 build. Both routines clobber only caller-saved
// registers, preserve d8..d15 and leave the stack untouched.
#[unsafe(naked)]
unsafe extern "C" fn mode4_line<const W: usize>(
    _dst: *mut u32,
    _idx: *const u8,
    _pal: *const u32,
    _bg: *const u32,
) {
    core::arch::naked_asm!(
        ".fpu neon",
        // Read 32 BGRX words. Group B in d16..19, R in d20..23,
        // G in d24..27. The fourth byte comes from the backdrop.
        "vld4.8 {{d16,d18,d20,d22}}, [r2]!",
        "vld4.8 {{d17,d19,d21,d23}}, [r2]!",
        "vld4.8 {{d24,d26,d28,d30}}, [r2]!",
        "vld4.8 {{d25,d27,d29,d31}}, [r2]",
        "vswp q9, q12",
        "vswp q11, q14",
        "mov r12, #{groups}",
        "2:",
        "vld1.8 {{d28,d29}}, [r1]!",
        // VTBX preserves the backdrop for out-of-range indices.
        "vld4.8 {{d0[],d2[],d4[],d6[]}}, [r3]",
        "vld4.8 {{d1[],d3[],d5[],d7[]}}, [r3]",
        "vtbx.8 d0, {{d16-d19}}, d28",
        "vtbx.8 d1, {{d16-d19}}, d29",
        "vtbx.8 d2, {{d24-d27}}, d28",
        "vtbx.8 d3, {{d24-d27}}, d29",
        "vtbx.8 d4, {{d20-d23}}, d28",
        "vtbx.8 d5, {{d20-d23}}, d29",
        "vst4.8 {{d0,d2,d4,d6}}, [r0]!",
        "vst4.8 {{d1,d3,d5,d7}}, [r0]!",
        "subs r12, r12, #1",
        "bne 2b",
        "bx lr",
        groups = const W / 16,
    );
}

/// The caller checks NEON and selects this only for TMS modes.
/// Tile and sprite entries share 16 colours. Zero and 64 both
/// select the backdrop.
pub unsafe fn expand_tms(dst: &mut [u32; 256], indices: &[u8; 256], lut: &[u32; 256]) {
    debug_assert!(
        indices
            .iter()
            .all(|&i| lut[i as usize] == lut[(i & 15) as usize])
    );
    // SAFETY: NEON is available. The routine reads 16 palette words
    // and processes 16 groups of 16 pixels with byte-aligned loads.
    unsafe { tms_line(dst.as_mut_ptr(), indices.as_ptr(), lut.as_ptr()) }
}

#[unsafe(naked)]
unsafe extern "C" fn tms_line(_dst: *mut u32, _idx: *const u8, _pal: *const u32) {
    core::arch::naked_asm!(
        ".fpu neon",
        "vld4.8 {{d16,d18,d20,d22}}, [r2]!",
        "vld4.8 {{d17,d19,d21,d23}}, [r2]",
        "vmov q3, q11",
        "vmov.i8 q12, #15",
        "mov r3, #16",
        "2:",
        "vld1.8 {{d26,d27}}, [r1]!",
        "vand q13, q13, q12",
        "vtbl.8 d0, {{d16-d17}}, d26",
        "vtbl.8 d1, {{d16-d17}}, d27",
        "vtbl.8 d2, {{d18-d19}}, d26",
        "vtbl.8 d3, {{d18-d19}}, d27",
        "vtbl.8 d4, {{d20-d21}}, d26",
        "vtbl.8 d5, {{d20-d21}}, d27",
        "vst4.8 {{d0,d2,d4,d6}}, [r0]!",
        "vst4.8 {{d1,d3,d5,d7}}, [r0]!",
        "subs r3, r3, #1",
        "bne 2b",
        "bx lr",
    );
}

/// Resolve 16 Mega Drive pixels at once. The caller has checked that
/// the CPU supports NEON. Each byte has priority in bit 6, palette in
/// bits 4–5 and a colour nibble. Colour zero is transparent.
#[inline(always)]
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
            count = inout(reg) (tags.len()/16) => _,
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
            count=inout(reg) (N/32) => _,
            bits=lateout(reg) bits,
            out("d0") _,out("d1") _,out("d2") _,out("d3") _,
            out("d4") _,out("d5") _,out("d6") _,out("d7") _,
            out("d8") _,out("d9") _,
            options(nostack,readonly,pure),
        );
    }
    bits != 0
}
