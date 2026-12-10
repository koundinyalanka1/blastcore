/* Host test of sega_android.c with a fake AAudio: an audio error (which starts
 * a reopen thread) racing nativeAudioStop must not touch freed memory. Run by
 * scripts/check-flutter.sh under AddressSanitizer. */
#include "aaudio/AAudio.h"
#include "android/native_window_jni.h"
#include "sega_player.h"
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

struct AAudioStreamBuilderStruct { AAudioStream_errorCallback err; void* user; };
struct AAudioStreamStruct { AAudioStream_errorCallback err; void* user; };
static AAudioStream* last;

aaudio_result_t AAudio_createStreamBuilder(AAudioStreamBuilder** b) { *b = calloc(1, sizeof **b); return AAUDIO_OK; }
void AAudioStreamBuilder_setFormat(AAudioStreamBuilder* b, aaudio_format_t f) { (void)b; (void)f; }
void AAudioStreamBuilder_setChannelCount(AAudioStreamBuilder* b, int32_t n) { (void)b; (void)n; }
void AAudioStreamBuilder_setPerformanceMode(AAudioStreamBuilder* b, aaudio_performance_mode_t m) { (void)b; (void)m; }
void AAudioStreamBuilder_setDataCallback(AAudioStreamBuilder* b, AAudioStream_dataCallback cb, void* u) { (void)b; (void)cb; (void)u; }
void AAudioStreamBuilder_setErrorCallback(AAudioStreamBuilder* b, AAudioStream_errorCallback cb, void* u) { b->err = cb; b->user = u; }
aaudio_result_t AAudioStreamBuilder_openStream(AAudioStreamBuilder* b, AAudioStream** s) {
    *s = calloc(1, sizeof **s); (*s)->err = b->err; (*s)->user = b->user; last = *s; return AAUDIO_OK;
}
aaudio_result_t AAudioStreamBuilder_delete(AAudioStreamBuilder* b) { free(b); return AAUDIO_OK; }
int32_t AAudioStream_getSampleRate(AAudioStream* s) { (void)s; return 48000; }
aaudio_result_t AAudioStream_setBufferSizeInFrames(AAudioStream* s, int32_t n) { (void)s; return n; }
int32_t AAudioStream_getFramesPerBurst(AAudioStream* s) { (void)s; return 192; }
aaudio_result_t AAudioStream_requestStart(AAudioStream* s) { (void)s; return AAUDIO_OK; }
aaudio_result_t AAudioStream_requestStop(AAudioStream* s) { (void)s; return AAUDIO_OK; }
aaudio_result_t AAudioStream_close(AAudioStream* s) { free(s); return AAUDIO_OK; }
int __android_log_print(int p, const char* t, const char* f, ...) { (void)p; (void)t; (void)f; return 0; }
ANativeWindow* ANativeWindow_fromSurface(JNIEnv* e, jobject s) { (void)e; (void)s; return NULL; }
void ANativeWindow_release(ANativeWindow* w) { (void)w; }
int32_t ANativeWindow_setBuffersGeometry(ANativeWindow* w, int32_t a, int32_t b, int32_t c) { (void)w; (void)a; (void)b; (void)c; return 0; }
int32_t ANativeWindow_lock(ANativeWindow* w, ANativeWindow_Buffer* b, ARect* r) { (void)w; (void)b; (void)r; return -1; }
int32_t ANativeWindow_unlockAndPost(ANativeWindow* w) { (void)w; return 0; }
void smp_set_audio_rate(smp_player* p, uint32_t r) { (void)p; (void)r; }
size_t smp_read_audio(smp_player* p, int16_t* o, size_t f) { (void)p; (void)o; (void)f; return 0; }
void smp_set_present_callback(smp_player* p, smp_present_cb cb, void* u) { (void)p; (void)cb; (void)u; }
uint64_t smp_copy_frame(smp_player* p, uint8_t* d, size_t s, size_t pi, uint32_t f) { (void)p; (void)d; (void)s; (void)pi; (void)f; return 0; }
void smp_set_buttons(smp_player* p, uint32_t u, uint32_t b) { (void)p; (void)u; (void)b; }

jlong Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_nativeAudioStart(JNIEnv*, jclass, jlong);
void Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_nativeAudioStop(JNIEnv*, jclass, jlong);

int main(void) {
    for (int i = 0; i < 2000; i++) {
        jlong h = Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_nativeAudioStart(NULL, NULL, 1);
        last->err(last, last->user, -899); /* AAUDIO_ERROR_DISCONNECTED: starts a reopen thread */
        Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_nativeAudioStop(NULL, NULL, h);
    }
    usleep(200 * 1000); /* let any detached reopen thread run */
    puts("android audio: 2000 error/stop races passed");
    return 0;
}
