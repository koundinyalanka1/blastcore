/* Static libretro harness for scripts/arm-count.sh, which counts the ARM
 * instructions a window of frames executes under qemu-user (or the host's
 * under callgrind). The core is linked in as a static library, so the
 * program needs no dynamic linker and runs as it is under qemu-aarch64 or
 * qemu-arm.
 * Usage: arm_count rom warm state [frames] [settle]
 * Use - as the state argument to run continuously from boot, with no
 * serialization or restore before the measured window.
 * For a missing state file, runs `warm` frames from power-on under core_bench's
 * controller script and saves the state there. With it, loads it and runs
 * `frames` frames (default 30) more of the script in arm_count_window,
 * between two calls of arm_count_mark, the markers tests/tb_count.c counts
 * between; callgrind collects inside arm_count_window. Optional settle
 * frames after the load rebuild derived caches outside the measured window.
 * XRGB8888 video, as RetroPal asks for; FMT=rgb565 asks for 16-bit video.
 * Compile separately with -DHASH_AV to compare per-frame output across
 * architectures. That build hashes the callbacks instead of counting.
 * For scripts/check-response.py only, START_PROBE=off|on appends raw
 * stereo samples to each hash line in the HASH_AV build and either
 * releases Start or holds it for the first five measured frames.
 * Both modes reject a missing frame or audio batch, including during
 * warmup and settling. Compare counts with the same harness revision.
 * Optional, outside the baseline.
 */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__ANDROID__) && (defined(__arm__) || defined(__aarch64__))
/* Static Bionic checks PT_TLS before main. Some NDK releases leave it at
 * 8-byte alignment. Reserve eight pointer slots of alignment for the ARM
 * thread control block even at API levels where C uses emulated TLS.
 * Retain this one-byte zero-fill section under linker garbage collection. */
__asm__(".pushsection .tbss.arm_count,\"awTR\",%nobits\n"
#if defined(__aarch64__)
        ".balign 64\n"
#else
        ".balign 32\n"
#endif
        ".zero 1\n"
        ".popsection\n");
#endif

struct game_info { const char *path; const void *data; size_t size; const char *meta; };

void retro_set_environment(bool (*)(unsigned, void *));
void retro_set_video_refresh(void (*)(const void *, unsigned, unsigned, size_t));
void retro_set_audio_sample(void (*)(int16_t, int16_t));
void retro_set_audio_sample_batch(size_t (*)(const int16_t *, size_t));
void retro_set_input_poll(void (*)(void));
void retro_set_input_state(int16_t (*)(unsigned, unsigned, unsigned, unsigned));
void retro_init(void);
bool retro_load_game(const struct game_info *);
void retro_run(void);
size_t retro_serialize_size(void);
bool retro_serialize(void *, size_t);
bool retro_unserialize(const void *, size_t);

static unsigned pad, drawn, samples;
static int want_format = 1; /* 1=XRGB8888, 2=RGB565 */
static bool format_accepted;

static bool env(unsigned cmd, void *data) {
    switch (cmd) {
    case 10: /* SET_PIXEL_FORMAT */
        if (*(int *)data != want_format) return false;
        format_accepted = true;
        return true;
    case 51 | 0x10000: return true; /* GET_INPUT_BITMASKS */
    case 9: case 31: *(const char **)data = "."; return true; /* system and save directories */
    case 47 | 0x10000: *(int *)data = 3; return true; /* GET_AUDIO_VIDEO_ENABLE */
    default: return false; /* GET_VARIABLE included: default options */
    }
}
#ifdef HASH_AV
static uint64_t video_hash, audio_hash;
/* A fixed-size diagnostic buffer, well above the native sample count
 * of one PAL or NTSC frame. Never used by the instruction counter. */
static int16_t pcm[4096][2];
static bool probe, press_start;

static uint64_t mix(uint64_t hash, uint32_t value) {
    return (hash ^ value) * UINT64_C(1099511628211);
}
#endif
static void video(const void *d, unsigned w, unsigned h, size_t pitch) {
    if (!format_accepted || !d || !w || !h || pitch < (size_t)w * (want_format == 1 ? 4 : 2)) {
        fprintf(stderr, "missing video or unexpected pixel format\n");
        exit(3);
    }
    drawn++;
#ifdef HASH_AV
    video_hash ^= ((uint64_t)w << 32) | h;
    for (unsigned y = 0; y < h; y++) {
        const void *row = (const uint8_t *)d + y * pitch;
        for (unsigned x = 0; x < w; x++) {
            uint32_t pixel = want_format == 1 ? ((const uint32_t *)row)[x] : ((const uint16_t *)row)[x];
            video_hash = mix(video_hash, pixel);
        }
    }
#endif
}
static void sample(int16_t l, int16_t r) {
#ifdef HASH_AV
    if (probe) {
        if (samples >= sizeof pcm / sizeof pcm[0]) {
            fprintf(stderr, "unexpected number of samples in Start probe\n");
            exit(3);
        }
        pcm[samples][0] = l;
        pcm[samples][1] = r;
    }
#endif
    samples++;
#ifdef HASH_AV
    audio_hash = mix(audio_hash, ((uint32_t)(uint16_t)l << 16) | (uint16_t)r);
#else
    (void)l; (void)r;
#endif
}
static size_t batch(const int16_t *d, size_t n) {
    if (!d && n) { fprintf(stderr, "null audio batch\n"); exit(3); }
#ifdef HASH_AV
    for (size_t i = 0; i < n; i++) sample(d[2 * i], d[2 * i + 1]);
#else
    samples += n;
#endif
    return n;
}
static void poll(void) {}
static int16_t input(unsigned port, unsigned dev, unsigned idx, unsigned id) {
    (void)idx;
    if (port || dev != 1) return 0;
    if (id == 256) return (int16_t)pad;
    return id < 16 && (pad >> id & 1);
}
/* core_bench's script: Start every two seconds, then right and buttons. */
static void controls(unsigned i) {
    pad = i > 200 && i % 120 < 5 ? 1u << 3 : 0;
    if (i > 600) pad = 1u << 7 | (i / 30 % 2 ? 1u << 8 : 1u << 0);
}

