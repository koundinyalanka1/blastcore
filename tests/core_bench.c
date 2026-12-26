/* Per-frame cost of a libretro core: the mean wall time of retro_run with
 * video on, with video off (GET_AUDIO_VIDEO_ENABLE, as a frontend's frameskip
 * asks), and of retro_serialize and retro_unserialize (a frontend's rewind
 * saves a state every few frames).
 * Usage: core_bench core.so rom [frames]
 * The ROM first runs `frames` frames (default 3000) with Start pressed every
 * two seconds and then right plus alternating buttons, to get past the title
 * screen into play; each timed run is another `frames` frames, followed by
 * 500 state saves and 500 loads. One line goes to stdout. Compare builds on an
 * otherwise idle machine. DETAIL=1 appends median and p95 frame times for
 * the video-on pass. CPU_TIME=1 measures process CPU time instead of wall
 * time. FMT=rgb565 requests 16-bit video. PAIR=other.so compares the two
 * video-on passes in alternating order. DETAIL=1 also reports each core's
 * median, p95 and p99 in paired mode. FRAME_TIMES=1 with PAIR produces a
 * TSV of script frame and both durations in ms in place of the summary.
 * AV_SYNC=1 emits TSV clock, throughput and callback checks over both
 * passes with an optional PAIR. Run on a fixed-region game without skips.
 * AV_ROWS=path records both clocks per timed frame and sample counts for
 * the warmup and timed frames in a new TSV with AV_SYNC.
 * AV_FROM_BOOT=1 times all frames without a warmup. PAD_TRACE=file
 * then replays exactly one little-endian u16 joypad mask per frame.
 * AXIS_TRACE=file adds signed little-endian left-stick X,Y per frame.
 * Optional, outside the baseline.
 */
#include <dlfcn.h>
#include "pad_trace.h"

static const uint16_t *stick;
#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

struct game_info { const char *path; const void *data; size_t size; const char *meta; };

struct av_info {
    unsigned base_width, base_height, max_width, max_height;
    float aspect;
    double fps, rate;
};

static unsigned delivered, pictures, polls;
static bool video_enabled = true;
static unsigned null_frames;
static unsigned pad;
static bool format_accepted;
static int want_format = 1; /* 1=XRGB8888, 2=RGB565 */
static clockid_t bench_clock = CLOCK_MONOTONIC;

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
    case 10: /* SET_PIXEL_FORMAT */
        if (*(int *)data != want_format) return false;
        format_accepted = true;
        return true;
    case 51 | 0x10000: return true; /* GET_INPUT_BITMASKS */
    case 9: case 31: *(const char **)data = "."; return true; /* system and save directories */
    case 47 | 0x10000: *(int *)data = video_enabled ? 3 : 2; return true; /* GET_AUDIO_VIDEO_ENABLE */
    default: return false;
    }
}
static void video(const void *d, unsigned w, unsigned h, size_t p) { (void)w; (void)h; (void)p; pictures++; null_frames += !d; }
static void sample(int16_t l, int16_t r) { (void)l; (void)r; delivered++; }
static size_t batch(const int16_t *d, size_t n) { if (d) delivered += n; return n; }
static void poll(void) { polls++; }
static int16_t input(unsigned port, unsigned dev, unsigned idx, unsigned id) {
    if (port) return 0;
    if ((dev & 0xff) == 5) return stick && !idx && id < 2 ? (int16_t)stick[id] : 0;
    if (dev != 1) return 0;
    if (id == 256) return (int16_t)pad;
    return id < 16 && (pad >> id & 1);
}
static double seconds(clockid_t clock_id) {
    struct timespec t;
    if (clock_gettime(clock_id, &t)) { perror("clock_gettime"); exit(2); }
    return (double)t.tv_sec + (double)t.tv_nsec * 1e-9;
}

static double now(void) { return seconds(bench_clock); }

static int compare_times(const void *ap, const void *bp) {
    double a = *(const double *)ap, b = *(const double *)bp;
    return (a > b) - (a < b);
}

