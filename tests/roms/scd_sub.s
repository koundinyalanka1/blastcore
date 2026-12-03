| Sub-CPU program for scd_boot (public domain), loaded at PRG-RAM $000000.
| Sets up the timer and level-2 interrupts, plays a PCM square wave, writes
| backup RAM and answers the main CPU through the comm registers and word RAM.
    .text
    .org 0
    .long 0x00080000, start
    .rept 23
    .long dummy
    .endr
    .long dummy, l2, l3, dummy, dummy, dummy, dummy
    .rept 32
    .long dummy
    .endr
    .org 0x100
start:
    move.w #0x2700, %sr
    move.b #0x0c, 0xFF8033
    move.b #29, 0xFF8031
    move.b #0xff, 0xFF0011
    move.b #0xc0, 0xFF000F
    move.b #0xff, 0xFF0001
    move.b #0xff, 0xFF0003
    move.b #0x00, 0xFF0005
    move.b #0x08, 0xFF0007
    move.b #0x00, 0xFF0009
    move.b #0x00, 0xFF000B
    move.b #0x00, 0xFF000D
    move.b #0x80, 0xFF000F
    lea 0xFF2001, %a0
    moveq #31, %d0
1:  move.b #0xf0, (%a0)
    addq.l #2, %a0
    dbra %d0, 1b
    moveq #31, %d0
2:  move.b #0x70, (%a0)
    addq.l #2, %a0
    dbra %d0, 2b
    move.b #0xff, (%a0)
    move.b #0xfe, 0xFF0011
    move.b #0x5a, 0xFE0001
    move.b #1, 0xFF800F
    move.w #0x2000, %sr
3:  tst.w l2count
    beq 3b
    move.w 0xFF8010, %d0
    addq.w #1, %d0
    move.w %d0, 0xFF8020
    move.w l2count, 0xFF8022
    move.b #2, 0xFF800F
4:  btst #0, 0xFF8003
    bne 4b
    move.w #0xcafe, 0x80000
    move.b #1, 0xFF8003
    move.b #3, 0xFF800F
5:  stop #0x2000
    bra 5b
l2: addq.w #1, l2count
    rte
l3: addq.w #1, l3count
    move.w l3count, 0xFF8024
dummy:
    rte
    .org 0x400
l2count: .word 0
l3count: .word 0
