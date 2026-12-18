/* Guest instruction count of a window of a qemu-user run, for
 * scripts/arm-count.sh. Reads the log of `qemu-aarch64` or `qemu-arm` run
 * with `-d in_asm,exec,nochain` on stdin: each `IN:` block lists a
 * translation block as disassembly or OBJD-T hex. With chaining off every
 * execution of a block prints a `Trace` line. Counting toggles each time a
 * block of the marker symbol (argv[1], default arm_count_mark) runs, so only
 * the instructions between two calls of the marker count.
 * Usage: tb_count [marker] [a64|a32]
 * A64 instructions are 4 bytes. With a32, a block runs as T32 when bit 23 of
 * the first bracketed field (the block's flags2 in QEMU 8 and 9) is set, and
 * its 16- and 32-bit instructions are told apart by their first halfword;
 * otherwise as A32, 4 bytes each.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SLOTS (1u << 22)
static uint64_t keys[SLOTS];
static uint32_t words[SLOTS]; /* A64/A32 instructions in the block */
static uint32_t thumbs[SLOTS]; /* T32 instructions in the block */

static uint32_t find(uint64_t pc) {
    uint32_t i = (uint32_t)((pc * 0x9E3779B97F4A7C15ull) >> 42) & (SLOTS - 1);
    while (keys[i] && keys[i] != pc + 1) i = (i + 1) & (SLOTS - 1);
    keys[i] = pc + 1;
    return i;
}

static int hexval(int c) { return c <= '9' ? c - '0' : (c | 0x20) - 'a' + 10; }

int main(int argc, char **argv) {
    const char *mark = argc > 1 ? argv[1] : "arm_count_mark";
    int a32 = argc > 2 && !strcmp(argv[2], "a32");
    size_t mlen = strlen(mark);
    static char line[1 << 16];
    uint64_t pc = 0;
    int in_block = 0, counting = 0, toggles = 0;
    uint32_t lines = 0, bytes = 0, thumb = 0, skip = 0, half = 0, have = 0;
    uint64_t total = 0, blocks = 0, unknown = 0;
    while (fgets(line, sizeof line, stdin)) {
        if (!strncmp(line, "Trace ", 6)) {
            char *b = strchr(line, '[');
            char *s = b ? strchr(b, '/') : NULL;
            if (!s) continue;
            size_t len = strlen(line);
            while (len && (line[len - 1] == '\n' || line[len - 1] == ' ')) line[--len] = 0;
            if (len > mlen && !strcmp(line + len - mlen, mark) && line[len - mlen - 1] == ' ') {
                counting = !counting;
                toggles++;
                continue;
            }
            if (!counting) continue;
            uint32_t i = find(strtoull(s + 1, NULL, 16));
            int t32 = a32 && (strtoull(b + 1, NULL, 16) >> 23 & 1);
            uint32_t n = t32 ? thumbs[i] : words[i];
            unknown += !n;
            total += n;
            blocks++;
        } else if (!strncmp(line, "IN:", 3)) {
            in_block = 1;
            pc = 0;
            lines = bytes = thumb = skip = have = 0;
        } else if (in_block && line[0] == '0' && line[1] == 'x') {
            /* With a disassembler (e.g. Debian's QEMU 10), each instruction
             * has its own address, including mixed-width Thumb instructions.
             * Without one, the block has a single address and OBJD-T bytes. */
            if (!lines) pc = strtoull(line, NULL, 16);
            lines++;
        } else if (in_block && !strncmp(line, "OBJD-T: ", 8)) {
            for (const char *p = line + 8; p[0] && p[1] && p[0] != '\n'; p += 2) {
                uint32_t byte = (uint32_t)(hexval(p[0]) << 4 | hexval(p[1]));
                bytes++;
                if (skip) { skip--; continue; }
                half |= byte << (8 * have);
                if (++have < 2) continue;
                /* 0b11101, 0b11110 and 0b11111 start a 32-bit T32 instruction. */
                if (half >> 11 >= 0x1d) skip = 2;
                thumb++;
                half = have = 0;
            }
        } else if (in_block && (line[0] == '\n' || !line[0])) {
            if (pc) {
                uint32_t i = find(pc);
                words[i] = bytes ? bytes / 4 : lines;
                thumbs[i] = bytes ? thumb : lines;
            }
            in_block = 0;
        }
    }
    printf("instructions %llu blocks %llu toggles %d unknown %llu\n",
           (unsigned long long)total, (unsigned long long)blocks, toggles,
           (unsigned long long)unknown);
    return toggles == 2 && !unknown ? 0 : 1;
}
