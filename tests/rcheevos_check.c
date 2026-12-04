/* Offline RetroAchievements check: dlopen the core like a frontend, hash the
 * content and map its memory with rcheevos (the code RetroArch uses), then
 * award a local achievement on the authored smoke ROM's VBlank counter.
 * Usage: rcheevos_check core.so content md|sms|gg|sg|scd [system_dir]
 * Build and run: scripts/check-rcheevos.sh
 */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "rc_libretro.h"
#include "rc_runtime.h"
#include "rc_consoles.h"
#include "rc_hash.h"

static void *(*get_data)(unsigned);
static size_t (*get_size)(unsigned);
static rc_libretro_memory_regions_t regions;
static unsigned triggered, failures;
static const char *system_dir = ".";
static struct retro_memory_descriptor descs[16];
static struct retro_memory_map mmap_copy = { descs, 0 };

static void RC_CCONV info(uint32_t id, rc_libretro_core_memory_info_t *out) {
    out->data = get_data(id);
    out->size = get_size(id);
}
static uint32_t RC_CCONV peek(uint32_t a, uint8_t *buf, uint32_t n, void *ud) {
    (void)ud;
    return rc_libretro_memory_read(&regions, a, buf, n);
}
static void RC_CCONV event(const rc_runtime_event_t *e) {
    if (e->type == RC_RUNTIME_EVENT_ACHIEVEMENT_TRIGGERED && e->id == 1) ++triggered;
}
static bool env(unsigned cmd, void *data) {
    if (cmd == RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY) {
        *(const char **)data = system_dir;
    } else if (cmd == RETRO_ENVIRONMENT_SET_MEMORY_MAPS) {
        const struct retro_memory_map *m = data;
        mmap_copy.num_descriptors = m->num_descriptors < 16 ? m->num_descriptors : 16;
        memcpy(descs, m->descriptors, mmap_copy.num_descriptors * sizeof *descs);
    } else if (cmd == RETRO_ENVIRONMENT_GET_VARIABLE) {
        return false;
    }
    return true;
}
static void video(const void *d, unsigned w, unsigned h, size_t p) { (void)d; (void)w; (void)h; (void)p; }
static size_t batch(const int16_t *d, size_t n) { (void)d; return n; }
static void poll(void) {}
static int16_t input(unsigned a, unsigned b, unsigned c, unsigned d) { (void)a; (void)b; (void)c; (void)d; return 0; }
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x); ++failures; } } while (0)
#define SYM(name) (dlsym(lib, #name) ? dlsym(lib, #name) : (fprintf(stderr, "missing " #name "\n"), exit(1), NULL))

struct target {
    const char *key, *name;
    uint32_t console, ram_size, total;
    const char *trigger;
    unsigned lo, hi;
};
/* RA layouts as Genesis Plus GX exposes them. The Master System counter starts
 * from the $A8 the BIOS leaves at $C000; the Sega CD boot program's sub CPU
 * writes $CAFE that the main CPU copies to $FF0010 (RA $0010 = $FE, $0011 = $CA). */
static const struct target targets[] = {
    { "md", "Mega Drive", RC_CONSOLE_MEGA_DRIVE, 0x10000, 0x20000, "0xH0000>=30", 30, 33 },
    { "sms", "Master System", RC_CONSOLE_MASTER_SYSTEM, 0x2000, 0xa000, "0xH0000>=198", 30, 33 },
    { "gg", "Game Gear", RC_CONSOLE_GAME_GEAR, 0x2000, 0xa000, "0xH0000>=30", 30, 33 },
    { "sg", "SG-1000", RC_CONSOLE_SG1000, 0x400, 0, "0xH0000>=30", 30, 33 },
    { "scd", "Sega CD", RC_CONSOLE_SEGA_CD, 0x10000, 0xb0000, "0xH0011=202_0xH0000>=30", 30, 40 },
};

