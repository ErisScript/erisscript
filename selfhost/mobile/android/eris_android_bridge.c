// eris_android_bridge.c - entry bridge for `eris build --target android-apk`.
//
// The packaging pipeline compiles this file together with the NDK's
// android_native_app_glue.c and the ErisScript program object. The glue
// exports ANativeActivity_onCreate (declared as android.app.lib_name in the
// generated AndroidManifest.xml) and calls android_main() on its own thread
// once the activity is up. The ErisScript program entry is a plain C
// `int main(int, char**)` (see selfhost/codegen.ers), so android_main simply
// forwards to it with a synthetic argv.

#include <android_native_app_glue.h>

extern int main(int argc, char **argv);

void android_main(struct android_app *state) {
    (void)state;
    char arg0[] = "eris_app";
    char *argv[2];
    argv[0] = arg0;
    argv[1] = 0;
    (void)main(1, argv);
}
