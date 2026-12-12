| Authored Mega Drive tone sweep (public domain). Build: scripts/build-roms.sh
| PSG channel 0, at full volume, steps through the tone periods in `periods`,
| then YM2612 channel 1 (algorithm 7, only operator 4 heard, MUL 3, block 7)
| through the F-numbers in `fnums`, 9.75 Hz each. Every tone is held for
| 106,000 turns of an 18-cycle loop (about 0.249 s); scripts/check-tones.sh
| measures them.
    .text
    .org 0
    .long 0x00FFFE00, start
    .rept 62
    .long idle
    .endr
    .org 0x100
    .ascii "SEGA GENESIS    "
    .ascii "(C)TEST 2026.DEC"
    .ascii "TONE SWEEP                                      "
    .ascii "TONE SWEEP                                      "
    .ascii "GM 00000000-00"
    .word 0
    .ascii "J               "
    .long 0, 0x1FFFF, 0xFF0000, 0xFFFFFF
    .ascii "            "
    .ascii "            "
    .ascii "                                        "
    .ascii "JUE             "
start:
    move.w #0x2700, %sr
    lea 0xC00011, %a0
    move.b #0xBF, (%a0)         | PSG channels 1-3 off
    move.b #0xDF, (%a0)
    move.b #0xFF, (%a0)
    lea periods(%pc), %a1
psg_next:
    move.w (%a1)+, %d0
    beq.w fm
    move.b %d0, %d1
    andi.b #0x0F, %d1
    ori.b #0x80, %d1
    move.b %d1, (%a0)           | channel 0's tone, low four bits
    lsr.w #4, %d0
    andi.b #0x3F, %d0
    move.b %d0, (%a0)           | high six bits
    move.b #0x90, (%a0)         | channel 0 at full volume
    move.l #106000, %d2
1:  subq.l #1, %d2
    bne.s 1b
    bra.s psg_next
fm:
    move.b #0x9F, (%a0)         | PSG off
    move.w #0x100, 0xA11100     | Z80 bus request
    move.w #0x100, 0xA11200     | Z80 and YM2612 out of reset
1:  btst #0, 0xA11100
    bne.s 1b
    lea 0xA04000, %a2
    lea ym_init(%pc), %a3
ym_next:
    move.b (%a3)+, %d0
    cmpi.b #0xFF, %d0
    beq.s fm_tones
    move.b %d0, (%a2)
    nop
    nop
    move.b (%a3)+, 1(%a2)
    nop
    nop
    bra.s ym_next
fm_tones:
    lea fnums(%pc), %a1
fm_next:
    move.w (%a1)+, %d0
    beq.s end
    move.b #0xA4, (%a2)
    nop
    nop
    move.w %d0, %d1
    lsr.w #8, %d1
    move.b %d1, 1(%a2)          | block and F-number high bits
    nop
    nop
    move.b #0xA0, (%a2)
    nop
    nop
    move.b %d0, 1(%a2)          | F-number low byte
    move.l #106000, %d2
1:  subq.l #1, %d2
    bne.s 1b
    bra.s fm_next
end:
    bra.s end
idle:
    rte
    .even
periods:
    .word 224, 112, 56, 40, 28, 24, 20, 18, 16, 14, 13, 12, 11, 10, 9, 8, 7, 0
fnums:                          | block 7 in bits 13-11, then the F-number
    .word 0x3833, 0x3867, 0x38CD, 0x391F, 0x399A, 0x39DE, 0x3A3E, 0x3A7C, 0x3ACE
    .word 0x3B34, 0x3B72, 0x3BBA, 0x3C16, 0x3C7C, 0x3CF7, 0x3D9B, 0x3E68, 0
ym_init:                        | register, value; 0xFF ends
    .byte 0x22, 0, 0x27, 0, 0x28, 0, 0x2B, 0                    | LFO, timers, key off, DAC off
    .byte 0x30, 1, 0x34, 1, 0x38, 1, 0x3C, 3                    | MUL (operator 4: 3)
    .byte 0x40, 0x7F, 0x44, 0x7F, 0x48, 0x7F, 0x4C, 0           | TL: only operator 4 heard
    .byte 0x50, 0x1F, 0x54, 0x1F, 0x58, 0x1F, 0x5C, 0x1F        | AR 31
    .byte 0x60, 0, 0x64, 0, 0x68, 0, 0x6C, 0, 0x70, 0, 0x74, 0, 0x78, 0, 0x7C, 0
    .byte 0x80, 0x0F, 0x84, 0x0F, 0x88, 0x0F, 0x8C, 0x0F        | SL 0, RR 15
    .byte 0x90, 0, 0x94, 0, 0x98, 0, 0x9C, 0                    | no SSG-EG
    .byte 0xB0, 7, 0xB4, 0xC0                                   | algorithm 7, both speakers
    .byte 0xA4, 0x38, 0xA0, 0x33, 0x28, 0xF0, 0xFF              | first tone, key on
