/* C API of the threaded Blastcore player (cargo feature "player").
 * Emulation and presentation run on their own threads; the host's audio
 * callback pulls PCM. Calls may run concurrently and accept a null player.
 * Finish all host calls before smp_close. Never close from either callback.
 * Buttons use the Genesis mask below; SMS-family pads read B as button 1,
 * C as button 2 and START as Pause/Start. */
#ifndef SEGA_PLAYER_H
#define SEGA_PLAYER_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct Player smp_player;

enum {
    SMP_UP = 1, SMP_DOWN = 2, SMP_LEFT = 4, SMP_RIGHT = 8,
    SMP_B = 0x10, SMP_C = 0x20, SMP_A = 0x40, SMP_START = 0x80,
    SMP_Z = 0x100, SMP_Y = 0x200, SMP_X = 0x400, SMP_MODE = 0x800
};
enum { SMP_FORMAT_RGBA8888 = 0, SMP_FORMAT_BGRA8888 = 1, SMP_FORMAT_RGB565 = 2 };
/* Port devices for local multiplayer: Team Player and 4-Way Play are Genesis,
 * Master Tap is Master System/SG-1000; SMP_PAD is six-button on Genesis. */
enum { SMP_DEVICE_PAD = 0, SMP_DEVICE_PAD3 = 1, SMP_DEVICE_TEAM_PLAYER = 2,
       SMP_DEVICE_WAYPLAY = 3, SMP_DEVICE_MASTER_TAP = 4 };

/* Called on the emulation thread after every frame (run rc_client_do_frame
 * here). The machine stays locked during the call: smp_read_memory works, but
 * smp_close and the functions that use the machine (states, SRAM, reset, port
 * devices, user count, console ID) would deadlock. A read from another
 * player returns 0 if that machine is busy. */
typedef void (*smp_frame_cb)(void* user, uint64_t frame);
/* Called on the presenter thread when a new frame is ready. */
typedef void (*smp_present_cb)(void* user, uint32_t width, uint32_t height);
/* Setting or clearing a callback waits until a call of the previous one on
 * another thread has returned, so its `user` data can be freed afterwards. Do
 * not call a setter while holding a lock that the callback takes. A callback
 * may clear or replace itself. */

smp_player* smp_open(const char* content, const char* system_dir, const char* save_dir);
void smp_close(smp_player* p);
void smp_start(smp_player* p);
void smp_set_paused(smp_player* p, bool paused);
void smp_set_fast_forward(smp_player* p, bool on);
void smp_set_frameskip(smp_player* p, uint32_t n);
void smp_reset(smp_player* p);

/* Player `user` 0-7: direct ports first, multitap pads in order (as libretro). */
void smp_set_buttons(smp_player* p, uint32_t user, uint32_t buttons);
bool smp_set_port_device(smp_player* p, uint32_t port, uint32_t device);
uint32_t smp_user_count(smp_player* p);
void smp_set_pointer(smp_player* p, int16_t x, int16_t y, bool pressed);

void smp_video_size(smp_player* p, uint32_t* width, uint32_t* height);
uint64_t smp_copy_frame(smp_player* p, uint8_t* dst, size_t size, size_t pitch, uint32_t format);
void smp_set_present_callback(smp_player* p, smp_present_cb cb, void* user);

void smp_set_audio_rate(smp_player* p, uint32_t rate);
size_t smp_read_audio(smp_player* p, int16_t* out, size_t frames);

bool smp_save_state(smp_player* p, const char* path);
bool smp_load_state(smp_player* p, const char* path);
bool smp_save_sram(smp_player* p);

uint32_t smp_console_id(smp_player* p);
uint32_t smp_read_memory(smp_player* p, uint32_t address, uint8_t* buffer, uint32_t len);
void smp_set_frame_callback(smp_player* p, smp_frame_cb cb, void* user);

/* Rollback netplay (2-4 devices, star around the host). `users` is this
 * device's player mask (0 = player 1 on the host, the next free player on a
 * guest); input delay is 0-8 frames. Fast-forward is ignored while connected,
 * the frame callback sees only real (not re-simulated) frames, and the game
 * keeps running locally when the session ends. A guest saves its battery RAM
 * when it joins, then plays on the host's and does not write that to its own
 * save (smp_save_sram and smp_close skip it) until it loads a local state.
 * Guest snapshots keep this protection after loading. If the initial local
 * save fails, smp_net_join returns false and a relay join stays idle.
 * The host rejects a guest of another protocol version or game, compared as
 * loaded: the whole ROM, or a Sega CD's boot ROM and a sample of its disc. */
enum { SMP_NET_IDLE = 0, SMP_NET_CONNECTING = 1, SMP_NET_SYNCING = 2, SMP_NET_RUNNING = 3,
       SMP_NET_ENDED = 4 };
enum { SMP_NET_REASON_NONE = 0, SMP_NET_REASON_TIMEOUT = 1, SMP_NET_REASON_LEFT = 2,
       SMP_NET_REASON_REJECTED = 3, SMP_NET_REASON_STOPPED = 4 };
/* Why a session ended with SMP_NET_REASON_REJECTED (smp_net_info.reject):
 * the host's build speaks another protocol version; it plays another game
 * (or console); its session already has all its devices; the players asked
 * for are taken (or none is free); or a state did not load (the host's, when
 * joining, or a saved frame that a rollback needed). A host from before this
 * field gives no reason: UNKNOWN. */
enum { SMP_NET_REJECT_UNKNOWN = 0, SMP_NET_REJECT_VERSION = 1, SMP_NET_REJECT_GAME = 2,
       SMP_NET_REJECT_FULL = 3, SMP_NET_REJECT_PLAYERS = 4, SMP_NET_REJECT_STATE = 5 };
#define SMP_NET_DEFAULT_PORT 7845
typedef struct {
    uint32_t state, peer, peers, users, delay, reason;
    uint64_t frame, rollbacks, rollback_frames, stalls;
    uint32_t syncs, desyncs, rtt_ms, port;
    uint32_t reject;
} smp_net_info;
/* UDP host on `port` (0 = any), over IPv6 and IPv4; returns the bound port,
 * 0 on failure. */
uint32_t smp_net_host(smp_player* p, uint16_t port, uint32_t devices, uint32_t users, uint32_t delay);
/* Join "host[:port]" or "[ipv6]:port" over UDP. */
bool smp_net_join(smp_player* p, const char* address, uint32_t users);
/* App-carried packets (relay servers): send what smp_net_next_packet returns
 * to its endpoint and pass received packets to smp_net_receive. A guest's
 * host is endpoint 0; a host names each guest with any endpoint number. */
void smp_net_relay(smp_player* p, bool host, uint32_t devices, uint32_t users, uint32_t delay);
void smp_net_receive(smp_player* p, uint32_t endpoint, const uint8_t* data, size_t len);
size_t smp_net_next_packet(smp_player* p, uint32_t* endpoint, uint8_t* buffer, size_t cap);
void smp_net_stop(smp_player* p);
uint32_t smp_net_status(smp_player* p, smp_net_info* out);

uint64_t smp_frame_count(smp_player* p);
double smp_fps(smp_player* p);
double smp_load(smp_player* p);

#ifdef __cplusplus
}
#endif
#endif
