; Authored SG-1000 smoke ROM (32 KiB, no mapper): TMS9918 Graphics I tiles,
; one sprite, PSG tone and a frame-interrupt counter.
; RAM: $C000 frame IRQs, $C001 pad 1 (active high), $C003 pause NMIs.
        di
        im 1
        ld sp, 0xc3f0
        jp main
        ds 0x38 - $, 0
        push af
        in a, (0xbf)
        ld a, (0xc000)
        inc a
        ld (0xc000), a
        pop af
        ei
        reti
        ds 0x66 - $, 0
        push af
        ld a, (0xc003)
        inc a
        ld (0xc003), a
        pop af
        retn

main:   ld hl, vdpregs
        ld b, vdpregs_end - vdpregs
        ld c, 0xbf
        otir
        ld hl, 0x0008           ; pattern 1: solid
        call fill8
        ld hl, 0x0040           ; pattern 8: solid
        call fill8
        ld hl, 0x1800           ; sprite pattern 0: solid
        call fill8
        ld hl, 0x2000           ; colours: patterns 0-7 red on black, 8-15 green
        call setaddr
        ld a, 0x61
        out (0xbe), a
        ld a, 0x21
        out (0xbe), a
        ld hl, 0x3800           ; clear the name table
        call setaddr
        ld de, 768
clear:  xor a
        out (0xbe), a
        dec de
        ld a, d
        or e
        jr nz, clear
        ld hl, 0x3888           ; row 4, column 8
        call setaddr
        ld b, 8
red:    ld a, 1
        out (0xbe), a
        djnz red
        ld b, 8
green:  ld a, 8
        out (0xbe), a
        djnz green
        ld hl, 0x3b00           ; sprite 0 at (100, 80), white
        call setaddr
        ld hl, sprite
        ld b, 5
        ld c, 0xbe
        otir
        ld a, 0x8e              ; PSG tone 0: period $0FE, full volume
        out (0x7f), a
        ld a, 0x0f
        out (0x7f), a
        ld a, 0x90
        out (0x7f), a
        ld a, 0xe0              ; 16K, display, frame interrupt
        out (0xbf), a
        ld a, 0x81
        out (0xbf), a
        ei
loop:   in a, (0xdc)
        cpl
        ld (0xc001), a
        halt
        jr loop

setaddr:
        ld a, l
        out (0xbf), a
        ld a, h
        or 0x40
        out (0xbf), a
        ret
fill8:  call setaddr
        ld b, 8
        ld a, 0xff
f8:     out (0xbe), a
        djnz f8
        ret

vdpregs:
        db 0x00, 0x80, 0x80, 0x81, 0x0e, 0x82, 0x80, 0x83, 0x00, 0x84
        db 0x76, 0x85, 0x03, 0x86, 0x04, 0x87
vdpregs_end:
sprite: db 79, 100, 0, 15, 0xd0
        ds 0x8000 - $, 0xff
