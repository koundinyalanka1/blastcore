| Authored Sega CD boot ROM (public domain), used in place of a BIOS.
| Loads scd_sub into PRG-RAM, releases the sub-CPU, raises IFL2, passes word
| RAM over with DMNA and records the results: $FF0000 VBlanks, $FF0010 word
| RAM, $FF0012 COMSTAT0, $FF0014 COMSTAT1, $FF0016 timer IRQs, $FF0018 mode.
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
    .ascii "SEGA MEGA DRIVE "
    .ascii "(C)TEST 2026.DEC"
    .ascii "SCD BOOT TEST                                   "
    .ascii "SCD BOOT TEST                                   "
    .ascii "BR 00000000-00"
    .word 0
    .ascii "J               "
    .long 0, 0x1FFFF, 0xFF0000, 0xFFFFFF
    .ascii "            "
    .ascii "            "
    .ascii "                                        "
    .ascii "U               "
start:
    move.w #0x2700, %sr
    lea 0xC00004, %a1
    lea 0xC00000, %a0
    move.w #0x8104, (%a1)
    move.w #0x8004, (%a1)
    move.w #0x8700, (%a1)
    move.w #0x8F02, (%a1)
    move.l #0xC0000000, (%a1)
    move.w #0x0E00, (%a0)
    move.w #0x8164, (%a1)
    lea 0xA12000, %a4
    move.b #0x02, 1(%a4)
    move.b #0x00, 2(%a4)
    move.b #0x00, 3(%a4)
    lea sub(%pc), %a2
    lea 0x020000, %a3
    move.w #(subend - sub) / 2 - 1, %d0
1:  move.w (%a2)+, (%a3)+
    dbra %d0, 1b
    move.l 0x020004, 0xFF0020
    move.w #0x1234, 0x10(%a4)
    move.b #0x01, 1(%a4)
2:  cmpi.b #1, 0x0F(%a4)
    bne 2b
    move.b #1, (%a4)
3:  cmpi.b #2, 0x0F(%a4)
    bne 3b
    move.b #0x02, 3(%a4)
4:  cmpi.b #3, 0x0F(%a4)
    bne 4b
    move.w 0x200000, 0xFF0010
    move.w 0x20(%a4), 0xFF0012
    move.w 0x22(%a4), 0xFF0014
    move.b 3(%a4), 0xFF0018
    move.w #0x2000, %sr
5:  move.w 0x24(%a4), 0xFF0016
    stop #0x2000
    bra 5b
vint:
    addq.w #1, 0xFF0000
dummy:
    rte
    .align 2
sub:
    .incbin "scd_sub.bin"
subend:
    .org 0x2000