struct core {
    void (*run)(void);
    void (*get_av)(struct av_info *);
    size_t (*state_size)(void);
    bool (*save)(void *, size_t);
    bool (*restore)(const void *, size_t);
};

static struct core open_core(const char *path, const struct game_info *game, void (*other)(void)) {
    void *lib = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); exit(2); }
    void (*set_env)(bool (*)(unsigned, void *)), (*set_video)(void *), (*set_audio)(void *);
    void (*set_batch)(void *), (*set_poll)(void *), (*set_input)(void *), (*init)(void);
    bool (*load)(const struct game_info *);
    struct core c = {0};
#define S(v, n) do { void *s = dlsym(lib, n); if (!s) { fprintf(stderr, "missing %s\n", n); exit(2); } memcpy(&v, &s, sizeof s); } while (0)
    S(set_env, "retro_set_environment"); S(set_video, "retro_set_video_refresh");
    S(set_audio, "retro_set_audio_sample"); S(set_batch, "retro_set_audio_sample_batch");
    S(set_poll, "retro_set_input_poll"); S(set_input, "retro_set_input_state");
    S(init, "retro_init"); S(load, "retro_load_game"); S(c.run, "retro_run");
    S(c.get_av, "retro_get_system_av_info");
    S(c.state_size, "retro_serialize_size"); S(c.save, "retro_serialize"); S(c.restore, "retro_unserialize");
#undef S
    if (c.run == other) { fprintf(stderr, "PAIR requires distinct libraries\n"); exit(2); }
    format_accepted = false;
    set_env(env); set_video((void *)video); set_audio((void *)sample); set_batch((void *)batch);
    set_poll((void *)poll); set_input((void *)input);
    init();

    if (!load(game)) { fprintf(stderr, "load failed: %s\n", path); exit(2); }
    if (!format_accepted && getenv("AV_SYNC") && !strcmp(getenv("AV_SYNC"), "1")) {
        fprintf(stderr, "%s did not select the requested pixel format\n", path);
        exit(2);
    }
    return c;
}

static void controls(unsigned i) {
    pad = i > 200 && i % 120 < 5 ? 1u << 3 : 0;
    if (i > 600) pad = 1u << 7 | (i / 30 % 2 ? 1u << 8 : 1u << 0);
}

/* Count samples against the core's own video clock from the very first
 * frame. Timing is steady-state retro_run throughput. It excludes the
 * peer's calls and file I/O, and includes normal callback delivery. */
struct audit {
    double fps, hz, peak, offset, wall, cpu;
    uint64_t samples;
    unsigned frames, missing, skipped, no_poll, late, cpu_late, wall_only;
    double *cost, *cpu_cost;
    unsigned *per_frame;
};

