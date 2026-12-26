/* Differential check: run one ROM in two libretro cores (ours and a locally
 * built Genesis Plus GX) in lockstep, with the same controller input, and
 * compare on every frame the picture, the sound and the work RAM (the game
 * state).
 * Usage: core_diff ours.so ref.so rom frames
 *
 * Video. Pixels are compared as 4-bit intensity levels per channel, which is
 * the precision of every VDP colour. GPGX and both cores' Master System, Game
 * Gear and SG-1000 output repeat a 4-bit level in each output channel (level
 * 15 is white). Our Mega Drive output instead spreads the VDP's 15 levels
 * (shadow, normal and highlight, 0-14) over 0-255, so it is converted back to
 * those levels. Dumps write each level as level * 17.
 *
 * Audio. The cores output at different rates (GPGX at 44,100 Hz, Blastcore at
 * the chips' own rate), so samples are not compared one by one. After each
 * frame, the last 64 ms of each stereo channel is measured in both cores,
 * after a 20 Hz high-pass filter (real consoles are AC-coupled; the mean DC
 * offset is reported on stderr instead): its level in dBFS, and its spectrum
 * as the share of energy in overlapping triangular bands centred from 50 Hz to
 * 16 kHz (40 Hz apart up to about 330 Hz, then a sixth of an octave, about two
 * semitones). Energy counts from 50 Hz on, in full from 90 Hz. The overall gain
 * difference is
 * reported separately: level_db is the median level difference (ours minus
 * ref) over frames where both are audible (above AUDIO_FLOOR, -60 dBFS), and
 * our levels are corrected by it before frames are compared. A channel then
 * differs when one core is audible and the levels differ by more than AUDIO_DB
 * (3 dB), or when both are audible and more than AUDIO_SHAPE (0.25) of the
 * energy sits in different bands (total variation distance). Wrong notes,
 * missing channels or samples, wrong envelopes and wrong timing differ;
 * resampling, filtering above 16 kHz and a constant volume difference do not.
 * AUDIO_LOG=file writes the per-frame measurements for calibration.
 *
 * Gameplay. The work RAM the cores expose (64 KiB on the Mega Drive, 8 KiB on
 * the Master System family) is compared after every frame.
 *
 * Controls. Port 1 is a pad driven by a script that depends only on the frame
 * number, so both cores always see the same input (see script() below):
 * CONTROLS=auto (default) picks the Mega Drive, Master System/SG-1000 or Game
 * Gear script from the ROM extension; CONTROLS=md|sms|gg forces one and
 * CONTROLS=off disables it. SEED (default 1) varies the play phase. A core
 * that reads a light gun on port 1 (Light Phaser games) gets the trigger from
 * button 1 (B), aux A from button 2 (A), Start from Start, and an aim that
 * sweeps the screen (aim() below).
 * PORTS="d0,d1,..." declares each port's libretro device to both cores after
 * loading, as frontends do (RetroPal declares all four ports on every load:
 * PORTS=1,0,0,0 for one player). Unset, no port is declared and each core
 * keeps its own default, which in GPGX includes the light gun it picks from
 * the cartridge header (Menacer and Justifier games).
 * OPTIONS="name=value;..." sets core options by the part of their key after the
 * core's prefix, in whichever core has them: OPTIONS="ym2413_core=nuked"
 * compares our FM sound with GPGX's Nuked OPLL instead of its default MAME one.
 * INPUT="first-last:id;..." replaces the script and holds RetroPad button `id`
 * (0 B, 1 Y, 2 Select, 3 Start, 4-7 Up/Down/Left/Right, 8 A, 9 X, 10 L, 11 R)
 * for those frames.
 *
 * Output: one tab-separated line on stdout,
 *   rom frames video video_first audio audio_first ram ram_first level_db
 * counting the differing frames of each kind; *_first is the first differing
 * frame (0 if none) and level_db the median gain difference in dB ("-" if the
 * cores are never audible together). Details of the first five differences of each
 * kind and a readable summary go to stderr. Exit status 1 if anything differs.
 * DUMP="n,n,..." writes DUMP_DIR/{ours,ref}_n.ppm for those frames; WAV_DIR=dir
 * writes dir/ours.wav and dir/ref.wav at each core's own rate. HASH_LOG=file
 * writes "frame ours ref" per frame, each a hash of that core's picture and
 * work RAM: comparing the logs of a run with and without CONTROLS shows when
 * the input first changes each game (scripts/check-controls.sh).
 */
