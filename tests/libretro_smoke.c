/* Independent minimal libretro v1 frontend smoke test (no external headers).
 * dlopens the core, resolves and calls all 25 entry points, plays the authored
 * tests/roms/genesis_smoke.bin and checks video, audio, input, memory and
 * save states through the C ABI.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <dlfcn.h>
#endif

typedef bool (*environment_cb)(unsigned, void *);
typedef void (*video_cb)(const void *, unsigned, unsigned, size_t);
typedef void (*audio_cb)(int16_t, int16_t);
typedef size_t (*batch_cb)(const int16_t *, size_t);
typedef void (*poll_cb)(void);
typedef int16_t (*input_cb)(unsigned, unsigned, unsigned, unsigned);

struct system_info {
    const char *library_name, *library_version, *valid_extensions;
    bool need_fullpath, block_extract;
};
struct geometry { unsigned base_width, base_height, max_width, max_height; float aspect_ratio; };
struct timing { double fps, sample_rate; };
struct av_info { struct geometry geometry; struct timing timing; };
struct game_info { const char *path; const void *data; size_t size; const char *meta; };

#define API_FUNCTIONS(X) \
    X(void, retro_set_environment, (environment_cb)) \
    X(void, retro_set_video_refresh, (video_cb)) \
    X(void, retro_set_audio_sample, (audio_cb)) \
    X(void, retro_set_audio_sample_batch, (batch_cb)) \
    X(void, retro_set_input_poll, (poll_cb)) \
    X(void, retro_set_input_state, (input_cb)) \
    X(void, retro_init, (void)) \
    X(void, retro_deinit, (void)) \
    X(unsigned, retro_api_version, (void)) \
    X(void, retro_get_system_info, (struct system_info *)) \
    X(void, retro_get_system_av_info, (struct av_info *)) \
    X(void, retro_set_controller_port_device, (unsigned, unsigned)) \
    X(void, retro_reset, (void)) \
    X(void, retro_run, (void)) \
    X(size_t, retro_serialize_size, (void)) \
    X(bool, retro_serialize, (void *, size_t)) \
    X(bool, retro_unserialize, (const void *, size_t)) \
    X(void, retro_cheat_reset, (void)) \
    X(void, retro_cheat_set, (unsigned, bool, const char *)) \
    X(bool, retro_load_game, (const struct game_info *)) \
    X(bool, retro_load_game_special, (unsigned, const struct game_info *, size_t)) \
    X(void, retro_unload_game, (void)) \
    X(unsigned, retro_get_region, (void)) \
    X(void *, retro_get_memory_data, (unsigned)) \
    X(size_t, retro_get_memory_size, (unsigned))

#define DECLARE(ret, name, args) ret (*name) args;
static struct { API_FUNCTIONS(DECLARE) } api;
#undef DECLARE

enum { SET_PIXEL_FORMAT = 10, SET_SUPPORT_ACHIEVEMENTS = 0x1002a, SAVE_RAM = 0, SYSTEM_RAM = 2 };
static unsigned failures, videos, achievements_true, pressed_id = 99, input_calls;
static uint64_t audio_frames, loud_samples;
static uint32_t pixel_00, pixel_08, last_width;
static int format = -1;

static void check(bool ok, const char *expression, int line) {
    if (!ok) { fprintf(stderr, "FAIL line %d: %s\n", line, expression); ++failures; }
}
#define CHECK(expr) check(!!(expr), #expr, __LINE__)
#define REQUIRE(expr) do { CHECK(expr); if (failures) return EXIT_FAILURE; } while (0)

static bool environment(unsigned cmd, void *data) {
    if (cmd == SET_PIXEL_FORMAT) { format = *(int *)data; return format == 1; }
    if (cmd == SET_SUPPORT_ACHIEVEMENTS && *(bool *)data) ++achievements_true;
    return true;
}
static void video(const void *data, unsigned w, unsigned h, size_t pitch) {
    ++videos; last_width = w;
    if (data && h >= 1 && pitch >= w * 4) {
        memcpy(&pixel_00, data, 4);
        memcpy(&pixel_08, (const uint8_t *)data + 8 * 4, 4);
    }
}
static size_t batch(const int16_t *d, size_t n) {
    for (size_t i = 0; i < n * 2; ++i) loud_samples += d[i] != 0;
    audio_frames += n;
    return n;
}
static void sample(int16_t l, int16_t r) { (void)l; (void)r; ++audio_frames; }
static void poll(void) {}
static int16_t input(unsigned port, unsigned dev, unsigned idx, unsigned id) {
    (void)idx;
    ++input_calls;
    if (dev != 1 || port || pressed_id >= 16) return 0;
    return id == 256 ? (int16_t)(1u << pressed_id) : id == pressed_id;
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "Usage: %s core.so tests/roms/genesis_smoke.bin\n", argv[0]);
        return EXIT_FAILURE;
    }
#ifdef _WIN32
    HMODULE library = LoadLibraryA(argv[1]);
    if (!library) { fprintf(stderr, "LoadLibrary: %lu\n", GetLastError()); return EXIT_FAILURE; }
#define LOOKUP(name) FARPROC symbol = GetProcAddress(library, name)
#else
    void *library = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!library) { fprintf(stderr, "dlopen: %s\n", dlerror()); return EXIT_FAILURE; }
#define LOOKUP(name) void *symbol = dlsym(library, name)
#endif
    unsigned resolved = 0;
#define RESOLVE(ret, name, args) do { \
        LOOKUP(#name); \
        if (!symbol) { fprintf(stderr, "Missing %s\n", #name); return EXIT_FAILURE; } \
        memcpy(&api.name, &symbol, sizeof(symbol)); \
        ++resolved; \
    } while (0);
    API_FUNCTIONS(RESOLVE)
#undef RESOLVE
#undef LOOKUP
    REQUIRE(resolved == 25 && api.retro_api_version() == 1);

    static uint8_t rom[1 << 20];
    FILE *f = fopen(argv[2], "rb");
    REQUIRE(f != NULL);
    size_t rom_size = fread(rom, 1, sizeof(rom), f);
    fclose(f);
    struct game_info game = { NULL, rom, rom_size, NULL };

    struct system_info info;
    api.retro_get_system_info(&info);
    CHECK(strcmp(info.library_name, "Blastcore") == 0 && !info.need_fullpath);
    const char *version = getenv("EXPECTED_CORE_VERSION");
    if (version) CHECK(info.library_version && strcmp(info.library_version, version) == 0);
    const char *extensions = getenv("EXPECTED_CORE_EXTENSIONS");
    if (extensions) CHECK(info.valid_extensions && strcmp(info.valid_extensions, extensions) == 0);
    CHECK(info.valid_extensions != NULL && strstr(info.valid_extensions, "m3u") != NULL);
    api.retro_set_environment(environment);
    api.retro_set_video_refresh(video);
    api.retro_set_audio_sample(sample);
    api.retro_set_audio_sample_batch(batch);
    api.retro_set_input_poll(poll);
    api.retro_set_input_state(input);
    CHECK(!api.retro_load_game(&game)); /* init first */
    api.retro_init();
    REQUIRE(api.retro_load_game(&game));
    memset(rom, 0, sizeof(rom)); /* ROM must have been copied. */
    CHECK(format == 1 && achievements_true >= 2);
    struct av_info av;
    api.retro_get_system_av_info(&av);
    CHECK(av.geometry.max_width == 640 && av.geometry.max_height == 240);
    CHECK(av.timing.fps > 59.9 && av.timing.fps < 59.95);
    CHECK(av.timing.sample_rate > 53266 && av.timing.sample_rate < 53268);

    for (unsigned i = 0; i < 60; ++i) api.retro_run();
    CHECK(videos == 60 && last_width == 320);
    CHECK(input_calls == 2 * videos); /* GET_INPUT_BITMASKS, two pads */
    CHECK((pixel_00 & 0xffffff) == 0xff0000 && (pixel_08 & 0xffffff) == 0x00ff00);
    CHECK(audio_frames > 53000 && audio_frames < 53500 && loud_samples > 0);
    uint8_t *ram = api.retro_get_memory_data(SYSTEM_RAM);
    REQUIRE(ram && api.retro_get_memory_size(SYSTEM_RAM) == 65536);
    CHECK(api.retro_get_memory_data(SAVE_RAM) && api.retro_get_memory_size(SAVE_RAM) == 65536);
    unsigned vblanks = ram[0] | ram[1] << 8;
    CHECK(vblanks >= 58 && vblanks <= 60);
    CHECK(api.retro_get_region() == 0);

    pressed_id = 3; /* Start */
    api.retro_run(); api.retro_run();
    CHECK((ram[3] & 0x3f) == 0x13);
    pressed_id = 99;

    size_t size = api.retro_serialize_size();
    uint8_t *state = malloc(size), *ram_after = malloc(65536);
    REQUIRE(state && ram_after && size > 65536);
    CHECK(api.retro_serialize(state, size));
    for (unsigned i = 0; i < 5; ++i) api.retro_run();
    memcpy(ram_after, ram, 65536);
    CHECK(api.retro_unserialize(state, size));
    CHECK(api.retro_get_memory_data(SYSTEM_RAM) == ram);
    for (unsigned i = 0; i < 5; ++i) api.retro_run();
    CHECK(memcmp(ram, ram_after, 65536) == 0);
    CHECK(!api.retro_unserialize(state, size - 1));

    api.retro_set_audio_sample_batch(NULL);
    uint64_t before = audio_frames;
    api.retro_run();
    CHECK(audio_frames - before > 880 && audio_frames - before < 900);
    api.retro_reset(); api.retro_run();
    CHECK(api.retro_get_memory_data(SYSTEM_RAM) == ram);
    api.retro_cheat_reset(); api.retro_cheat_set(0, true, "x");
    api.retro_set_controller_port_device(0, 1);
    CHECK(!api.retro_load_game_special(0, NULL, 0));
    CHECK(api.retro_get_memory_data(SYSTEM_RAM) == NULL);
    api.retro_unload_game();
    api.retro_deinit();
    free(state); free(ram_after);
#ifdef _WIN32
    CHECK(FreeLibrary(library));
#else
    CHECK(dlclose(library) == 0);
#endif
    if (failures) { fprintf(stderr, "%u libretro checks failed\n", failures); return EXIT_FAILURE; }
    printf("PASS: 25 symbols; smoke ROM video/audio/input/RAM/SRAM/save state through the C ABI; "
           "achievements advertised.\n");
    return EXIT_SUCCESS;
}