static int audit_runs(struct core *cores, unsigned count, int frames, const char *path, bool from_boot) {
    const unsigned warm = from_boot ? 0 : (unsigned)frames;
    const unsigned total = warm + (unsigned)frames;
    uint16_t *trace = input_trace("PAD_TRACE", total);
    uint16_t *axes = from_boot ? input_trace("AXIS_TRACE", 2u * total) : NULL;
    struct audit stats[2] = {0};
    for (unsigned k = 0; k < count; k++) {
        struct av_info av = {0};
        cores[k].get_av(&av);
        if (!(av.fps > 0 && av.fps < 1000 && av.rate > 0 && av.rate < 1000000)) {
            fprintf(stderr, "invalid core timing\n");
            return 2;
        }
        stats[k].fps = av.fps;
        stats[k].hz = av.rate;
        stats[k].cost = calloc((size_t)frames, sizeof(double));
        stats[k].cpu_cost = calloc((size_t)frames, sizeof(double));
        if (!stats[k].cost || !stats[k].cpu_cost) { perror("frame times"); return 2; }
        if (path && *path) {
            stats[k].per_frame = calloc(total, sizeof(unsigned));
            if (!stats[k].per_frame) { perror("sample counts"); return 2; }
        }
    }

    for (unsigned f = 0; f < total; f++) {
        if (axes) stick = axes + 2u * f;
        if (trace) pad = trace[f];
        else controls(f);
        bool timed = f >= warm;
        for (unsigned j = 0; j < count; j++) {
            unsigned k = count == 1 ? 0 : (f & 1) ^ j;
            struct audit *s = &stats[k];
            delivered = pictures = polls = null_frames = 0;
            double start_cpu = timed ? seconds(CLOCK_PROCESS_CPUTIME_ID) : 0;
            double start = timed ? seconds(CLOCK_MONOTONIC) : 0;
            cores[k].run();
            if (timed) {
                double elapsed = seconds(CLOCK_MONOTONIC) - start;
                double cpu = seconds(CLOCK_PROCESS_CPUTIME_ID) - start_cpu;
                s->cpu += cpu;
                s->cpu_cost[f - warm] = cpu * 1000;
                s->cpu_late += cpu > 1.0 / s->fps;
                s->wall_only += elapsed > 1.0 / s->fps && cpu <= 1.0 / s->fps;
                s->wall += elapsed;
                s->cost[f - warm] = elapsed * 1000;
                s->late += elapsed > 1.0 / s->fps;
            }
            if (s->per_frame) s->per_frame[f] = delivered;
            s->frames++;
            s->missing += delivered == 0;
            s->skipped += pictures != 1 || null_frames != 0;
            s->no_poll += polls == 0;
            s->samples += delivered;
            s->offset = ((double)s->samples - s->frames * s->hz / s->fps) * 1000 / s->hz;
            double absolute = s->offset < 0 ? -s->offset : s->offset;
            if (absolute > s->peak) s->peak = absolute;
        }
    }

    stick = NULL;
    free(axes);
    free(trace);
    /* Keep both clocks paired by frame. All logging follows the timed
     * runs and precedes the independent percentile sorts. */
    if (path && *path) {
        FILE *rows = fopen(path, "wx");
        if (!rows) { perror(path); return 2; }
        fprintf(rows, "frame\tcore\twall_ms\tcpu_ms\t%sframe_samples\n", warm ? "warmup_samples\t" : "");
        for (int i = 0; i < frames; i++)
            for (unsigned k = 0; k < count; k++) {
                fprintf(rows, "%u\t%u\t%.7f\t%.7f\t", warm + (unsigned)i, k + 1,
                        stats[k].cost[i], stats[k].cpu_cost[i]);
                if (warm) fprintf(rows, "%u\t", stats[k].per_frame[i]);
                fprintf(rows, "%u\n", stats[k].per_frame[warm + i]);
            }
        bool failed = ferror(rows);
        if (fclose(rows) || failed) {
            fprintf(stderr, "could not write frame costs to %s\n", path);
            return 2;
        }
    }
    int failed = 0;
    puts("core\tframes\ttimed\ttarget_fps\twall_fps\tcpu_fps\tp95_ms\tp99_ms\tover_budget"
         "\tsample_hz\tsamples\tend_ms\tpeak_ms\tmissing_audio\tbad_video\tno_poll"
         "\tcpu_p99_ms\tcpu_over_budget\twall_only_over_budget");
    for (unsigned k = 0; k < count; k++) {
        struct audit *s = &stats[k];
        if (s->cpu <= 0 || s->wall <= 0) { fprintf(stderr, "missing timing\n"); return 2; }
        qsort(s->cpu_cost, (size_t)frames, sizeof(double), compare_times);
        qsort(s->cost, (size_t)frames, sizeof(double), compare_times);
        printf("%u\t%u\t%d\t%.8f\t%.3f\t%.3f\t%.6f\t%.6f\t%u\t%.8f\t%llu\t%.7f\t%.7f\t%u\t%u\t%u"
               "\t%.6f\t%u\t%u\n",
               k + 1, s->frames, frames, s->fps, frames / s->wall, frames / s->cpu,
               s->cost[frames - 1 - frames / 20], s->cost[frames - 1 - frames / 100],
               s->late, s->hz, (unsigned long long)s->samples, s->offset, s->peak,
               s->missing, s->skipped, s->no_poll,
               s->cpu_cost[frames - 1 - frames / 100], s->cpu_late, s->wall_only);
        /* A peer can use another resampler. Enforce the contract on the
         * primary core, but always report both cores' observations. */
        if (k == 0 && (s->missing || s->skipped || s->no_poll || s->peak > 2000.0 / s->hz))
            failed = 1;
        free(s->cost);
        free(s->cpu_cost);
        free(s->per_frame);
    }
    return failed;
}

