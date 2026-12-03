/* RetroAchievements for the Blastcore player, built on rcheevos rc_client.
 * The host performs HTTP and shows notifications: everything rc_client asks
 * of it is queued as JSON messages; `notify` fires (on any thread) when the
 * queue becomes non-empty and the host drains it with sega_ra_poll.
 *   {"kind":"http","id":N,"url":"...","post":"...","type":"..."}
 *   {"kind":"login"|"game","ok":true|false,"error":"..."}
 *   {"kind":"event","type":N,"id":N,"title":"...","description":"...",
 *    "points":N,"badge":"url"}   (type = RC_CLIENT_EVENT_*)
 * Answer each http message with sega_ra_http_response. */
#ifndef SEGA_RA_H
#define SEGA_RA_H
#include "sega_player.h"
#ifdef __cplusplus
extern "C" {
#endif
typedef struct sega_ra sega_ra;
sega_ra* sega_ra_create(void (*notify)(void));
void sega_ra_destroy(sega_ra* ra);
char* sega_ra_poll(sega_ra* ra);
void sega_ra_free(char* message);
void sega_ra_http_response(sega_ra* ra, int64_t id, int status, const char* body, size_t len);
/* Override the RA host (tests use a local mock); null restores the default. */
void sega_ra_set_host(sega_ra* ra, const char* host);
/* rc_client's User-Agent clause; prefix it with "App/1.0 ". */
size_t sega_ra_user_agent(sega_ra* ra, char* buffer, size_t size);
void sega_ra_set_hardcore(sega_ra* ra, bool enabled);
bool sega_ra_hardcore(sega_ra* ra);
void sega_ra_login_password(sega_ra* ra, const char* user, const char* password);
void sega_ra_login_token(sega_ra* ra, const char* user, const char* token);
void sega_ra_logout(sega_ra* ra);
/* JSON {"user","display","token","score"} or null when logged out; free it. */
char* sega_ra_user(sega_ra* ra);
/* Attach to a player (frame hook) and identify `content` by its RA hash. */
void sega_ra_load_game(sega_ra* ra, smp_player* player, const char* content);
void sega_ra_unload_game(sega_ra* ra);
/* JSON {"id","title","badge","achievements":[{"id","title","description",
 * "points","unlocked","badge"}]} or null; free it. */
char* sega_ra_game(sega_ra* ra);
/* Call ~once a second while emulation is paused. */
void sega_ra_idle(sega_ra* ra);
void sega_ra_reset(sega_ra* ra);
/* Achievement progress to store beside a save state (rc_client_*_progress). */
size_t sega_ra_progress_size(sega_ra* ra);
bool sega_ra_save_progress(sega_ra* ra, uint8_t* buffer, size_t size);
bool sega_ra_load_progress(sega_ra* ra, const uint8_t* buffer, size_t size);
#ifdef __cplusplus
}
#endif
#endif
