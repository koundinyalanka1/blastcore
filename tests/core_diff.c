/* Differential check: run one ROM in two libretro cores (ours and a locally
 * built Genesis Plus GX) and compare every frame (3-bit-per-channel colour) and
 * the 64 KiB work RAM. Usage: core_diff ours.so ref.so rom.bin frames
 * Optional environment: INPUT="first-last:id;..." holds RetroPad button `id`
 * (3 = Start, 8 = A, 0 = B, 4-7 = directions) on port 1 for those frames;
 * DUMP="n,n,..." writes DUMP_DIR/{ours,ref}_n.ppm for those frames.
 */
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct game_info { const char *path; const void *data; size_t size; const char *meta; };
typedef bool (*env_t)(unsigned, void *);
struct core {
    void *lib;
    void (*set_env)(env_t), (*set_video)(void *), (*set_audio)(void *), (*set_batch)(void *);
    void (*set_poll)(void *), (*set_input)(void *), (*init)(void), (*run)(void), (*deinit)(void);
    bool (*load)(const struct game_info *);
    void *(*mem)(unsigned);
    size_t (*memsize)(unsigned);
    int format;
    unsigned w, h;
    uint8_t px[320 * 240];
};
static struct core cores[2];
static struct core *cur;
static const char *sysdir = "target";

static bool env(unsigned cmd, void *data) {
    switch (cmd) {
    case 10: cur->format = *(int *)data; return true;
    case 9: case 31: *(const char **)data = sysdir; return true;
    case 27: return false;
    default: return false;
    }
}
static void video(const void *data, unsigned w, unsigned h, size_t pitch) {
    if (!data) return;
    cur->w = w; cur->h = h;
    for (unsigned y = 0; y < h && y < 240; ++y)
        for (unsigned x = 0; x < w && x < 320; ++x) {
            const uint8_t *row = (const uint8_t *)data + y * pitch;
            unsigned r, g, b;
            if (cur->format == 1) {
                uint32_t p; memcpy(&p, row + x * 4, 4);
                r = (p >> 21) & 7; g = (p >> 13) & 7; b = (p >> 5) & 7;
            } else {
                uint16_t p; memcpy(&p, row + x * 2, 2);
                if (cur->format == 2) { r = p >> 13; g = (p >> 8) & 7; b = (p >> 2) & 7; }
                else { r = (p >> 12) & 7; g = (p >> 7) & 7; b = (p >> 2) & 7; }
            }
            cur->px[y * 320 + x] = (uint8_t)(r | g << 3 | b << 6 >> 0) ;
        }
}
static void sample(int16_t l, int16_t r) { (void)l; (void)r; }
static size_t batch(const int16_t *d, size_t n) { (void)d; return n; }
static void poll(void) {}
static unsigned frame_no;
static int16_t input(unsigned port, unsigned device, unsigned index, unsigned id) {
    (void)device; (void)index;
    const char *s = getenv("INPUT");
    if (port || !s) return 0;
    unsigned a, b, i;
    int n;
    while (sscanf(s, "%u-%u:%u%n", &a, &b, &i, &n) == 3) {
        if (i == id && frame_no >= a && frame_no <= b) return 1;
        s += n;
        if (*s == ';') ++s;
    }
    return 0;
}
static bool wanted(unsigned n) {
    const char *s = getenv("DUMP");
    while (s && *s) {
        if ((unsigned)strtoul(s, (char **)&s, 10) == n) return true;
        if (*s == ',') ++s;
    }
    return false;
}
static void dump(const struct core *c, const char *who, unsigned n) {
    char path[512];
    snprintf(path, sizeof path, "%s/%s_%u.ppm", getenv("DUMP_DIR") ? getenv("DUMP_DIR") : ".", who, n);
    FILE *f = fopen(path, "wb");
    if (!f) return;
    fprintf(f, "P6 %u %u 255\n", c->w, c->h);
    for (unsigned y = 0; y < c->h && y < 240; ++y)
        for (unsigned x = 0; x < c->w && x < 320; ++x) {
            uint8_t p = c->px[y * 320 + x];
            uint8_t rgb[3] = {(uint8_t)((p & 7) * 36), (uint8_t)((p >> 3 & 7) * 36), (uint8_t)((p >> 6 & 7) * 36)};
            fwrite(rgb, 1, 3, f);
        }
    fclose(f);
}