/* Alternate which core runs first for each frame, including the warmup.
 * Time only retro_run. Both cores receive the same input, including while
 * timing. The paired mode compares execution cost, not output accuracy. */
static int compare_runs(struct core a, struct core b, int frames, bool detail, bool trace) {
    struct core cores[2] = {a, b};
    double total[2] = {0};
    double *times = detail ? calloc((size_t)frames, 2 * sizeof *times) : NULL;
    if (detail && !times) { perror("frame times"); return 2; }
    for (int pass = 0; pass < 2; pass++) {
        for (int i = 0; i < frames; i++) {
            controls((unsigned)pass * (unsigned)frames + (unsigned)i);
            for (int j = 0; j < 2; j++) {
                int k = (i & 1) ^ j;
                double start = pass ? now() : 0;
                cores[k].run();
                if (pass) {
                    double elapsed = now() - start;
                    total[k] += elapsed;
                    if (detail) times[(size_t)k * frames + i] = elapsed * 1e3;
                }
            }
        }
    }
    if (null_frames || total[0] <= 0 || total[1] <= 0) {
        fprintf(stderr, "invalid comparison: skipped frames or missing timing\n");
        free(times);
        return 1;
    }
    /* Write after measuring so that output cannot stall the next frame. */
    if (trace) {
        puts("frame\tfirst_ms\tsecond_ms");
        for (int i = 0; i < frames; i++)
            printf("%u\t%.7f\t%.7f\n", (unsigned)frames + (unsigned)i,
                   times[i], times[(size_t)frames + i]);
        free(times);
        return fflush(stdout) == 0 && !ferror(stdout) ? 0 : 1;
    }
    printf("frames %d  first %.5f ms  second %.5f ms  change %+.2f%%  %s time",
           frames, total[0] * 1e3 / frames, total[1] * 1e3 / frames,
           (total[1] / total[0] - 1) * 100,
           bench_clock == CLOCK_PROCESS_CPUTIME_ID ? "CPU" : "wall");
    if (detail) {
        for (int k = 0; k < 2; k++) {
            double *t = times + (size_t)k * frames;
            qsort(t, (size_t)frames, sizeof *t, compare_times);
            printf("  %s median %.5f ms p95 %.5f ms p99 %.5f ms",
                   k ? "second" : "first", (t[(frames - 1) / 2] + t[frames / 2]) / 2,
                   t[frames - 1 - frames / 20], t[frames - 1 - frames / 100]);
        }
    }
    putchar('\n');
    free(times);
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: %s core.so rom [frames]\n", argv[0]); return 2; }
    if (getenv("FMT") && !strcmp(getenv("FMT"), "rgb565")) want_format = 2;
    char *end = NULL;
    long count = argc > 3 ? strtol(argv[3], &end, 10) : 3000;
    if (count <= 0 || count >= INT_MAX || (end && *end)) {
        fprintf(stderr, "expected a positive frame count\n"); return 2;
    }
    int frames = (int)count;
    if (getenv("CPU_TIME") && !strcmp(getenv("CPU_TIME"), "1"))
        bench_clock = CLOCK_PROCESS_CPUTIME_ID;
    bool detail = getenv("DETAIL") && !strcmp(getenv("DETAIL"), "1");
    const char *pair = getenv("PAIR");
    bool trace = getenv("FRAME_TIMES") && !strcmp(getenv("FRAME_TIMES"), "1");
    bool audit = getenv("AV_SYNC") && !strcmp(getenv("AV_SYNC"), "1");
    const char *rows = getenv("AV_ROWS");
    bool from_boot = getenv("AV_FROM_BOOT") && !strcmp(getenv("AV_FROM_BOOT"), "1");
    bool replay = (getenv("PAD_TRACE") && *getenv("PAD_TRACE")) ||
                  (getenv("AXIS_TRACE") && *getenv("AXIS_TRACE"));
    if ((from_boot && !audit) || (replay && !from_boot)) {
        fprintf(stderr, "input replay requires AV_FROM_BOOT=1 and AV_SYNC=1\n");
        return 2;
    }
    if (!audit && rows && *rows) {
        fprintf(stderr, "AV_ROWS requires AV_SYNC\n"); return 2;
    }
    if (audit && trace) { fprintf(stderr, "choose AV_SYNC or FRAME_TIMES\n"); return 2; }
    if (trace && (!pair || !*pair)) {
        fprintf(stderr, "FRAME_TIMES requires PAIR\n");
        return 2;
    }
    FILE *f = fopen(argv[2], "rb");
    if (!f) { perror(argv[2]); return 2; }
    fseek(f, 0, SEEK_END);
    long len = ftell(f);
    fseek(f, 0, SEEK_SET);
    void *rom = malloc(len > 0 ? (size_t)len : 1);
    if (!rom || len < 0 || fread(rom, 1, (size_t)len, f) != (size_t)len) { fclose(f); return 2; }
    fclose(f);
    struct game_info game = {argv[2], rom, (size_t)len, NULL};
    struct core c = open_core(argv[1], &game, NULL);
    if (audit) {
        struct core cores[2] = {c};
        if (pair && *pair) cores[1] = open_core(pair, &game, c.run);
        return audit_runs(cores, pair && *pair ? 2 : 1, frames, rows, from_boot);
    }
    if (pair && *pair) {
        struct core other = open_core(pair, &game, c.run);
        return compare_runs(c, other, frames, detail || trace, trace);
    }
    double *times = detail ? calloc((size_t)frames, sizeof *times) : NULL;
    if (detail && !times) return 2;
    for (int i = 0; i < frames; i++) { /* into play: Start, then right and buttons */
        controls(i);
        c.run();
    }
    size_t size = c.state_size();
    void *state = malloc(size);
    if (!size || !state) { fprintf(stderr, "missing state buffer\n"); return 2; }
    double t0 = now();
    if (detail) {
        double previous = t0;
        for (int i = 0; i < frames; i++) {
            c.run();
            double current = now();
            times[i] = (current - previous) * 1e3;
            previous = current;
        }
    } else {
        for (int i = 0; i < frames; i++) c.run();
    }
    double t1 = now();
    video_enabled = false;
    for (int i = 0; i < frames; i++) c.run();
    double t2 = now();
    video_enabled = true;
    const int reps = 500;
    for (int i = 0; i < reps; i++) {
        if (!c.save(state, size)) { fprintf(stderr, "save failed\n"); return 1; }
    }
    double t3 = now();
    for (int i = 0; i < reps; i++) {
        if (!c.restore(state, size)) { fprintf(stderr, "restore failed\n"); return 1; }
    }
    double t4 = now();
    const char *name = strrchr(argv[2], '/') ? strrchr(argv[2], '/') + 1 : argv[2];
    printf("%-40.40s run %.3f ms  no video %.3f ms  save %.3f ms  load %.3f ms  state %zu B  skipped %u/%d",
           name, (t1 - t0) * 1e3 / frames, (t2 - t1) * 1e3 / frames, (t3 - t2) * 1e3 / reps,
           (t4 - t3) * 1e3 / reps, size, null_frames, frames);
    if (detail) {
        qsort(times, (size_t)frames, sizeof *times, compare_times);
        double median = (times[(frames - 1) / 2] + times[frames / 2]) / 2;
        printf("  median %.4f ms  p95 %.4f ms", median, times[frames - 1 - frames / 20]);
    }
    if (bench_clock == CLOCK_PROCESS_CPUTIME_ID) printf("  CPU time");
    putchar('\n');
    free(times);
    free(state);
    return 0;
}
