/* Per-frame cost of a libretro core: the mean wall time of retro_run with
 * video on, with video off (GET_AUDIO_VIDEO_ENABLE, as a frontend's frameskip
 * asks), and of retro_serialize and retro_unserialize (a frontend's rewind
 * saves a state every few frames).
 * Usage: core_bench core.so rom [frames]
 * The ROM first runs `frames` frames (default 3000) with Start pressed every
 * two seconds and then right plus alternating buttons, to get past the title
 * screen into play; each timed run is another `frames` frames, followed by
 * 500 state saves and 500 loads. One line goes to stdout. Compare builds on an
 * otherwise idle machine. Optional: never used by the baseline.
 */
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

struct game_info { const char *path; const void *data; size_t size; const char *meta; };

static bool video_enabled = true;
static unsigned null_frames;
static unsigned pad;
static int want_format = 1; /* 1=XRGB8888, 2=RGB565 */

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
    *value = NULL;
    return false;
}

static bool env(unsigned cmd, void *data) {
    switch (cmd) {
    case 15: { /* GET_VARIABLE */
        struct { const char *key, *value; } *v = data;
        return option(v->key, &v->value);
    }
    case 10: return *(int *)data == want_format; /* SET_PIXEL_FORMAT */
    case 9: case 31: *(const char **)data = "."; return true; /* system and save directories */
    case 47 | 0x10000: *(int *)data = video_enabled ? 3 : 2; return true; /* GET_AUDIO_VIDEO_ENABLE */
    default: return false;
    }
}
static void video(const void *d, unsigned w, unsigned h, size_t p) { (void)w; (void)h; (void)p; null_frames += !d; }
static void sample(int16_t l, int16_t r) { (void)l; (void)r; }
static size_t batch(const int16_t *d, size_t n) { (void)d; return n; }
static void poll(void) {}
static int16_t input(unsigned port, unsigned dev, unsigned idx, unsigned id) {
    (void)idx;
    if (port || dev != 1) return 0;
    if (id == 256) return (int16_t)pad;
    return id < 16 && (pad >> id & 1);
}
static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec * 1e-9;
}

int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: %s core.so rom [frames]\n", argv[0]); return 2; }
    if (getenv("FMT") && !strcmp(getenv("FMT"), "rgb565")) want_format = 2;
    int frames = argc > 3 ? atoi(argv[3]) : 3000;
    void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 2; }
    void (*set_env)(bool (*)(unsigned, void *)), (*set_video)(void *), (*set_audio)(void *);
    void (*set_batch)(void *), (*set_poll)(void *), (*set_input)(void *), (*init)(void), (*run)(void);
    bool (*load)(const struct game_info *);
    size_t (*state_size)(void);
    bool (*save)(void *, size_t), (*restore)(const void *, size_t);
#define S(v, n) do { void *s = dlsym(lib, n); if (!s) { fprintf(stderr, "missing %s\n", n); return 2; } memcpy(&v, &s, sizeof s); } while (0)
    S(set_env, "retro_set_environment"); S(set_video, "retro_set_video_refresh");
    S(set_audio, "retro_set_audio_sample"); S(set_batch, "retro_set_audio_sample_batch");
    S(set_poll, "retro_set_input_poll"); S(set_input, "retro_set_input_state");
    S(init, "retro_init"); S(load, "retro_load_game"); S(run, "retro_run");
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
    if (!load(&game)) { fprintf(stderr, "load failed\n"); return 2; }

    for (int i = 0; i < frames; i++) { /* into play: Start, then right and buttons */
        pad = i > 200 && i % 120 < 5 ? 1u << 3 : 0;
        if (i > 600) pad = 1u << 7 | (i / 30 % 2 ? 1u << 8 : 1u << 0);
        run();
    }
    size_t size = state_size();
    void *state = malloc(size);
    double t0 = now();
    for (int i = 0; i < frames; i++) run();
    double t1 = now();
    video_enabled = false;
    for (int i = 0; i < frames; i++) run();
    double t2 = now();
    video_enabled = true;
    const int reps = 500;
    for (int i = 0; i < reps; i++) save(state, size);
    double t3 = now();
    for (int i = 0; i < reps; i++) restore(state, size);
    double t4 = now();
    const char *name = strrchr(argv[2], '/') ? strrchr(argv[2], '/') + 1 : argv[2];
    printf("%-40.40s run %.3f ms  no video %.3f ms  save %.3f ms  load %.3f ms  state %zu B  skipped %u/%d\n",
           name, (t1 - t0) * 1e3 / frames, (t2 - t1) * 1e3 / frames, (t3 - t2) * 1e3 / reps,
           (t4 - t3) * 1e3 / reps, size, null_frames, frames);
    return 0;
}
