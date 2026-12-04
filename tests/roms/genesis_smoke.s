| Authored Genesis smoke-test ROM (public domain). Build: scripts/build-roms.sh
| Draws a red/green tile pattern on plane A, a blue sprite, counts VBlanks in
| RAM $FF0000, mirrors pad 1 into $FF0002 and runs a Z80 loop that writes $5A.
    .text
    .org 0
    .long 0x00FFFE00, start
    .rept 22
    .long dummy
    .endr
    .long dummy, dummy, dummy, dummy, hint, dummy, vint, dummy
    .rept 32
    .long dummy
    .endr
    .org 0x100
    .ascii "SEGA GENESIS    "
    .ascii "(C)TEST 2026.DEC"
    .ascii "SMOKE TEST                                      "
    .ascii "SMOKE TEST                                      "
    .ascii "GM 00000000-00"
    .word 0
    .ascii "J6              "
    .long 0, 0x1FFFF, 0xFF0000, 0xFFFFFF
    .ascii "            "
    .ascii "            "
    .ascii "                                        "
    .ascii "JUE             "
start:
    move.w #0x2700, %sr
    lea 0xC00004, %a1
    lea 0xC00000, %a0
    lea regs(%pc), %a2
    moveq #18, %d0
1:  move.w (%a2)+, (%a1)
    dbra %d0, 1b
    | CRAM: color 0 black, 1 red, 2 green, 17 blue
    move.l #0xC0000000, (%a1)
    move.w #0x0000, (%a0)
    move.w #0x000E, (%a0)
    move.w #0x00E0, (%a0)
    move.l #0xC0220000, (%a1)
    move.w #0x0E00, (%a0)
    | Tile 1: solid color 1, tile 2: solid color 2 (VRAM $0020)
    move.l #0x40200000, (%a1)
    move.w #15, %d0
2:  move.l #0x11111111, (%a0)
    dbra %d0, 2b
    | Tile 2 is written via a 68k->VRAM DMA from ROM below.
    move.l #0x94009310, (%a1)      | length 16 words
    lea tile2(%pc), %a2
    move.l %a2, %d0
    lsr.l #1, %d0
    move.w #0x9500, %d1
    move.b %d0, %d1
    move.w %d1, (%a1)
    lsr.l #8, %d0
    move.w #0x9600, %d1
    move.b %d0, %d1
    move.w %d1, (%a1)
    lsr.l #8, %d0
    andi.w #0x7F, %d0
    ori.w #0x9700, %d0
    move.w %d0, (%a1)
    move.l #0x40400080, (%a1)      | VRAM $0040, DMA
    | Plane A ($C000): row 0 alternates tile 1/2
    move.l #0x40000003, (%a1)
    moveq #31, %d0
3:  move.w #1, (%a0)
    move.w #2, (%a0)
    dbra %d0, 3b
    | Sprite table $D800: sprite 0 at (128+16,128+64), 1x1, palette 1, tile 3
    move.l #0x40600000, (%a1)      | tile 3 = colour 1 of palette 1 (blue)
    move.w #15, %d0
4:  move.l #0x11111111, (%a0)
    dbra %d0, 4b
    move.l #0x58000003, (%a1)
    move.w #128+64, (%a0)
    move.w #0x0000, (%a0)
    move.w #0x2003, (%a0)
    move.w #128+16, (%a0)
    | Z80: request bus, release reset, copy program, start
    move.w #0x100, 0xA11100
    move.w #0x100, 0xA11200
5:  btst #0, 0xA11100
    bne.s 5b
    lea zprog(%pc), %a2
    lea 0xA00000, %a3
    moveq #zend-zprog-1, %d0
6:  move.b (%a2)+, (%a3)+
    dbra %d0, 6b
    move.w #0, 0xA11200
    move.w #0, 0xA11100
    move.w #0x100, 0xA11200
    | PSG channel 0 tone
    move.b #0x8E, 0xC00011
    move.b #0x0F, 0xC00011
    move.b #0x90, 0xC00011
    move.b #0x40, 0xA10009         | pad 1 TH as output
    move.w #0x8174, (%a1)          | display on, VINT on, DMA on, mode 5
    move.w #0x2000, %sr
main:
    move.b #0x40, 0xA10003
    nop
    nop
    move.b 0xA10003, %d0
    move.b #0x00, 0xA10003
    nop
    nop
    move.b 0xA10003, %d1
    move.b %d0, 0xFF0003
    move.b %d1, 0xFF0002
    stop #0x2000
    bra.s main
vint:
    addq.w #1, 0xFF0000
    rte
hint:
dummy:
    rte
regs:
    .word 0x8004, 0x8134, 0x8230, 0x832C, 0x8407, 0x856C, 0x8600, 0x8700
    .word 0x8800, 0x8900, 0x8AFF, 0x8B00, 0x8C81, 0x8D3F, 0x8E00, 0x8F02
    .word 0x9001, 0x9100, 0x9200
    .align 2
tile2:
    .rept 16
    .word 0x2222
    .endr
zprog:
    | ld a,$5A ; ld ($1000),a ; ld hl,$1001 ; loop: inc (hl) ; jr loop
    .byte 0x3E, 0x5A, 0x32, 0x00, 0x10, 0x21, 0x01, 0x10, 0x34, 0x18, 0xFD
zend:
    .align 2
    .org 0x2000
