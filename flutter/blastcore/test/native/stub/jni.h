/* The few jni.h declarations sega_android.c uses, for the host test only. */
#include <stdint.h>
typedef int32_t jint;
typedef int64_t jlong;
typedef void* jobject;
typedef jobject jclass;
typedef const struct JNINativeInterface* JNIEnv;
#define JNIEXPORT __attribute__((visibility("default")))
#define JNICALL
