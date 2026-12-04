| Authored Sega Pico smoke-test ROM (public domain). Build: scripts/build-roms.sh
| Red backdrop; counts VBlanks in $FF0000 and copies the Pico registers each
| frame: $FF0002 version, $FF0003 buttons, $FF0004 pen X, $FF0006 pen Y,
| $FF0008 page, $FF0009 ADPCM status.
    .text
    .org 0
    .long 0x00FFFE00, start
    .rept 28
    .long dummy
    .endr
    .long vint, dummy
    .rept 32
    .long dummy
    .endr
    .org 0x100
    .ascii "SEGA PICO       "
    .ascii "(C)TEST 2026.DEC"
    .ascii "PICO SMOKE TEST                                 "
    .ascii "PICO SMOKE TEST                                 "
    .ascii "GM 00000000-00"
    .word 0
    .ascii "                "
    .long 0, 0x1FFFF, 0xFF0000, 0xFFFFFF
    .ascii "            "
    .ascii "            "
    .ascii "                                        "
    .ascii "JUE             "
start:
    move.w #0x2700, %sr
    lea 0xC00004, %a1
    lea 0xC00000, %a0
    move.w #0x8104, (%a1)
    move.w #0x8004, (%a1)
    move.w #0x8C81, (%a1)
    move.w #0x8F02, (%a1)
    move.w #0x8700, (%a1)
    move.l #0xC0000000, (%a1)
    move.w #0x000E, (%a0)
    move.w #0x8164, (%a1)
    lea 0x800000, %a2
    lea 0xFF0000, %a3
    clr.w (%a3)
    move.w #0x2000, %sr
loop:
    move.b 1(%a2), 2(%a3)
    move.b 3(%a2), 3(%a3)
    move.w 4(%a2), %d0
    lsl.w #8, %d0
    move.b 7(%a2), %d0
    move.w %d0, 4(%a3)
    move.b 9(%a2), %d0
    lsl.w #8, %d0
    move.b 11(%a2), %d0
    move.w %d0, 6(%a3)
    move.b 13(%a2), 8(%a3)
    move.b 0x12(%a2), 9(%a3)
    stop #0x2000
    bra loop
vint:
    addq.w #1, 0xFF0000
dummy:
    rte
    .org 0x2000
