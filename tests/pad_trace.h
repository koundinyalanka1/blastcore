/* Optional player-one recording for core_hash and core_bench. Read it
 * completely before stepping either core. One little-endian 16-bit
 * libretro joypad mask per frame and/or two signed 16-bit left-stick
 * coordinates (X then Y), starting at power-on. */
#ifndef BLASTCORE_PAD_TRACE_H
#define BLASTCORE_PAD_TRACE_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint16_t *input_trace(const char *key, size_t words) {
    const char *name = getenv(key);
    if (!name || !*name) return NULL;
    FILE *file = fopen(name, "rb");
    if (!file) { perror(name); exit(2); }
    uint16_t *keys = calloc(words, sizeof *keys);
    if (!keys) { perror("pad trace"); exit(2); }
    size_t i;
    for (i = 0; i < words; ++i) {
        int lo = fgetc(file), hi = fgetc(file);
        if (lo == EOF || hi == EOF) break;
        keys[i] = (uint16_t)(lo | (hi << 8));
    }
    if (i != words || fgetc(file) != EOF || ferror(file)) {
        fprintf(stderr, "%s: expected exactly %zu 16-bit words\n", name, words);
        exit(2);
    }
    fclose(file);
    return keys;
}
#endif