static void open_core(struct core *c, const char *path) {
    c->lib = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!c->lib) { fprintf(stderr, "%s\n", dlerror()); exit(2); }
#define S(f, n) do { void *s = dlsym(c->lib, n); if (!s) { fprintf(stderr, "missing %s\n", n); exit(2); } memcpy(&c->f, &s, sizeof s); } while (0)
    S(set_env, "retro_set_environment"); S(set_video, "retro_set_video_refresh");
    S(set_audio, "retro_set_audio_sample"); S(set_batch, "retro_set_audio_sample_batch");
    S(set_poll, "retro_set_input_poll"); S(set_input, "retro_set_input_state");
    S(init, "retro_init"); S(run, "retro_run"); S(deinit, "retro_deinit");
    S(load, "retro_load_game"); S(mem, "retro_get_memory_data"); S(memsize, "retro_get_memory_size");
    cur = c;
    c->set_env(env); c->set_video((void *)video); c->set_audio((void *)sample);
    c->set_batch((void *)batch); c->set_poll((void *)poll); c->set_input((void *)input);
    c->init();
}

int main(int argc, char **argv) {
    if (argc != 5) { fprintf(stderr, "usage: %s ours.so ref.so rom frames\n", argv[0]); return 2; }
    FILE *f = fopen(argv[3], "rb");
    if (!f) return 2;
    static uint8_t rom[0xa00000];
    size_t len = fread(rom, 1, sizeof rom, f);
    fclose(f);
    unsigned frames = (unsigned)atoi(argv[4]), bad_frames = 0, bad_ram = 0;
    struct game_info g = { argv[3], rom, len, NULL };
    for (int i = 0; i < 2; ++i) {
        open_core(&cores[i], argv[1 + i]);
        cur = &cores[i];
        if (!cores[i].load(&g)) { fprintf(stderr, "load failed in %s\n", argv[1 + i]); return 2; }
    }
    for (unsigned n = 1; n <= frames; ++n) {
        frame_no = n;
        for (int i = 0; i < 2; ++i) { cur = &cores[i]; memset(cur->px, 0, sizeof cur->px); cur->run(); }
        struct core *a = &cores[0], *b = &cores[1];
        if (wanted(n)) { dump(a, "ours", n); dump(b, "ref", n); }
        unsigned diff = 0, first = 0;
        if (a->w != b->w || a->h != b->h) diff = 1;
        else for (unsigned i = 0; i < 320 * 240; ++i) if (a->px[i] != b->px[i]) { if (!diff) first = i; ++diff; }
        if (diff) {
            if (bad_frames++ < 5)
                fprintf(stderr, "frame %u: %ux%u vs %ux%u, %u pixels differ (first at %u,%u)\n",
                        n, a->w, a->h, b->w, b->h, diff, first % 320, first / 320);
        }
        uint8_t *ra = a->mem(2), *rb = b->mem(2);
        size_t ram = a->memsize(2) < b->memsize(2) ? a->memsize(2) : b->memsize(2);
        if (ra && rb && memcmp(ra, rb, ram)) {
            if (bad_ram++ < 5) {
                unsigned i = 0, count = 0, last = 0; while (ra[i] == rb[i]) ++i;
                for (size_t k = 0; k < ram; ++k) if (ra[k] != rb[k]) { ++count; last = (unsigned)k; }
                fprintf(stderr, "frame %u: RAM differs at RA $%04X (%02X vs %02X), %u bytes up to $%04X\n",
                        n, i, ra[i], rb[i], count, last);
            }
        }
    }
    printf("%s: %u frames, %u differing frames, %u differing RAM snapshots\n",
           argv[3], frames, bad_frames, bad_ram);
    return bad_frames || bad_ram;
}
