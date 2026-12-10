/* Android presentation and audio for the Blastcore player.
 * Frames go straight from the player's presenter thread into the Flutter
 * SurfaceProducer's ANativeWindow (composited and scaled by the GPU); audio
 * is an AAudio low-latency stream whose callback pulls from the player. */
#include "sega_player.h"
#include <aaudio/AAudio.h>
#include <android/log.h>
#include <android/native_window_jni.h>
#include <jni.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define LOG(...) __android_log_print(ANDROID_LOG_INFO, "blastcore", __VA_ARGS__)

typedef struct {
    smp_player* player;
    ANativeWindow* window;
    pthread_mutex_t lock;
    uint32_t w, h;
} view;

static void present(void* user, uint32_t w, uint32_t h) {
    view* v = user;
    pthread_mutex_lock(&v->lock);
    if (v->window) {
        if (w != v->w || h != v->h) {
            ANativeWindow_setBuffersGeometry(v->window, (int32_t)w, (int32_t)h, WINDOW_FORMAT_RGBA_8888);
            v->w = w;
            v->h = h;
        }
        ANativeWindow_Buffer b;
        if (ANativeWindow_lock(v->window, &b, NULL) == 0) {
            if ((uint32_t)b.width >= w && (uint32_t)b.height >= h) {
                size_t pitch = (size_t)b.stride * 4;
                smp_copy_frame(v->player, b.bits, pitch * (size_t)b.height, pitch, SMP_FORMAT_RGBA8888);
            }
            ANativeWindow_unlockAndPost(v->window);
        }
    }
    pthread_mutex_unlock(&v->lock);
}

static void set_window(view* v, JNIEnv* env, jobject surface) {
    pthread_mutex_lock(&v->lock);
    if (v->window) ANativeWindow_release(v->window);
    v->window = surface ? ANativeWindow_fromSurface(env, surface) : NULL;
    v->w = v->h = 0;
    pthread_mutex_unlock(&v->lock);
}

#define JNI(name) Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_##name

JNIEXPORT jlong JNICALL JNI(nativeAttach)(JNIEnv* env, jclass c, jlong player, jobject surface) {
    (void)c;
    view* v = calloc(1, sizeof *v);
    pthread_mutex_init(&v->lock, NULL);
    v->player = (smp_player*)(intptr_t)player;
    set_window(v, env, surface);
    smp_set_present_callback(v->player, present, v);
    return (jlong)(intptr_t)v;
}

JNIEXPORT void JNICALL JNI(nativeSetSurface)(JNIEnv* env, jclass c, jlong handle, jobject surface) {
    (void)c;
    set_window((view*)(intptr_t)handle, env, surface);
}

JNIEXPORT void JNICALL JNI(nativeDetach)(JNIEnv* env, jclass c, jlong handle) {
    (void)c;
    view* v = (view*)(intptr_t)handle;
    smp_set_present_callback(v->player, NULL, NULL);
    set_window(v, env, NULL);
    pthread_mutex_destroy(&v->lock);
    free(v);
}

JNIEXPORT void JNICALL JNI(nativeSetButtons)(JNIEnv* env, jclass c, jlong player, jint user, jint mask) {
    (void)env;
    (void)c;
    smp_set_buttons((smp_player*)(intptr_t)player, (uint32_t)user, (uint32_t)mask);
}

typedef struct {
    smp_player* player;
    AAudioStream* stream;
    pthread_mutex_t lock;
    pthread_cond_t idle;
    int stopped;
    /* Reopen threads started by on_error that have not finished; stop waits
     * for them before freeing this struct. */
    atomic_int reopening;
} audio;

static aaudio_data_callback_result_t pull(AAudioStream* s, void* user, void* data, int32_t frames) {
    (void)s;
    smp_read_audio(((audio*)user)->player, data, (size_t)frames);
    return AAUDIO_CALLBACK_RESULT_CONTINUE;
}

static int open_stream(audio* a);