int main(int argc, char **argv) {
    if (argc < 4 || argc > 5) { fprintf(stderr, "usage: %s core.so content md|sms|gg|sg|scd [system_dir]\n", argv[0]); return 1; }
    const struct target *t = NULL;
    for (size_t i = 0; i < sizeof targets / sizeof *targets; ++i)
        if (!strcmp(argv[3], targets[i].key)) t = &targets[i];
    if (!t) { fprintf(stderr, "unknown system %s\n", argv[3]); return 1; }
    bool cd = t->console == RC_CONSOLE_SEGA_CD;
    if (argc == 5) system_dir = argv[4];
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    static uint8_t rom[1 << 16];
    size_t len = 0;
    if (!cd) {
        FILE *f = fopen(argv[2], "rb");
        if (!f) return 1;
        len = fread(rom, 1, sizeof(rom), f);
        fclose(f);
    }

    void (*set_env)(retro_environment_t), (*set_video)(retro_video_refresh_t);
    void (*set_batch)(retro_audio_sample_batch_t), (*set_poll)(retro_input_poll_t);
    void (*set_input)(retro_input_state_t), (*init)(void), (*run)(void), (*deinit)(void);
    bool (*load)(const struct retro_game_info *);
    *(void **)&set_env = SYM(retro_set_environment);
    *(void **)&set_video = SYM(retro_set_video_refresh);
    *(void **)&set_batch = SYM(retro_set_audio_sample_batch);
    *(void **)&set_poll = SYM(retro_set_input_poll);
    *(void **)&set_input = SYM(retro_set_input_state);
    *(void **)&init = SYM(retro_init);
    *(void **)&run = SYM(retro_run);
    *(void **)&deinit = SYM(retro_deinit);
    *(void **)&load = SYM(retro_load_game);
    *(void **)&get_data = SYM(retro_get_memory_data);
    *(void **)&get_size = SYM(retro_get_memory_size);
    set_env(env); set_video(video); set_batch(batch); set_poll(poll); set_input(input);
    init();
    struct retro_game_info game = { argv[2], cd ? NULL : rom, len, NULL };
    CHECK(load(&game));

    char hash[33] = "";
    if (cd) {
        rc_hash_init_default_cdreader();
        CHECK(rc_hash_generate_from_file(hash, t->console, argv[2]));
    } else {
        CHECK(rc_hash_generate_from_buffer(hash, t->console, rom, len));
    }

    CHECK(rc_libretro_memory_init(&regions, mmap_copy.num_descriptors ? &mmap_copy : NULL, info, t->console));
    if (t->total) CHECK(regions.total_size == t->total);
    uint8_t *ram = get_data(RETRO_MEMORY_SYSTEM_RAM);
    uint8_t *sram = get_data(RETRO_MEMORY_SAVE_RAM);
    CHECK(get_size(RETRO_MEMORY_SYSTEM_RAM) == t->ram_size);
    CHECK(rc_libretro_memory_find(&regions, 0x0000) == ram);
    CHECK(rc_libretro_memory_find(&regions, t->ram_size - 1) == ram + t->ram_size - 1);
    if (t->total > t->ram_size && !cd) CHECK(sram && rc_libretro_memory_find(&regions, t->ram_size) == sram);
    if (cd) {
        CHECK(rc_libretro_memory_find(&regions, 0x010000) == (uint8_t *)descs[1].ptr);
        CHECK(rc_libretro_memory_find(&regions, 0x090000) == (uint8_t *)descs[2].ptr);
    }

    rc_runtime_t runtime;
    rc_runtime_init(&runtime);
    CHECK(rc_runtime_activate_achievement(&runtime, 1, t->trigger, NULL, 0) == RC_OK);
    unsigned frame_awarded = 0;
    for (unsigned i = 1; i <= 60; ++i) {
        run();
        rc_runtime_do_frame(&runtime, event, peek, NULL, NULL);
        if (triggered && !frame_awarded) frame_awarded = i;
    }
    uint8_t lo = 0;
    CHECK(rc_libretro_memory_read(&regions, 0, &lo, 1) == 1 && lo == ram[0]);
    if (cd) {
        /* The BIOS copied the boot program into PRG-RAM, visible at RA $010000. */
        uint8_t prg[0x800] = {0};
        unsigned nonzero = 0;
        CHECK(rc_libretro_memory_read(&regions, 0x010000, prg, sizeof prg) == sizeof prg);
        for (size_t i = 0; i < sizeof prg; ++i) nonzero += prg[i] != 0;
        CHECK(nonzero > 0);
    }
    CHECK(triggered == 1);
    CHECK(frame_awarded >= t->lo && frame_awarded <= t->hi);
    rc_runtime_destroy(&runtime);
    unsigned mapped = regions.total_size;
    rc_libretro_memory_destroy(&regions);
    deinit();
    dlclose(lib);
    if (failures) return 1;
    printf("PASS: rcheevos %s map ($%X RAM, $%X bytes mapped), hash %s, "
           "achievement awarded on frame %u\n", t->name, t->ram_size, mapped, hash, frame_awarded);
    return 0;
}
