/* Exact per-frame fingerprint of a libretro core, for showing that a change
 * (a speed-up, a refactor) leaves every output bit identical: two builds of
 * the core must print identical files (scripts/check-exact.sh compares them).
 * Usage: core_hash core.so rom frames
 *        core_hash --write-pad rom frames > script.pad
 * The second form exports the scripted inputs without loading a core.
 *
 * Each frame prints one line "frame video audio memory": FNV-1a hashes of the
 * exact bytes of the picture (with its size and pitch-free rows; a skipped
 * frame hashes as "skip"), of every audio sample, and of the memory the core
 * exposes after the frame (SAVE_RAM, SYSTEM_RAM and VIDEO_RAM).
 *
 * Input is tests/core_diff.c's controller script, so a run covers the same
 * menus and play: CONTROLS=auto|md|sms|gg|off and SEED as there, and a core
 * that asks for a light gun on port 1 gets core_diff's trigger and sweeping
 * aim. A pointer on port 1 touches the same aim while button 1 (B) is held.
 * OPTS="key=value;..." answers those core options (others get the default).
 * PAD_TRACE=file overrides the joypad script with one little-endian u16 per frame.
 * AXIS_TRACE=file supplies signed little-endian left-stick X,Y per frame.
 * BITMASKS=1 advertises the libretro joypad mask query to the core.
 * STATE_EVERY=n saves and reloads a state after every n-th frame, and
 * REWIND=a,b saves after frame a and loads that state after frame b, as a
 * frontend's rewind or a netplay rollback does. SKIP=k turns video off
 * (GET_AUDIO_VIDEO_ENABLE, as frameskip does) on every frame but each k-th.
 * FMT=xrgb8888|rgb565|0rgb1555 accepts only the specified output.
 * With FMT=xrgb8888, HASH_AS=rgb565|0rgb1555 converts each pixel here
 * before hashing to check the core's native 16-bit output independently.
 * HASH_STATE=1 adds the whole serialized state to each frame's memory hash.
 * Exit status 1 if the ROM does not load or a state call fails.
 */
#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include "pad_trace.h"

static const uint16_t *stick;
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

struct game_info { const char *path; const void *data; size_t size; const char *meta; };

enum { RGB1555 = 0, XRGB8888 = 1, RGB565 = 2 };
static int format = RGB1555; /* libretro default if all requests are refused */
static int requested = -1, hash_as = -1;
static uint64_t video_hash, audio_hash;
static unsigned skip_every, frame_now;

static uint64_t fnv1a(uint64_t h, const void *p, size_t n) {
    const uint8_t *b = p;
    while (n--) { h ^= *b++; h *= 1099511628211ULL; }
    return h;
}

/* Core options from OPTS, and core_diff's light gun choice. */
static bool option(const char *key, const char **value) {
    size_t n = strlen(key);
    static char buf[256];
    for (const char *e = getenv("OPTS"); e && *e;) {
        const char *semi = strchr(e, ';');
        size_t len = semi ? (size_t)(semi - e) : strlen(e);
        const char *eq = memchr(e, '=', len);
        if (eq && (size_t)(eq - e) == n && !strncmp(e, key, n)) {
            snprintf(buf, sizeof buf, "%.*s", (int)(len - n - 1), eq + 1);
            *value = buf;
            return true;
        }
        e = semi ? semi + 1 : NULL;
    }
    bool gun = n >= 10 && !strcmp(key + n - 10, "_gun_input");
    *value = gun ? "lightgun" : NULL;
    return gun;
}
static bool env(unsigned cmd, void *data) {
    switch (cmd) {
    case 51 | 0x10000: return getenv("BITMASKS") && !strcmp(getenv("BITMASKS"), "1");
    case 15: { /* GET_VARIABLE */
        struct { const char *key, *value; } *v = data;
        return option(v->key, &v->value);
    }
    case 10: { /* SET_PIXEL_FORMAT */
        int offered = *(int *)data;
        if (offered < RGB1555 || offered > RGB565) return false;
        if (requested != -1 && offered != requested) return false;
        format = offered;
        return true;
    }
    case 9: case 31: *(const char **)data = "."; return true; /* system and save directories */
    case 47 | 0x10000: /* GET_AUDIO_VIDEO_ENABLE: audio and video, or audio only */
        if (!skip_every) return false;
        *(int *)data = frame_now % skip_every ? 2 : 3;
        return true;
    default: return false;
    }
}
static void video(const void *data, unsigned w, unsigned h, size_t pitch) {
    if (!data) { video_hash = fnv1a(video_hash, "skip", 4); return; }
    size_t bpp = format == XRGB8888 ? 4 : 2;
    if (!w || !h || w > pitch / bpp || pitch > SIZE_MAX / h ||
        (hash_as != -1 && format != XRGB8888)) {
        fprintf(stderr, "invalid picture %ux%u pitch=%zu format=%d\n", w, h, pitch, format);
        exit(1);
    }
    video_hash = fnv1a(video_hash, &w, sizeof w);
    video_hash = fnv1a(video_hash, &h, sizeof h);
    for (unsigned y = 0; y < h; ++y) {
        const uint8_t *row = (const uint8_t *)data + y * pitch;
        if (hash_as == -1) {
            video_hash = fnv1a(video_hash, row, w * bpp);
            continue;
        }
        for (unsigned x = 0; x < w; ++x) {
            uint32_t p;
            memcpy(&p, row + x * sizeof p, sizeof p);
            unsigned r = (p >> 16) & 255, g = (p >> 8) & 255, b = p & 255;
            uint16_t v = hash_as == RGB565
                ? ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
                : ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
            video_hash = fnv1a(video_hash, &v, sizeof v);
        }
    }
}
static void sample(int16_t l, int16_t r) { int16_t s[2] = {l, r}; audio_hash = fnv1a(audio_hash, s, sizeof s); }
static size_t batch(const int16_t *d, size_t n) { audio_hash = fnv1a(audio_hash, d, n * 4); return n; }

