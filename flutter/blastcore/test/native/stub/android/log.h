/* Android log declarations sega_android.c uses, for the host test only. */
enum { ANDROID_LOG_INFO = 4 };
int __android_log_print(int prio, const char* tag, const char* fmt, ...);
