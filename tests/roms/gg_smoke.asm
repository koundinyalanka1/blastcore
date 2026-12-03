; Authored Game Gear smoke ROM (64 KiB, Sega mapper, international region).
        include "sms_common.inc"
palette:
        dw 0x000, 0x00f, 0x0f0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        dw 0x555, 0xf00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
palette_end:
        ds 0x7ff0 - $, 0xff
        db "TMR SEGA", 0, 0, 0, 0, 0, 0, 0, 0x7c
        ds 0xc000 - $, 0xff
        db 0xb3
        ds 0x3fff, 0xff