#include <dlfcn.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

struct game_info { const char *path; const void *data; size_t size; const char *meta; };
struct av_info { unsigned base_w, base_h, max_w, max_h; float aspect; double fps, rate; };
typedef bool (*env_t)(unsigned, void *);

#define HIST 16384     /* stereo frames of audio history per core (power of two) */
#define NFFT_MAX 16384
#define NBANDS_MAX 64
#define WINDOW_S 0.064 /* analysis window */
#define HIGHPASS_HZ 20.0

struct core {
    void *lib;
    void (*set_env)(env_t), (*set_video)(void *), (*set_audio)(void *), (*set_batch)(void *);
    void (*set_poll)(void *), (*set_input)(void *), (*init)(void), (*run)(void), (*deinit)(void);
    void (*av)(struct av_info *);
    bool (*load)(const struct game_info *);
    void *(*mem)(unsigned);
    size_t (*memsize)(unsigned);
    void (*set_port)(unsigned, unsigned);
    int format;
    bool md_levels; /* 8-bit output spreads Mega Drive levels 0-14 over 0-255 */
    unsigned w, h;
    uint16_t px[320 * 480]; /* 4-bit levels: r | g << 4 | b << 8 */
    /* audio */
    double rate;
    float hist[HIST][2];      /* high-passed samples */
    unsigned long long total; /* stereo frames received */
    double hp_k, hp_x[2], hp_y[2], dc[2];
    unsigned win, nfft;       /* analysis window length in samples, FFT size */
    double hann[NFFT_MAX];
    int band_of[NFFT_MAX / 2 + 1]; /* bin -> lower band; the bin's weight moves to the next band by band_t */
    float band_t[NFFT_MAX / 2 + 1];
    FILE *wav;
};
static struct core cores[2];
static struct core *cur;
static bool touchscreen;
static const char *render_mode;
static const char *sysdir = "target"; /* SYSTEM_DIR overrides */

/* OPTIONS="name=value;..." sets core options in either core, by the part of
 * their key after "genesis_plus_gx_" or "blastcore_". */
#define NOPTIONS 32
static struct { char *name, *value; } options[NOPTIONS];
static unsigned noptions;
static void parse_options(const char *s) {
    char *copy = strdup(s);
    for (char *p = strtok(copy, ";"); p && noptions < NOPTIONS; p = strtok(NULL, ";")) {
        char *eq = strchr(p, '=');
        if (!eq) { fprintf(stderr, "OPTIONS: no value in \"%s\"\n", p); exit(2); }
        *eq = 0;
        options[noptions].name = p;
        options[noptions++].value = eq + 1;
    }
}
static const char *option(const char *key) {
    static const char *const prefix[] = {"genesis_plus_gx_", "blastcore_"};
    for (unsigned i = 0; i < 2; ++i)
        if (!strncmp(key, prefix[i], strlen(prefix[i])))
            for (unsigned k = 0; k < noptions; ++k)
                if (!strcmp(key + strlen(prefix[i]), options[k].name)) return options[k].value;
    return NULL;
}

/* Core options are left at the cores' defaults (no value), except those in
 * OPTIONS, the light gun input (GPGX reads a missing value as "touchscreen",
 * while a frontend passes the option's declared default, "lightgun") and
 * optional RENDER. */