/* An error caught inside a core can leave retro_run returning early.
 * Never report that as a fast frame, even if the next frame recovers. */
static inline void run_frame(long frame) {
    controls((unsigned)frame);
#ifdef HASH_AV
    if (probe) pad = (pad & ~(1u << 3)) | (press_start ? 1u << 3 : 0);
#endif
    drawn = samples = 0;
    retro_run();
    if (drawn != 1 || !samples) {
        fprintf(stderr, "frame %ld delivered %u pictures and %u audio samples\n",
                frame, drawn, samples);
        exit(3);
    }
}

#ifdef HASH_AV
static void arm_count_window(long warm, long frames) {
    const char *mode = getenv("START_PROBE");
    probe = mode != NULL;
    if (probe && strcmp(mode, "off") && strcmp(mode, "on")) {
        fprintf(stderr, "START_PROBE must be off or on\n");
        exit(2);
    }
    for (long i = 0; i < frames; i++) {
        press_start = probe && i < 5 && !strcmp(mode, "on");
        video_hash = audio_hash = UINT64_C(1469598103934665603);
        run_frame(warm + i);
        printf("%u %u %016llx %016llx\n", drawn, samples,
               (unsigned long long)video_hash, (unsigned long long)audio_hash);
        if (probe && fwrite(pcm, sizeof pcm[0], samples, stdout) != samples) exit(3);
    }
    if (fflush(stdout) || ferror(stdout)) exit(3);
}
#else
/* tb_count toggles counting each time this runs. */
__attribute__((noinline)) void arm_count_mark(void) { __asm__ volatile(""); }

/* The counted frames, `warm` to `warm + frames - 1` of the script. */
__attribute__((noinline)) void arm_count_window(long warm, long frames) {
    arm_count_mark();
    for (long i = 0; i < frames; i++) run_frame(warm + i);
    arm_count_mark();
}
#endif

static void *slurp(const char *path, size_t *len) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    long n = fseek(f, 0, SEEK_END) ? -1 : ftell(f);
    void *p = n > 0 ? malloc((size_t)n) : NULL;
    bool ok = p && !fseek(f, 0, SEEK_SET) && fread(p, 1, (size_t)n, f) == (size_t)n;
    fclose(f);
    if (!ok) { fprintf(stderr, "cannot read %s\n", path); exit(2); }
    *len = (size_t)n;
    return p;
}

int main(int argc, char **argv) {
    if (argc < 4) { fprintf(stderr, "usage: %s rom warm state [frames] [settle]\n", argv[0]); return 2; }
    if (getenv("FMT") && !strcmp(getenv("FMT"), "rgb565")) want_format = 2;
    size_t len;
    void *rom = slurp(argv[1], &len);
    if (!rom) { perror(argv[1]); return 2; }
    long warm = strtol(argv[2], NULL, 10);
    long frames = argc > 4 ? strtol(argv[4], NULL, 10) : 30;
    retro_set_environment(env);
    retro_set_video_refresh(video);
    retro_set_audio_sample(sample);
    retro_set_audio_sample_batch(batch);
    retro_set_input_poll(poll);
    retro_set_input_state(input);
    retro_init();
    struct game_info game = {argv[1], rom, len, NULL};
    if (!retro_load_game(&game)) { fprintf(stderr, "load failed: %s\n", argv[1]); return 2; }
    if (!strcmp(argv[3], "-")) {
        for (long i = 0; i < warm; i++) run_frame(i);
    } else {
        size_t size = retro_serialize_size(), got;
        void *state = slurp(argv[3], &got);
        if (!state) {
            state = malloc(size);
            for (long i = 0; i < warm; i++) run_frame(i);
            FILE *f = fopen(argv[3], "wb");
            if (!state || !retro_serialize(state, size) || !f || fwrite(state, 1, size, f) != size ||
                fclose(f)) {
                fprintf(stderr, "cannot save %s\n", argv[3]);
                return 2;
            }
            return 0;
        }
        /* An older core may have written a different-sized state. As in
         * RetroPal, let the reader validate the actual bytes on disk. */
        if (!retro_unserialize(state, got)) {
            fprintf(stderr, "cannot load %s (%zu bytes, current size %zu)\n", argv[3], got, size);
            return 2;
        }
        free(state);
    }
    long settle = argc > 5 ? strtol(argv[5], NULL, 10) : 0;
    for (long i = 0; i < settle; i++) run_frame(warm + i);
    arm_count_window(warm + settle, frames);
    return 0;
}