/* ---- controls: tests/core_diff.c's script, unchanged ---- */
enum { PB = 0, PY = 1, PSTART = 3, PUP = 4, PDOWN = 5, PLEFT = 6, PRIGHT = 7, PA = 8, PX = 9, PL = 10, PR = 11 };
#define BIT(id) (1u << (id))
enum { SYS_MD, SYS_SMS, SYS_GG, SYS_OFF };
static int controls = SYS_OFF;
static uint64_t seed = 1;
static unsigned pad_now;

static uint64_t mix64(uint64_t x) {
    x += 0x9e3779b97f4a7c15ull;
    x = (x ^ x >> 30) * 0xbf58476d1ce4e5b9ull;
    x = (x ^ x >> 27) * 0x94d049bb133111ebull;
    return x ^ x >> 31;
}
static unsigned script(int sys, unsigned n) {
    static const unsigned menu[3][6] = {
        {BIT(PSTART), BIT(PSTART), BIT(PA), BIT(PSTART), BIT(PB), BIT(PY)},
        {BIT(PB), BIT(PB), BIT(PA), BIT(PB), BIT(PA), BIT(PB)},
        {BIT(PSTART), BIT(PSTART), BIT(PB), BIT(PSTART), BIT(PA), BIT(PB)},
    };
    static const unsigned dirs[16] = {
        BIT(PRIGHT), BIT(PRIGHT), BIT(PRIGHT), BIT(PRIGHT), BIT(PRIGHT), BIT(PRIGHT),
        BIT(PLEFT), BIT(PLEFT), BIT(PUP), BIT(PDOWN), 0, 0,
        BIT(PRIGHT) | BIT(PUP), BIT(PRIGHT) | BIT(PDOWN), BIT(PLEFT) | BIT(PUP), BIT(PLEFT) | BIT(PDOWN),
    };
    static const unsigned actions[3][3] = {{BIT(PB), BIT(PA), BIT(PY)}, {BIT(PB), BIT(PA), BIT(PB)}, {BIT(PB), BIT(PA), BIT(PB)}};
    static const unsigned extras[3] = {BIT(PL), BIT(PX), BIT(PR)};
    if (sys == SYS_OFF || n < 240) return 0;
    if (n < 2400) return n % 60 < 6 ? menu[sys][n / 60 % 6] : 0;
    unsigned p = n - 2400, q = p % 1800;
    if (q < 6 || (q >= 60 && q < 66)) return BIT(PSTART);
    if (q < 90) return 0;
    uint64_t r = mix64(seed * 0x100000001b3ull ^ p / 48);
    unsigned bits = dirs[r & 15];
    unsigned period = 12 + (unsigned)(r >> 4 & 31), hold = 2 + (unsigned)(r >> 9 & 15);
    if (hold > period / 2) hold = period / 2;
    if (p % period < hold) bits |= actions[sys][r >> 13 & 1 ? 1 : 0];
    if ((r >> 14 & 3) == 0 && p % 12 < 4) bits |= actions[sys][2];
    if (sys == SYS_MD && (r >> 16 & 7) == 0 && p % 24 < 4) bits |= extras[(r >> 19 & 3) % 3];
    return bits;
}
static void poll(void) {}
static int16_t aim(unsigned n, unsigned period) {
    unsigned t = n % period * 2;
    if (t >= period) t = 2 * period - t;
    return (int16_t)((long)t * 0xfffe / period - 0x7fff);
}
static int16_t input(unsigned port, unsigned device, unsigned index, unsigned id) {
    if (port) return 0;
    switch (device & 0xff) {
    case 1: /* RETRO_DEVICE_JOYPAD */
        if (id == 256) return (int16_t)pad_now; /* RETRO_DEVICE_ID_JOYPAD_MASK */
        return id < 16 && (pad_now >> id & 1);
    case 5: /* RETRO_DEVICE_ANALOG, left stick */
        return stick && !index && id < 2 ? (int16_t)stick[id] : 0;
    case 4: /* RETRO_DEVICE_LIGHTGUN */
        switch (id) {
        case 2: return pad_now >> PB & 1;
        case 3: return pad_now >> PA & 1;
        case 6: return pad_now >> PSTART & 1;
        case 13: return aim(frame_now, 240);
        case 14: return aim(frame_now, 180);
        default: return 0;
        }
    case 6: /* RETRO_DEVICE_POINTER */
        switch (id) {
        case 0: return aim(frame_now, 240);
        case 1: return aim(frame_now, 180);
        case 2: return pad_now >> PB & 1;
        default: return 0;
        }
    default: return 0;
    }
}