static bool env(unsigned cmd, void *data) {
    switch (cmd) {
    case 15: { /* GET_VARIABLE */
        struct { const char *key, *value; } *v = data;
        size_t n = strlen(v->key);
        if ((v->value = option(v->key))) return true;
        if (n >= 10 && !strcmp(v->key + n - 10, "_gun_input")) {
            v->value = touchscreen ? "touchscreen" : "lightgun";
            return true;
        }
        if (render_mode && n >= 7 && !strcmp(v->key + n - 7, "_render")) {
            v->value = render_mode;
            return true;
        }
        v->value = NULL; /* GPGX reuses one struct for every key */
        return false;
    }
    case 10: cur->format = *(int *)data; return true;
    case 9: case 31: *(const char **)data = sysdir; return true;
    case 32: cur->rate = ((const struct av_info *)data)->rate; return false; /* SET_SYSTEM_AV_INFO */
    default: return false;
    }
}
static void video(const void *data, unsigned w, unsigned h, size_t pitch) {
    if (!data) return;
    cur->w = w; cur->h = h;
    for (unsigned y = 0; y < h && y < 480; ++y)
        for (unsigned x = 0; x < w && x < 320; ++x) {
            const uint8_t *row = (const uint8_t *)data + y * pitch;
            unsigned r, g, b;
            if (cur->format == 1) { /* XRGB8888 */
                uint32_t p; memcpy(&p, row + x * 4, 4);
                r = p >> 16 & 255; g = p >> 8 & 255; b = p & 255;
                if (cur->md_levels) { r = (r * 14 + 127) / 255; g = (g * 14 + 127) / 255; b = (b * 14 + 127) / 255; }
                else { r = ((r * 31 + 127) / 255) >> 1; g = ((g * 63 + 127) / 255) >> 2; b = ((b * 31 + 127) / 255) >> 1; }
            } else {
                uint16_t p; memcpy(&p, row + x * 2, 2);
                if (cur->format == 2) { r = p >> 12; g = p >> 7 & 15; b = p >> 1 & 15; } /* RGB565 */
                else { r = p >> 11 & 15; g = p >> 6 & 15; b = p >> 1 & 15; }             /* 0RGB1555 */
            }
            cur->px[y * 320 + x] = (uint16_t)(r | g << 4 | b << 8);
        }
}

/* ---- audio capture ---- */
static void put16(uint8_t *p, unsigned v) { p[0] = (uint8_t)v; p[1] = (uint8_t)(v >> 8); }
static void put32(uint8_t *p, unsigned long v) { put16(p, v & 0xffff); put16(p + 2, v >> 16 & 0xffff); }
static void push(int16_t l, int16_t r) {
    unsigned i = (unsigned)(cur->total++ & (HIST - 1));
    int16_t s[2] = {l, r};
    for (int ch = 0; ch < 2; ++ch) { /* one-pole DC blocker */
        cur->hp_y[ch] = s[ch] - cur->hp_x[ch] + cur->hp_k * cur->hp_y[ch];
        cur->hp_x[ch] = s[ch];
        cur->hist[i][ch] = (float)cur->hp_y[ch];
        cur->dc[ch] += s[ch];
    }
    if (cur->wav) { uint8_t le[4]; put16(le, (uint16_t)l); put16(le + 2, (uint16_t)r); fwrite(le, 1, 4, cur->wav); }
}
static void sample(int16_t l, int16_t r) { push(l, r); }
static size_t batch(const int16_t *d, size_t n) { for (size_t i = 0; i < n; ++i) push(d[2 * i], d[2 * i + 1]); return n; }
static void wav_header(struct core *c) {
    uint8_t h[44];
    unsigned long data = (unsigned long)(c->total * 4), rate = (unsigned long)(c->rate + 0.5);
    memcpy(h, "RIFF", 4); put32(h + 4, 36 + data); memcpy(h + 8, "WAVEfmt ", 8); put32(h + 16, 16);
    put16(h + 20, 1); put16(h + 22, 2); put32(h + 24, rate); put32(h + 28, rate * 4); put16(h + 32, 4);
    put16(h + 34, 16); memcpy(h + 36, "data", 4); put32(h + 40, data);
    fseek(c->wav, 0, SEEK_SET); fwrite(h, 1, sizeof h, c->wav); fseek(c->wav, 0, SEEK_END);
}

/* ---- audio analysis ---- */
static unsigned nbands;
static double edges[NBANDS_MAX + 1];
static double audio_floor = -60, audio_db = 3, audio_shape = 0.25;
struct measure { double level[2]; double band[2][NBANDS_MAX + 1]; };
/* Per-frame audio comparison, judged after the run once the gain is known. */
struct aframe { bool valid; float la[2], lb[2], shape[2], share_a[2], share_b[2]; unsigned char at[2]; };
static int cmp_float(const void *x, const void *y) {
    float a = *(const float *)x, b = *(const float *)y;
    return (a > b) - (a < b);
}

