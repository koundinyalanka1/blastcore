; Authored YM2413 tone sweep for the Japanese Master System (public domain).
; Build with scripts/build-roms.sh. The carrier is a sustained sine with
; multiplier 3, block 7. The modulator has a zero attack rate and stays off.
        di
        ld sp, 0xdff0
        ld a, 1
        out (0xf2), a           ; FM enabled
        ld hl, patch
        ld c, 0
init:   ld a, c
        call write_reg
        inc c
        bit 3, c
        jr z, init
        ld b, 17
next:   ld a, 0x10              ; F-number low
        call write_reg
        ld a, 0x20              ; high bit, block 7 and key-on
        call write_reg
        ld de, 0x8000           ; hold for ~238 ms, like sms_tones.asm
hold:   dec de
        ld a, d
        or e
        jr nz, hold
        djnz next
end:    jr end

write_reg:
        out (0xf0), a
        ld a, (hl)
        inc hl
        out (0xf1), a
        push bc                 ; leave time for the OPLL data write
        pop bc
        ret

patch:  db 0x21, 0x23, 0x3f, 0, 0, 0xf0, 0, 0
tones:  db 14, 0x1e, 27, 0x1e, 55, 0x1e, 77, 0x1e, 110, 0x1e, 128, 0x1e
        db 154, 0x1e, 170, 0x1e, 192, 0x1e, 220, 0x1e, 236, 0x1e
        db 0, 0x1f, 24, 0x1f, 52, 0x1f, 85, 0x1f, 128, 0x1f, 183, 0x1f
        ds 0x7ff0 - $, 0xff
        db "TMR SEGA", 0, 0, 0, 0, 0, 0, 0, 0x3c