static int pixel_format(const char *name) {
    if (!name || !*name) return -1;
    if (!strcmp(name, "xrgb8888")) return XRGB8888;
    if (!strcmp(name, "rgb565")) return RGB565;
    if (!strcmp(name, "0rgb1555")) return RGB1555;
    fprintf(stderr, "unknown pixel format: %s\n", name);
    exit(2);
}

int main(int argc, char **argv) {
    if (argc != 4) { fprintf(stderr, "usage: %s core.so|--write-pad rom frames\n", argv[0]); return 2; }
    requested = pixel_format(getenv("FMT"));
    hash_as = pixel_format(getenv("HASH_AS"));
    if (hash_as != -1 && (requested != XRGB8888 || hash_as == XRGB8888)) {
        fprintf(stderr, "HASH_AS needs FMT=xrgb8888 and a 16-bit destination\n");
        return 2;
    }
    char *end;
    errno = 0;
    unsigned long count = strtoul(argv[3], &end, 10);
    if (errno || !count || count > INT_MAX || *end || argv[3][0] == '-') {
        fprintf(stderr, "invalid frame count\n");
        return 2;
    }
    unsigned frames = (unsigned)count;
    const char *ext = strrchr(argv[2], '.');
    bool ms = ext && (!strcasecmp(ext, ".sms") || !strcasecmp(ext, ".gg") || !strcasecmp(ext, ".sg") || !strcasecmp(ext, ".sc"));
    const char *ctl = getenv("CONTROLS");
    if (!ctl || !strcmp(ctl, "auto")) controls = !ms ? SYS_MD : !strcasecmp(ext, ".gg") ? SYS_GG : SYS_SMS;
    else controls = !strcmp(ctl, "md") ? SYS_MD : !strcmp(ctl, "sms") ? SYS_SMS : !strcmp(ctl, "gg") ? SYS_GG : SYS_OFF;
    if (getenv("SEED")) seed = strtoull(getenv("SEED"), NULL, 0);
    if (!strcmp(argv[1], "--write-pad")) {
        for (unsigned n = 1; n <= frames; ++n) {
            unsigned mask = script(controls, n);
            if (putchar(mask & 255) == EOF || putchar(mask >> 8) == EOF) return 2;
        }
        return fflush(stdout) == 0 ? 0 : 2;
    }
    uint16_t *trace = input_trace("PAD_TRACE", frames);
    uint16_t *axes = input_trace("AXIS_TRACE", 2u * frames);
    if (getenv("SKIP")) skip_every = (unsigned)atoi(getenv("SKIP"));
    bool hash_state = getenv("HASH_STATE") && atoi(getenv("HASH_STATE"));

    void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 2; }
    void (*set_env)(bool (*)(unsigned, void *)), (*set_video)(void *), (*set_audio)(void *);
    void (*set_batch)(void *), (*set_poll)(void *), (*set_input)(void *), (*init)(void), (*run)(void);
    bool (*load)(const struct game_info *);
    void *(*mem)(unsigned);
    size_t (*memsize)(unsigned), (*state_size)(void);
    bool (*save)(void *, size_t), (*restore)(const void *, size_t);