static void init_bands(void) {
    double e = 50;
    edges[0] = e;
    while (e < 16000 && nbands < NBANDS_MAX) {
        double n = e * pow(2, 1.0 / 6);
        if (n < e + 40) n = e + 40;
        e = n > 16000 ? 16000 : n;
        edges[++nbands] = e;
    }
}
static void init_analysis(struct core *c) {
    c->hp_k = exp(-2 * M_PI * HIGHPASS_HZ / c->rate);
    c->win = (unsigned)(WINDOW_S * c->rate + 0.5);
    if (c->win < 64) c->win = 64;
    if (c->win > NFFT_MAX / 2) c->win = NFFT_MAX / 2;
    for (c->nfft = 64; c->nfft < 2 * c->win; c->nfft <<= 1) {} /* zero-padded twice over */
    for (unsigned i = 0; i < c->win; ++i) c->hann[i] = 0.5 - 0.5 * cos(2 * M_PI * (i + 0.5) / c->win);
    for (unsigned k = 0; k <= c->nfft / 2; ++k) {
        double f = k * c->rate / c->nfft;
        c->band_of[k] = -1;
        for (unsigned b = 0; b < nbands; ++b)
            if (f >= edges[b] && f < edges[b + 1]) {
                c->band_of[k] = (int)b;
                c->band_t[k] = (float)((f - edges[b]) / (edges[b + 1] - edges[b]));
                break;
            }
    }
}
static void fft(double *re, double *im, unsigned n) {
    for (unsigned i = 1, j = 0; i < n; ++i) {
        unsigned bit = n >> 1;
        for (; j & bit; bit >>= 1) j ^= bit;
        j ^= bit;
        if (i < j) { double t = re[i]; re[i] = re[j]; re[j] = t; t = im[i]; im[i] = im[j]; im[j] = t; }
    }
    for (unsigned len = 2; len <= n; len <<= 1) {
        double wr = cos(-2 * M_PI / len), wi = sin(-2 * M_PI / len);
        for (unsigned i = 0; i < n; i += len) {
            double cr = 1, ci = 0;
            for (unsigned k = 0; k < len / 2; ++k) {
                unsigned a = i + k, b = a + len / 2;
                double xr = re[b] * cr - im[b] * ci, xi = re[b] * ci + im[b] * cr;
                re[b] = re[a] - xr; im[b] = im[a] - xi;
                re[a] += xr; im[a] += xi;
                double t = cr * wr - ci * wi; ci = cr * wi + ci * wr; cr = t;
            }
        }
    }
}
/* Level and band energies of the last window; false until a window is full. */
static bool measure(const struct core *c, struct measure *m) {
    static double re[NFFT_MAX], im[NFFT_MAX];
    if (c->total < c->win) return false;
    double mean[2] = {0, 0}, sw = 0;
    unsigned long long start = c->total - c->win;
    for (unsigned i = 0; i < c->win; ++i)
        for (int ch = 0; ch < 2; ++ch) mean[ch] += c->hist[(start + i) & (HIST - 1)][ch];
    mean[0] /= c->win; mean[1] /= c->win;
    for (unsigned i = 0; i < c->nfft; ++i) {
        if (i >= c->win) { re[i] = im[i] = 0; continue; }
        const float *s = c->hist[(start + i) & (HIST - 1)];
        double w = c->hann[i], l = (s[0] - mean[0]) * w, r = (s[1] - mean[1]) * w;
        re[i] = l; im[i] = r; sw += w * w;
    }
    fft(re, im, c->nfft); /* left in the real part, right in the imaginary part */
    memset(m->band, 0, sizeof m->band);
    double bp[2] = {0, 0};
    for (unsigned k = 1; k < c->nfft / 2; ++k) {
        int b = c->band_of[k];
        if (b < 0) continue;
        unsigned j = c->nfft - k;
        double lr = (re[k] + re[j]) / 2, li = (im[k] - im[j]) / 2;
        double rr = (im[k] + im[j]) / 2, ri = (re[j] - re[k]) / 2;
        double pl = lr * lr + li * li, pr = rr * rr + ri * ri, u = c->band_t[k];
        /* Fade the lowest band in: with a hard edge at 50 Hz, a loud wave below
         * it leaks into whichever bins each core's rate puts just above. */
        if (b == 0) { pl *= u; pr *= u; }
        bp[0] += pl; bp[1] += pr;
        m->band[0][b] += pl * (1 - u); m->band[0][b + 1] += pl * u;
        m->band[1][b] += pr * (1 - u); m->band[1][b + 1] += pr * u;
    }
    /* Audible-band (50 Hz..16 kHz) RMS via Parseval's theorem, so ultrasonic
     * energy above 16 kHz does not skew level comparisons across sample rates. */
    for (int ch = 0; ch < 2; ++ch)
        m->level[ch] = 10 * log10((2.0 * bp[ch] / c->nfft) / sw / (32768.0 * 32768.0) + 1e-12);
    return true;
}
/* Total variation distance between two band-energy distributions (0..1);
 * *at receives the band whose share differs most. */