static void* reopen(void* user) {
    audio* a = user;
    pthread_mutex_lock(&a->lock);
    if (a->stream) AAudioStream_close(a->stream);
    a->stream = NULL;
    if (!a->stopped) open_stream(a);
    atomic_fetch_sub(&a->reopening, 1);
    pthread_cond_broadcast(&a->idle);
    pthread_mutex_unlock(&a->lock);
    return NULL;
}

/* Device changes (headphones, HDMI on TVs) disconnect the stream; reopen it
 * off the callback thread as AAudio requires. The count is raised before the
 * thread exists, so nativeAudioStop cannot free `a` under it. */
static void on_error(AAudioStream* s, void* user, aaudio_result_t error) {
    (void)s;
    audio* a = user;
    LOG("audio stream error %d, reopening", error);
    atomic_fetch_add(&a->reopening, 1);
    pthread_t t;
    if (pthread_create(&t, NULL, reopen, a) == 0) {
        pthread_detach(t);
    } else {
        atomic_fetch_sub(&a->reopening, 1);
    }
}

static int open_stream(audio* a) {
    AAudioStreamBuilder* b;
    if (AAudio_createStreamBuilder(&b) != AAUDIO_OK) return 0;
    AAudioStreamBuilder_setFormat(b, AAUDIO_FORMAT_PCM_I16);
    AAudioStreamBuilder_setChannelCount(b, 2);
    AAudioStreamBuilder_setPerformanceMode(b, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
    AAudioStreamBuilder_setDataCallback(b, pull, a);
    AAudioStreamBuilder_setErrorCallback(b, on_error, a);
    aaudio_result_t r = AAudioStreamBuilder_openStream(b, &a->stream);
    AAudioStreamBuilder_delete(b);
    if (r != AAUDIO_OK) {
        a->stream = NULL;
        return 0;
    }
    smp_set_audio_rate(a->player, (uint32_t)AAudioStream_getSampleRate(a->stream));
    AAudioStream_setBufferSizeInFrames(a->stream, AAudioStream_getFramesPerBurst(a->stream) * 2);
    return AAudioStream_requestStart(a->stream) == AAUDIO_OK;
}

JNIEXPORT jlong JNICALL JNI(nativeAudioStart)(JNIEnv* env, jclass c, jlong player) {
    (void)env;
    (void)c;
    audio* a = calloc(1, sizeof *a);
    pthread_mutex_init(&a->lock, NULL);
    pthread_cond_init(&a->idle, NULL);
    atomic_init(&a->reopening, 0);
    a->player = (smp_player*)(intptr_t)player;
    pthread_mutex_lock(&a->lock);
    int ok = open_stream(a);
    pthread_mutex_unlock(&a->lock);
    if (!ok) LOG("AAudio stream failed to open; emulation paces by frame timer");
    return (jlong)(intptr_t)a;
}

JNIEXPORT void JNICALL JNI(nativeAudioStop)(JNIEnv* env, jclass c, jlong handle) {
    (void)env;
    (void)c;
    audio* a = (audio*)(intptr_t)handle;
    pthread_mutex_lock(&a->lock);
    a->stopped = 1;
    if (a->stream) {
        AAudioStream_requestStop(a->stream);
        AAudioStream_close(a->stream);
        a->stream = NULL;
    }
    smp_set_audio_rate(a->player, 0);
    /* Wait for reopen threads (they see `stopped` and exit). The timeout
     * covers on_error giving up on a thread it could not start. */
    while (atomic_load(&a->reopening) > 0) {
        struct timespec t;
        clock_gettime(CLOCK_REALTIME, &t);
        t.tv_nsec += 20 * 1000 * 1000;
        if (t.tv_nsec >= 1000000000) {
            t.tv_sec++;
            t.tv_nsec -= 1000000000;
        }
        pthread_cond_timedwait(&a->idle, &a->lock, &t);
    }
    pthread_mutex_unlock(&a->lock);
    pthread_cond_destroy(&a->idle);
    pthread_mutex_destroy(&a->lock);
    free(a);
}