#define S(v, n) do { void *s = dlsym(lib, n); if (!s) { fprintf(stderr, "missing %s\n", n); return 2; } memcpy(&v, &s, sizeof s); } while (0)
    S(set_env, "retro_set_environment"); S(set_video, "retro_set_video_refresh");
    S(set_audio, "retro_set_audio_sample"); S(set_batch, "retro_set_audio_sample_batch");
    S(set_poll, "retro_set_input_poll"); S(set_input, "retro_set_input_state");
    S(init, "retro_init"); S(load, "retro_load_game"); S(run, "retro_run");
    S(mem, "retro_get_memory_data"); S(memsize, "retro_get_memory_size");
    S(state_size, "retro_serialize_size"); S(save, "retro_serialize"); S(restore, "retro_unserialize");
    set_env(env); set_video((void *)video); set_audio((void *)sample); set_batch((void *)batch);
    set_poll((void *)poll); set_input((void *)input);
    init();

    FILE *f = fopen(argv[2], "rb");
    if (!f) { perror(argv[2]); return 2; }
    fseek(f, 0, SEEK_END);
    long len = ftell(f);
    fseek(f, 0, SEEK_SET);
    void *rom = malloc(len > 0 ? (size_t)len : 1);
    if (len < 0 || fread(rom, 1, (size_t)len, f) != (size_t)len) { fclose(f); return 2; }
    fclose(f);
    struct game_info game = {argv[2], rom, (size_t)len, NULL};
    if (!load(&game)) { printf("LOADFAIL\n"); return 1; }

    if (requested != -1 && requested != format) {
        fprintf(stderr, "core did not select FMT=%s\n", getenv("FMT"));
        return 1;
    }

    unsigned every = getenv("STATE_EVERY") ? (unsigned)atoi(getenv("STATE_EVERY")) : 0;
    unsigned rewind_save = 0, rewind_load = 0;
    if (getenv("REWIND")) sscanf(getenv("REWIND"), "%u,%u", &rewind_save, &rewind_load);
    size_t size = 0, whole_size = 0;
    void *state = NULL, *rewind = NULL, *whole = NULL;
    for (unsigned n = 1; n <= frames; ++n) {
        frame_now = n;
        if (axes) stick = axes + 2u * (n - 1);
        pad_now = trace ? trace[n - 1] : script(controls, n);
        video_hash = audio_hash = 1469598103934665603ULL;
        run();
        uint64_t memory_hash = 1469598103934665603ULL;
        for (unsigned id = 0; id < 4; ++id) { /* SAVE_RAM, SYSTEM_RAM, VIDEO_RAM; not RTC */
            if (id == 1) continue;
            void *p = mem(id);
            size_t s = memsize(id);
            if (p && s) memory_hash = fnv1a(memory_hash, p, s);
        }
        if (hash_state) {
            if (!whole) { whole_size = state_size(); whole = malloc(whole_size); }
            if (!save(whole, whole_size)) { printf("SAVEFAIL %u\n", n); return 1; }
            memory_hash = fnv1a(memory_hash, whole, whole_size);
        }
        if (n == rewind_save) {
            size = state_size();
            rewind = malloc(size);
            if (!save(rewind, size)) { printf("SAVEFAIL %u\n", n); return 1; }
        }
        if (n == rewind_load && rewind && !restore(rewind, size)) { printf("LOADFAIL %u\n", n); return 1; }
        if (every && n % every == 0) {
            if (!state) { size = state_size(); state = malloc(size); }
            if (!save(state, size) || !restore(state, size)) { printf("STATEFAIL %u\n", n); return 1; }
        }
        printf("%u %016llx %016llx %016llx\n", n, (unsigned long long)video_hash,
               (unsigned long long)audio_hash, (unsigned long long)memory_hash);
    }
    stick = NULL;
    free(axes);
    free(trace);
    return 0;
}
