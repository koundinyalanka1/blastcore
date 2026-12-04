/* See sega_ra.h. */
#include "sega_ra.h"
#include "rc_client.h"
#include "rc_hash.h"
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct msg { struct msg* next; char* text; } msg;
typedef struct req {
    struct req* next;
    int64_t id;
    rc_client_server_callback_t callback;
    void* data;
} req;

struct sega_ra {
    rc_client_t* client;
    void (*notify)(void);
    pthread_mutex_t lock;
    msg *head, *tail;
    req* pending;
    int64_t next_id;
    smp_player* player;
};

/* Growable string with JSON escaping. */
typedef struct { char* s; size_t n, cap; } buf;

static void put(buf* b, const char* s, size_t n) {
    if (b->n + n + 1 > b->cap) {
        b->cap = (b->n + n + 1) * 2;
        b->s = realloc(b->s, b->cap);
    }
    memcpy(b->s + b->n, s, n);
    b->n += n;
    b->s[b->n] = 0;
}

static void putf(buf* b, const char* fmt, ...) {
    char tmp[64];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(tmp, sizeof tmp, fmt, ap);
    va_end(ap);
    put(b, tmp, n < (int)sizeof tmp ? (size_t)n : sizeof tmp - 1);
}

static void str(buf* b, const char* key, const char* v) {
    putf(b, "\"%s\":", key);
    if (!v) { put(b, "null", 4); return; }
    put(b, "\"", 1);
    for (; *v; v++) {
        unsigned char c = (unsigned char)*v;
        if (c == '"' || c == '\\') { put(b, "\\", 1); put(b, v, 1); }
        else if (c < 0x20) putf(b, "\\u%04x", c);
        else put(b, v, 1);
    }
    put(b, "\"", 1);
}

static void push(sega_ra* ra, buf* b) {
    msg* m = calloc(1, sizeof *m);
    m->text = b->s;
    pthread_mutex_lock(&ra->lock);
    int was_empty = !ra->head;
    if (ra->tail) ra->tail->next = m; else ra->head = m;
    ra->tail = m;
    pthread_mutex_unlock(&ra->lock);
    if (was_empty && ra->notify) ra->notify();
}

static uint32_t read_memory(uint32_t address, uint8_t* buffer, uint32_t n, rc_client_t* client) {
    sega_ra* ra = rc_client_get_userdata(client);
    return ra->player ? smp_read_memory(ra->player, address, buffer, n) : 0;
}

static void server_call(const rc_api_request_t* request, rc_client_server_callback_t callback,
                        void* data, rc_client_t* client) {
    sega_ra* ra = rc_client_get_userdata(client);
    req* r = calloc(1, sizeof *r);
    r->callback = callback;
    r->data = data;
    pthread_mutex_lock(&ra->lock);
    r->id = ++ra->next_id;
    r->next = ra->pending;
    ra->pending = r;
    pthread_mutex_unlock(&ra->lock);
    buf b = {0};
    putf(&b, "{\"kind\":\"http\",\"id\":%lld,", (long long)r->id);
    str(&b, "url", request->url);
    put(&b, ",", 1);
    str(&b, "post", request->post_data);
    put(&b, ",", 1);
    str(&b, "type", request->content_type);
    put(&b, "}", 1);
    push(ra, &b);
}

static void event_handler(const rc_client_event_t* e, rc_client_t* client) {
    sega_ra* ra = rc_client_get_userdata(client);
    buf b = {0};
    putf(&b, "{\"kind\":\"event\",\"type\":%u", e->type);
    if (e->achievement) {
        putf(&b, ",\"id\":%u,\"points\":%u,", e->achievement->id, e->achievement->points);
        str(&b, "title", e->achievement->title);
        put(&b, ",", 1);
        str(&b, "description", e->achievement->description);
        put(&b, ",", 1);
        str(&b, "badge", e->achievement->badge_url);
    } else if (e->leaderboard) {
        putf(&b, ",\"id\":%u,", e->leaderboard->id);
        str(&b, "title", e->leaderboard->title);
        put(&b, ",", 1);
        str(&b, "description", e->leaderboard->description);
    } else if (e->server_error) {
        put(&b, ",", 1);
        str(&b, "description", e->server_error->error_message);
    }
    put(&b, "}", 1);
    push(ra, &b);
}

static void result(sega_ra* ra, const char* kind, int ok, const char* error) {
    buf b = {0};
    putf(&b, "{\"kind\":\"%s\",\"ok\":%s,", kind, ok ? "true" : "false");
    str(&b, "error", error);
    put(&b, "}", 1);
    push(ra, &b);
}

static void on_login(int r, const char* error, rc_client_t* client, void* u) {
    (void)u;
    result(rc_client_get_userdata(client), "login", r == RC_OK, error);
}

static void on_game(int r, const char* error, rc_client_t* client, void* u) {
    (void)u;
    result(rc_client_get_userdata(client), "game", r == RC_OK, error);
}

static void on_frame(void* user, uint64_t frame) {
    (void)frame;
    sega_ra* ra = user;
    /* Hardcore is not allowed during netplay (as in RetroArch). */
    uint32_t net = smp_net_status(ra->player, NULL);
    if (net != SMP_NET_IDLE && net != SMP_NET_ENDED && rc_client_get_hardcore_enabled(ra->client))
        rc_client_set_hardcore_enabled(ra->client, 0);
    rc_client_do_frame(ra->client);
}

sega_ra* sega_ra_create(void (*notify)(void)) {
    sega_ra* ra = calloc(1, sizeof *ra);
    pthread_mutex_init(&ra->lock, NULL);
    ra->notify = notify;
    ra->client = rc_client_create(read_memory, server_call);
    rc_client_set_userdata(ra->client, ra);
    rc_client_set_event_handler(ra->client, event_handler);
    rc_hash_init_default_cdreader();
    return ra;
}

