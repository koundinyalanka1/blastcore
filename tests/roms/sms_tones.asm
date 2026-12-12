; Authored Master System tone sweep (32 KiB, public domain). Build:
; scripts/build-roms.sh. PSG channel 0, at full volume, steps through the
; tone periods in `periods`, each held for 32,768 turns of a 26-cycle loop
; (852,065 cycles, about 0.238 s); scripts/check-tones.sh measures them.
        di
        im 1
        ld sp, 0xdff0
        ld a, 0xbf              ; channels 1-3 off
        out (0x7f), a
        ld a, 0xdf
        out (0x7f), a
        ld a, 0xff
        out (0x7f), a
        ld hl, periods
next:   ld a, (hl)
        cp 0xff
end:    jr z, end
        out (0x7f), a           ; channel 0's tone, low four bits
        inc hl
        ld a, (hl)
        out (0x7f), a           ; high six bits
        inc hl
        ld a, 0x90              ; channel 0 at full volume
        out (0x7f), a
        ld de, 0x8000
hold:   dec de
        ld a, d
        or e
        jr nz, hold
        jr next
        ds 0x100 - $, 0xff
periods:                        ; 224, 112, 56, 40, 28, 24, 20, 18, 16
        db 0x80, 14, 0x80, 7, 0x88, 3, 0x88, 2, 0x8c, 1, 0x88, 1, 0x84, 1, 0x82, 1, 0x80, 1
                                ; 14, 13, 12, 11, 10, 9, 8, 7
        db 0x8e, 0, 0x8d, 0, 0x8c, 0, 0x8b, 0, 0x8a, 0, 0x89, 0, 0x88, 0, 0x87, 0
        db 0xff
        ds 0x7ff0 - $, 0xff
        db "TMR SEGA", 0, 0, 0, 0, 0, 0, 0, 0x4c
