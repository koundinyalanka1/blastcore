/* Offline end-to-end RetroAchievements check of the player + sega_ra glue:
 * a mock RA server answers rc_client's requests (login, achievement set,
 * session, award) while the threaded player runs the authored smoke ROM.
 * Usage: ra_client_check <content> */
#include "sega_ra.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures;
#define CHECK(c) do { if (!(c)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #c); failures++; } } while (0)

static const char* patch =
    "{\"Success\":true,\"GameId\":1234,\"Title\":\"Smoke Test\",\"ConsoleId\":1,"
    "\"ImageIconUrl\":\"http://server/Images/1.png\",\"RichPresenceGameId\":1234,"
    "\"RichPresencePatch\":\"\",\"Sets\":[{\"AchievementSetId\":1,\"GameId\":1234,\"Title\":null,"
    "\"Type\":\"core\",\"ImageIconUrl\":\"http://server/Images/1.png\",\"Achievements\":["
    "{\"ID\":5501,\"Title\":\"Thirty frames\",\"Description\":\"VBlank counter reaches 30\","
    "\"Flags\":3,\"Points\":5,\"MemAddr\":\"0xH0000>=30\",\"Author\":\"test\",\"BadgeName\":\"00001\","
    "\"Created\":1,\"Modified\":1}],\"Leaderboards\":[]}]}";

static int logged_in, game_loaded, awarded_request, triggered;
static char last_hash[64];

static const char* field(const char* json, const char* key, char* out, size_t n) {
    char pat[32];
    snprintf(pat, sizeof pat, "\"%s\":", key);
    const char* p = strstr(json, pat);
    if (!p) return NULL;
    p += strlen(pat);
    if (*p == '"') p++;
    size_t i = 0;
    while (*p && *p != '"' && *p != ',' && *p != '}' && i + 1 < n) out[i++] = *p++;
    out[i] = 0;
    return out;
}

static void serve(sega_ra* ra, const char* m) {
    char id[32], post[512] = "";
    field(m, "id", id, sizeof id);
    const char* p = strstr(m, "\"post\":\"");
    if (p) {
        p += 8;
        size_t i = 0;
        while (*p && *p != '"' && i + 1 < sizeof post) post[i++] = *p++;
        post[i] = 0;
    }
    const char* body = "{\"Success\":true}";
    if (strstr(post, "r=login2")) {
        body = "{\"Success\":true,\"User\":\"Tester\",\"Token\":\"T0K3N\",\"Score\":10,"
               "\"SoftcoreScore\":5,\"Messages\":0,\"Permissions\":1,\"AccountType\":\"Registered\"}";
    } else if (strstr(post, "r=achievementsets")) {
        const char* h = strstr(post, "m=");
        if (h) sscanf(h + 2, "%32[0-9a-f]", last_hash);
        body = patch;
    } else if (strstr(post, "r=gameid")) {
        body = "{\"Success\":true,\"GameID\":1234}";
    } else if (strstr(post, "r=startsession")) {
        body = "{\"Success\":true,\"Unlocks\":[],\"HardcoreUnlocks\":[],\"ServerNow\":1700000000}";
    } else if (strstr(post, "r=awardachievement") && strstr(post, "a=5501")) {
        awarded_request++;
        body = "{\"Success\":true,\"Score\":10,\"SoftcoreScore\":10,\"AchievementID\":5501,"
               "\"AchievementsRemaining\":0}";
    }
    sega_ra_http_response(ra, atoll(id), 200, body, strlen(body));
}

static void drain(sega_ra* ra) {
    char* m;
    while ((m = sega_ra_poll(ra))) {
        char v[64];
        if (strstr(m, "\"kind\":\"http\"")) serve(ra, m);
        else if (strstr(m, "\"kind\":\"login\"")) logged_in = strstr(m, "\"ok\":true") ? 1 : -1;
        else if (strstr(m, "\"kind\":\"game\"")) game_loaded = strstr(m, "\"ok\":true") ? 1 : -1;
        else if (strstr(m, "\"kind\":\"event\"") && field(m, "type", v, sizeof v) && atoi(v) == 1 &&
                 strstr(m, "\"id\":5501")) {
            triggered = (int)smp_frame_count(NULL) + 1;
            printf("event: %s\n", m);
        }
        sega_ra_free(m);
    }
}

static void wait_for(sega_ra* ra, int* flag) {
    for (int i = 0; i < 1000 && !*flag; i++) {
        drain(ra);
        nanosleep(&(struct timespec){0, 10000000}, NULL);
    }
}

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    sega_ra* ra = sega_ra_create(NULL);
    sega_ra_set_hardcore(ra, false);
    sega_ra_login_password(ra, "Tester", "pa$$word");
    wait_for(ra, &logged_in);
    CHECK(logged_in == 1);
    char* user = sega_ra_user(ra);
    CHECK(user && strstr(user, "\"token\":\"T0K3N\""));
    sega_ra_free(user);

    smp_player* p = smp_open(argv[1], ".", NULL);
    CHECK(p != NULL);
    if (!p) return 1;
    CHECK(smp_console_id(p) == 1);
    sega_ra_load_game(ra, p, argv[1]);
    wait_for(ra, &game_loaded);
    CHECK(game_loaded == 1);
    smp_set_fast_forward(p, true);
    smp_start(p);
    wait_for(ra, &triggered);
    for (int i = 0; i < 100 && !awarded_request; i++) {
        drain(ra);
        nanosleep(&(struct timespec){0, 10000000}, NULL);
    }
    uint64_t frames = smp_frame_count(p);
    CHECK(triggered);
    CHECK(awarded_request == 1);
    char* game = sega_ra_game(ra);
    CHECK(game && strstr(game, "\"title\":\"Smoke Test\"") && strstr(game, "\"unlocked\":true"));
    sega_ra_free(game);
    size_t size = sega_ra_progress_size(ra);
    uint8_t* progress = malloc(size);
    CHECK(size > 0 && sega_ra_save_progress(ra, progress, size));
    CHECK(sega_ra_load_progress(ra, progress, size));
    free(progress);
    sega_ra_unload_game(ra);
    smp_close(p);
    sega_ra_destroy(ra);
    if (failures) return 1;
    printf("PASS: rc_client login, game %s identified, achievement 5501 unlocked and awarded "
           "while the threaded player ran (%llu frames)\n", last_hash, (unsigned long long)frames);
    return 0;
}