void sega_ra_destroy(sega_ra* ra) {
    if (!ra) return;
    sega_ra_unload_game(ra);
    rc_client_destroy(ra->client);
    for (msg* m = ra->head; m;) { msg* n = m->next; free(m->text); free(m); m = n; }
    for (req* r = ra->pending; r;) { req* n = r->next; free(r); r = n; }
    pthread_mutex_destroy(&ra->lock);
    free(ra);
}

char* sega_ra_poll(sega_ra* ra) {
    pthread_mutex_lock(&ra->lock);
    msg* m = ra->head;
    if (m) {
        ra->head = m->next;
        if (!ra->head) ra->tail = NULL;
    }
    pthread_mutex_unlock(&ra->lock);
    if (!m) return NULL;
    char* t = m->text;
    free(m);
    return t;
}

void sega_ra_free(char* message) { free(message); }

void sega_ra_http_response(sega_ra* ra, int64_t id, int status, const char* body, size_t len) {
    pthread_mutex_lock(&ra->lock);
    req** p = &ra->pending;
    while (*p && (*p)->id != id) p = &(*p)->next;
    req* r = *p;
    if (r) *p = r->next;
    pthread_mutex_unlock(&ra->lock);
    if (!r) return;
    rc_api_server_response_t response = {body ? body : "", body ? len : 0, status};
    r->callback(&response, r->data);
    free(r);
}

void sega_ra_set_host(sega_ra* ra, const char* host) { rc_client_set_host(ra->client, host); }

size_t sega_ra_user_agent(sega_ra* ra, char* buffer, size_t size) {
    return rc_client_get_user_agent_clause(ra->client, buffer, size);
}

void sega_ra_set_hardcore(sega_ra* ra, bool on) { rc_client_set_hardcore_enabled(ra->client, on); }
bool sega_ra_hardcore(sega_ra* ra) { return rc_client_get_hardcore_enabled(ra->client) != 0; }

void sega_ra_login_password(sega_ra* ra, const char* user, const char* password) {
    rc_client_begin_login_with_password(ra->client, user, password, on_login, NULL);
}

void sega_ra_login_token(sega_ra* ra, const char* user, const char* token) {
    rc_client_begin_login_with_token(ra->client, user, token, on_login, NULL);
}

void sega_ra_logout(sega_ra* ra) { rc_client_logout(ra->client); }

char* sega_ra_user(sega_ra* ra) {
    const rc_client_user_t* u = rc_client_get_user_info(ra->client);
    if (!u) return NULL;
    buf b = {0};
    put(&b, "{", 1);
    str(&b, "user", u->username);
    put(&b, ",", 1);
    str(&b, "display", u->display_name);
    put(&b, ",", 1);
    str(&b, "token", u->token);
    putf(&b, ",\"score\":%u}", sega_ra_hardcore(ra) ? u->score : u->score_casual);
    return b.s;
}

void sega_ra_load_game(sega_ra* ra, smp_player* player, const char* content) {
    sega_ra_unload_game(ra);
    ra->player = player;
    smp_set_frame_callback(player, on_frame, ra);
    rc_client_begin_identify_and_load_game(ra->client, smp_console_id(player), content, NULL, 0,
                                           on_game, NULL);
}

void sega_ra_unload_game(sega_ra* ra) {
    if (ra->player) smp_set_frame_callback(ra->player, NULL, NULL);
    rc_client_unload_game(ra->client);
    ra->player = NULL;
}

char* sega_ra_game(sega_ra* ra) {
    const rc_client_game_t* g = rc_client_get_game_info(ra->client);
    if (!g) return NULL;
    buf b = {0};
    putf(&b, "{\"id\":%u,", g->id);
    str(&b, "title", g->title);
    put(&b, ",", 1);
    str(&b, "badge", g->badge_url);
    put(&b, ",\"achievements\":[", 17);
    rc_client_achievement_list_t* list = rc_client_create_achievement_list(
        ra->client, RC_CLIENT_ACHIEVEMENT_CATEGORY_PROMOTED, RC_CLIENT_ACHIEVEMENT_LIST_GROUPING_LOCK_STATE);
    int first = 1;
    for (uint32_t i = 0; list && i < list->num_buckets; i++) {
        for (uint32_t j = 0; j < list->buckets[i].num_achievements; j++) {
            const rc_client_achievement_t* a = list->buckets[i].achievements[j];
            putf(&b, "%s{\"id\":%u,\"points\":%u,\"unlocked\":%s,", first ? "" : ",", a->id,
                 a->points, a->unlocked ? "true" : "false");
            str(&b, "title", a->title);
            put(&b, ",", 1);
            str(&b, "description", a->description);
            put(&b, ",", 1);
            str(&b, "badge", a->unlocked ? a->badge_url : a->badge_locked_url);
            put(&b, "}", 1);
            first = 0;
        }
    }
    rc_client_destroy_achievement_list(list);
    put(&b, "]}", 2);
    return b.s;
}

void sega_ra_idle(sega_ra* ra) { rc_client_idle(ra->client); }
void sega_ra_reset(sega_ra* ra) { rc_client_reset(ra->client); }
size_t sega_ra_progress_size(sega_ra* ra) { return rc_client_progress_size(ra->client); }

bool sega_ra_save_progress(sega_ra* ra, uint8_t* buffer, size_t size) {
    return rc_client_serialize_progress_sized(ra->client, buffer, size) == RC_OK;
}

bool sega_ra_load_progress(sega_ra* ra, const uint8_t* buffer, size_t size) {
    return rc_client_deserialize_progress_sized(ra->client, buffer, size) == RC_OK;
}