static double shape_distance(const double *a, const double *b, unsigned *at) {
    double sa = 0, sb = 0, d = 0, worst = -1;
    for (unsigned i = 0; i <= nbands; ++i) { sa += a[i]; sb += b[i]; }
    *at = 0;
    if (sa <= 0 || sb <= 0) return sa == sb ? 0 : 1;
    for (unsigned i = 0; i <= nbands; ++i) {
        double x = fabs(a[i] / sa - b[i] / sb);
        d += x;
        if (x > worst) { worst = x; *at = i; }
    }
    return d / 2;
}

/* ---- controls ---- */
enum { PB = 0, PY = 1, PSTART = 3, PUP = 4, PDOWN = 5, PLEFT = 6, PRIGHT = 7, PA = 8, PX = 9, PL = 10, PR = 11 };
#define BIT(id) (1u << (id))
enum { SYS_MD, SYS_SMS, SYS_GG, SYS_OFF };
static int controls = SYS_OFF;
static uint64_t seed = 1;
static unsigned pad_now; /* RetroPad buttons held on port 1 this frame */
static unsigned frame_now;

static uint64_t mix64(uint64_t x) {
    x += 0x9e3779b97f4a7c15ull;
    x = (x ^ x >> 30) * 0xbf58476d1ce4e5b9ull;
    x = (x ^ x >> 27) * 0x94d049bb133111ebull;
    return x ^ x >> 31;
}
/* The controller script, a pure function of the frame number. RetroPad ids map
 * the same way in both cores: on the Mega Drive Y/B/A are A/B/C, L/X/R are
 * X/Y/Z and Start is Start; on the Master System and SG-1000 B/A are buttons
 * 1/2 and Start is the console's Pause button; on the Game Gear B/A are 1/2
 * and Start is Start.
 *   frames 1-239     hands off: logos, intros, attract mode;
 *   frames 240-2399  menus: a 6-frame press every 60 frames, cycling through the
 *                    buttons that start a game or confirm a menu entry;
 *   frames 2400-     play: 48-frame segments, each holding a random direction
 *                    (mostly right) while the action buttons pulse at random
 *                    rates; every 1,800 frames Start (Pause) is pressed twice,
 *                    60 frames apart: pause and resume in play, start again
 *                    from a title or game-over screen. */
