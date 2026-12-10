/* ANativeWindow declarations sega_android.c uses, for the host test only. */
#include <jni.h>
#include <stdint.h>
typedef struct ANativeWindow ANativeWindow;
typedef struct ARect { int32_t left, top, right, bottom; } ARect;
typedef struct { int32_t width, height, stride, format; void* bits; uint32_t reserved[6]; } ANativeWindow_Buffer;
enum { WINDOW_FORMAT_RGBA_8888 = 1 };
ANativeWindow* ANativeWindow_fromSurface(JNIEnv*, jobject);
void ANativeWindow_release(ANativeWindow*);
int32_t ANativeWindow_setBuffersGeometry(ANativeWindow*, int32_t, int32_t, int32_t);
int32_t ANativeWindow_lock(ANativeWindow*, ANativeWindow_Buffer*, ARect*);
int32_t ANativeWindow_unlockAndPost(ANativeWindow*);
