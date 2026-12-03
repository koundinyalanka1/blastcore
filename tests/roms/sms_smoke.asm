; Authored Master System smoke ROM (64 KiB, Sega mapper, export region).
        include "sms_common.inc"
palette:
        db 0x00, 0x03, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        db 0x15, 0x30, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
palette_end:
        ds 0x7ff0 - $, 0xff
        db "TMR SEGA", 0, 0, 0, 0, 0, 0, 0, 0x4c
        ds 0xc000 - $, 0xff
        db 0xb3
        ds 0x3fff, 0xff