static unsigned script(int sys, unsigned n) {
    static const unsigned menu[3][6] = {
        {BIT(PSTART), BIT(PSTART), BIT(PA), BIT(PSTART), BIT(PB), BIT(PY)}, /* Mega Drive */
        {BIT(PB), BIT(PB), BIT(PA), BIT(PB), BIT(PA), BIT(PB)},             /* Master System, SG-1000 */
        {BIT(PSTART), BIT(PSTART), BIT(PB), BIT(PSTART), BIT(PA), BIT(PB)}, /* Game Gear */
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
static unsigned pad_for(unsigned n) {
    const char *s = getenv("INPUT");
    if (!s) return script(controls, n);
    unsigned a, b, i, bits = 0;
    int k;
    while (sscanf(s, "%u-%u:%u%n", &a, &b, &i, &k) == 3) {
        if (n >= a && n <= b && i < 16) bits |= 1u << i;
        s += k;
        if (*s == ';') ++s;
    }
    return bits;
}
static void poll(void) {}
/* Light gun aim: a triangle wave over the screen in each axis (periods of 4 and
 * 3 seconds), in libretro screen coordinates (-0x7fff to 0x7fff). */
static int16_t aim(unsigned n, unsigned period) {
    unsigned t = n % period * 2;
    if (t >= period) t = 2 * period - t;
    return (int16_t)((long)t * 0xfffe / period - 0x7fff);
}
static int16_t input(unsigned port, unsigned device, unsigned index, unsigned id) {
    (void)index;
    if (touchscreen && device == 6 && port <= 2) { /* Phaser, Menacer or either Justifier */
        switch (id) {
        case 0: return aim(frame_now, 240);
        case 1: return aim(frame_now, 180);
        case 2: case 3: return pad_now >> PB & 1; /* pressed, one contact */
        default: return 0;
        }
    }
    if (!port && (device & 0xff) == 4) { /* RETRO_DEVICE_LIGHTGUN */
        switch (id) {
        case 2: return pad_now >> PB & 1;     /* trigger: button 1 */
        case 3: return pad_now >> PA & 1;     /* aux A: button 2 */
        case 6: return pad_now >> PSTART & 1; /* start */
        case 13: return aim(frame_now, 240);  /* screen x */
        case 14: return aim(frame_now, 180);  /* screen y */
        default: return 0;                    /* on screen */
        }
    }
    if (port || (device & 0xff) != 1) return 0; /* RETRO_DEVICE_JOYPAD and its subclasses */
    if (id == 256) return (int16_t)pad_now;    /* RETRO_DEVICE_ID_JOYPAD_MASK */
    return id < 16 && (pad_now >> id & 1);
}

/* ---- dumps ---- */
static bool wanted(unsigned n) {
    const char *s = getenv("DUMP");
    while (s && *s) {
        if ((unsigned)strtoul(s, (char **)&s, 10) == n) return true;
        if (*s == ',') ++s;
        else break;
    }
    return false;
}
static void dump(const struct core *c, const char *who, unsigned n) {
    char path[4096];
    snprintf(path, sizeof path, "%s/%s_%u.ppm", getenv("DUMP_DIR") ? getenv("DUMP_DIR") : ".", who, n);
    FILE *f = fopen(path, "wb");
    if (!f) return;
    fprintf(f, "P6 %u %u 255\n", c->w, c->h);
    for (unsigned y = 0; y < c->h && y < 480; ++y)
        for (unsigned x = 0; x < c->w && x < 320; ++x) {
            uint16_t p = c->px[y * 320 + x];
            uint8_t rgb[3] = {(uint8_t)((p & 15) * 17), (uint8_t)((p >> 4 & 15) * 17), (uint8_t)((p >> 8 & 15) * 17)};
            fwrite(rgb, 1, 3, f);
        }
    fclose(f);
    /* The work RAM beside the frame, as the core exposes it. */
    uint8_t *ram = c->mem(2);
    snprintf(path, sizeof path, "%s/%s_%u.ram", getenv("DUMP_DIR") ? getenv("DUMP_DIR") : ".", who, n);
    if (ram && (f = fopen(path, "wb"))) {
        fwrite(ram, 1, c->memsize(2), f);
        fclose(f);
    }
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
    S(av, "retro_get_system_av_info");
    S(set_port, "retro_set_controller_port_device");
    cur = c;
    c->set_env(env); c->set_video((void *)video); c->set_audio((void *)sample);
    c->set_batch((void *)batch); c->set_poll((void *)poll); c->set_input((void *)input);
    c->init();
}

static uint64_t fnv1a(uint64_t h, const void *p, size_t n) {
    const uint8_t *b = p;
    while (n--) { h ^= *b++; h *= 1099511628211ULL; }
    return h;
}

int main(int argc, char **argv) {
    if (argc != 5) { fprintf(stderr, "usage: %s ours.so ref.so rom frames\n", argv[0]); return 2; }
    FILE *f = fopen(argv[3], "rb");
    if (!f) return 2;
    static uint8_t rom[0xa00000];
    size_t len = fread(rom, 1, sizeof rom, f);
    fclose(f);
    unsigned frames = (unsigned)atoi(argv[4]);
    const char *gun_input = getenv("GUN_INPUT");
    touchscreen = gun_input && !strcmp(gun_input, "touchscreen");
    render_mode = getenv("RENDER");
    if (getenv("OPTIONS")) parse_options(getenv("OPTIONS"));
    if (getenv("SYSTEM_DIR")) sysdir = getenv("SYSTEM_DIR");
    struct game_info g = { argv[3], rom, len, NULL };
    /* Our core runs .sms, .gg, .sg and .sc content on the Master System VDP
     * and everything else on the Mega Drive VDP (src/machine.rs). */
    const char *ext = strrchr(argv[3], '.');
    bool ms = ext && (!strcasecmp(ext, ".sms") || !strcasecmp(ext, ".gg") || !strcasecmp(ext, ".sg") || !strcasecmp(ext, ".sc"));
    cores[0].md_levels = !ms;
    const char *ctl = getenv("CONTROLS");
    if (!ctl || !strcmp(ctl, "auto")) controls = !ms ? SYS_MD : !strcasecmp(ext, ".gg") ? SYS_GG : SYS_SMS;
    else controls = !strcmp(ctl, "md") ? SYS_MD : !strcmp(ctl, "sms") ? SYS_SMS : !strcmp(ctl, "gg") ? SYS_GG : SYS_OFF;
    if (getenv("SEED")) seed = strtoull(getenv("SEED"), NULL, 0);
    if (getenv("AUDIO_FLOOR")) audio_floor = atof(getenv("AUDIO_FLOOR"));
    if (getenv("AUDIO_DB")) audio_db = atof(getenv("AUDIO_DB"));
    if (getenv("AUDIO_SHAPE")) audio_shape = atof(getenv("AUDIO_SHAPE"));
    init_bands();
    for (int i = 0; i < 2; ++i) {
        struct core *c = &cores[i];
        open_core(c, argv[1 + i]);
        cur = c;
        if (!c->load(&g)) { fprintf(stderr, "load failed in %s\n", argv[1 + i]); return 2; }
        if (getenv("PORTS")) {
            const char *p = getenv("PORTS");
            for (unsigned port = 0; *p; ++port) {
                char *end;
                unsigned long d = strtoul(p, &end, 0);
                if (end == p) break;
                c->set_port(port, (unsigned)d);
                p = *end == ',' ? end + 1 : end;
            }
        }
        struct av_info av = {0};
        c->av(&av);
        c->rate = av.rate > 0 ? av.rate : 44100;
        init_analysis(c);
        if (getenv("WAV_DIR")) {
            char path[4096];
            snprintf(path, sizeof path, "%s/%s.wav", getenv("WAV_DIR"), i ? "ref" : "ours");
            if ((c->wav = fopen(path, "wb"))) wav_header(c);
        }
    }

    unsigned v_bad = 0, v_first = 0, a_bad = 0, a_first = 0, r_bad = 0, r_first = 0;
    FILE *hlog = getenv("HASH_LOG") ? fopen(getenv("HASH_LOG"), "w") : NULL;
    struct aframe *af = calloc(frames + 1, sizeof *af);
    float *gains = calloc(2 * (size_t)frames + 2, sizeof *gains);
    if (!af || !gains) return 2;
    for (unsigned n = 1; n <= frames; ++n) {
        pad_now = pad_for(n);
        frame_now = n;
        for (int i = 0; i < 2; ++i) { cur = &cores[i]; memset(cur->px, 0, sizeof cur->px); cur->run(); }
        struct core *a = &cores[0], *b = &cores[1];
        if (wanted(n)) { dump(a, "ours", n); dump(b, "ref", n); }

        unsigned diff = 0, first = 0;
        if (a->w != b->w || a->h != b->h) diff = 1;
        else {
            unsigned h = a->h < 480 ? a->h : 480;
            for (unsigned i = 0; i < 320 * h; ++i)
                if (a->px[i] != b->px[i]) { if (!diff) first = i; ++diff; }
        }
        if (diff) {
            if (!v_first) v_first = n;
            if (v_bad++ < 5)
                fprintf(stderr, "frame %u: %ux%u vs %ux%u, %u pixels differ (first at %u,%u)\n",
                        n, a->w, a->h, b->w, b->h, diff, first % 320, first / 320);
        }

        struct measure ma, mb;
        if (measure(a, &ma) && measure(b, &mb)) {
            struct aframe *x = &af[n];
            x->valid = true;
            for (int ch = 0; ch < 2; ++ch) {
                unsigned at = 0;
                double sa = 0, sb = 0;
                for (unsigned k = 0; k <= nbands; ++k) { sa += ma.band[ch][k]; sb += mb.band[ch][k]; }
                x->la[ch] = (float)ma.level[ch]; x->lb[ch] = (float)mb.level[ch];
                x->shape[ch] = (float)shape_distance(ma.band[ch], mb.band[ch], &at);
                x->at[ch] = (unsigned char)at;
                x->share_a[ch] = (float)(sa > 0 ? ma.band[ch][at] / sa : 0);
                x->share_b[ch] = (float)(sb > 0 ? mb.band[ch][at] / sb : 0);
            }
        }

        uint8_t *ra = a->mem(2), *rb = b->mem(2);
        size_t ram = a->memsize(2) < b->memsize(2) ? a->memsize(2) : b->memsize(2);
        if (ra && rb && memcmp(ra, rb, ram)) {
            if (!r_first) r_first = n;
            if (r_bad++ < 5) {
                unsigned i = 0, count = 0, last = 0; while (ra[i] == rb[i]) ++i;
                for (size_t k = 0; k < ram; ++k) if (ra[k] != rb[k]) { ++count; last = (unsigned)k; }
                fprintf(stderr, "frame %u: RAM differs at RA $%04X (%02X vs %02X), %u bytes up to $%04X\n",
                        n, i, ra[i], rb[i], count, last);
            }
        }
        if (hlog) {
            uint64_t h[2];
            for (int i = 0; i < 2; ++i) {
                struct core *c = &cores[i];
                h[i] = fnv1a(fnv1a(14695981039346656037ULL, c->px, sizeof c->px), c->mem(2), c->mem(2) ? c->memsize(2) : 0);
            }
            fprintf(hlog, "%u %016llx %016llx\n", n, (unsigned long long)h[0], (unsigned long long)h[1]);
        }
    }
    if (hlog) fclose(hlog);
    for (int i = 0; i < 2; ++i) if (cores[i].wav) { wav_header(&cores[i]); fclose(cores[i].wav); }

    /* Audio: the median level difference where both are audible is the gain;
     * then each frame is judged with our level corrected by it. */
    size_t ng = 0;
    for (unsigned n = 1; n <= frames; ++n)
        for (int ch = 0; ch < 2; ++ch)
            if (af[n].valid && af[n].la[ch] >= audio_floor && af[n].lb[ch] >= audio_floor) gains[ng++] = af[n].la[ch] - af[n].lb[ch];
    qsort(gains, ng, sizeof *gains, cmp_float);
    double gain = ng ? gains[ng / 2] : 0;
    FILE *log = getenv("AUDIO_LOG") ? fopen(getenv("AUDIO_LOG"), "w") : NULL;
    static const char *side[2] = {"left", "right"};
    for (unsigned n = 1; n <= frames; ++n) {
        const struct aframe *x = &af[n];
        if (!x->valid) continue;
        bool bad = false;
        for (int ch = 0; ch < 2; ++ch) {
            double la = x->la[ch] - gain, lb = x->lb[ch];
            if (log) fprintf(log, "%u %d %.2f %.2f %.3f\n", n, ch, la, lb, x->shape[ch]);
            if (la < audio_floor && lb < audio_floor) continue;
            double ca = la < audio_floor - 10 ? audio_floor - 10 : la, cb = lb < audio_floor - 10 ? audio_floor - 10 : lb;
            bool both = la >= audio_floor && lb >= audio_floor;
            if (fabs(ca - cb) <= audio_db && !(both && x->shape[ch] > audio_shape)) continue;
            if (!bad && a_bad < 5)
                fprintf(stderr, "frame %u: audio %s %.1f vs %.1f dBFS after the gain, spectra %.0f%% apart "
                        "(around %.0f Hz: %.0f%% vs %.0f%% of the energy)\n", n, side[ch], la, lb, x->shape[ch] * 100.0,
                        edges[x->at[ch]], x->share_a[ch] * 100.0, x->share_b[ch] * 100.0);
            bad = true;
        }
        if (bad) { if (!a_first) a_first = n; ++a_bad; }
    }
    if (log) fclose(log);
    char level[32] = "-";
    if (ng) snprintf(level, sizeof level, "%.1f", gain);
    for (int i = 0; i < 2; ++i)
        if (cores[i].total)
            fprintf(stderr, "%s audio: %.0f Hz, DC offset %.0f/%.0f (left/right mean)\n", i ? "ref" : "ours", cores[i].rate,
                    cores[i].dc[0] / cores[i].total, cores[i].dc[1] / cores[i].total);
    fprintf(stderr, "%s: %u frames; video %u differ (first %u); audio %u differ (first %u), gain %s dB; "
            "RAM %u differ (first %u)\n", argv[3], frames, v_bad, v_first, a_bad, a_first, level, r_bad, r_first);
    printf("%s\t%u\t%u\t%u\t%u\t%u\t%u\t%u\t%s\n", argv[3], frames, v_bad, v_first, a_bad, a_first, r_bad, r_first, level);
    return v_bad || a_bad || r_bad;
}
