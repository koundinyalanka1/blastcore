; Shared body of the authored Master System / Game Gear smoke ROMs (z80asm).
; RAM: $C000 frame IRQs, $C001 pad 1 (active high), $C003 pause NMIs,
; $C004 byte read from ROM bank 3, $C005 byte read back from cartridge RAM.
        di
        im 1
        ld sp, 0xdff0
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
        xor a                   ; CRAM address 0
        out (0xbf), a
        ld a, 0xc0
        out (0xbf), a
        ld hl, palette
        ld b, palette_end - palette
        ld c, 0xbe
        otir
        ld a, 0x20              ; VRAM $0020: tiles 1-3
        out (0xbf), a
        ld a, 0x40
        out (0xbf), a
        ld hl, tiles
        ld b, tiles_end - tiles
        otir
        xor a                   ; clear the name table at $3800
        out (0xbf), a
        ld a, 0x78
        out (0xbf), a
        ld de, 32 * 28 * 2
clear:  xor a
        out (0xbe), a
        dec de
        ld a, d
        or e
        jr nz, clear
        ld a, 0x10              ; row 4, column 8
        out (0xbf), a
        ld a, 0x79
        out (0xbf), a
        ld b, 8
red:    ld a, 1
        out (0xbe), a
        xor a
        out (0xbe), a
        djnz red
        ld b, 8
green:  ld a, 2
        out (0xbe), a
        xor a
        out (0xbe), a
        djnz green
        xor a                   ; sprite table at $3F00
        out (0xbf), a
        ld a, 0x7f
        out (0xbf), a
        ld a, 79
        out (0xbe), a
        ld a, 0xd0
        out (0xbe), a
        ld a, 0x80              ; X/N pairs at $3F80
        out (0xbf), a
        ld a, 0x7f
        out (0xbf), a
        ld a, 100
        out (0xbe), a
        ld a, 3
        out (0xbe), a
        ld a, 0x8e              ; PSG tone 0: period $0FE, full volume
        out (0x7f), a
        ld a, 0x0f
        out (0x7f), a
        ld a, 0x90
        out (0x7f), a
        ld a, 8                 ; cartridge RAM bank 0 at $8000
        ld (0xfffc), a
        ld a, 0x42
        ld (0x8000), a
        ld a, (0x8000)
        ld (0xc005), a
        xor a
        ld (0xfffc), a
        ld a, 3                 ; ROM bank 3 in slot 2
        ld (0xffff), a
        ld a, (0x8000)
        ld (0xc004), a
        ld a, 0xe0              ; display + frame interrupt
        out (0xbf), a
        ld a, 0x81
        out (0xbf), a
        ei
loop:   in a, (0xdc)
        cpl
        ld (0xc001), a
        halt
        jr loop

vdpregs:
        db 0x04, 0x80, 0x80, 0x81, 0xff, 0x82, 0xff, 0x83, 0xff, 0x84
        db 0xff, 0x85, 0xfb, 0x86, 0x00, 0x87, 0x00, 0x88, 0x00, 0x89, 0xff, 0x8a
vdpregs_end:
tiles:  db 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0
        db 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0
        db 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0
        db 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0
        db 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0
        db 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0, 0xff, 0, 0, 0
tiles_end:
