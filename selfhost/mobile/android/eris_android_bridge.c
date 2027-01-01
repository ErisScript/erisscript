// eris_android_bridge.c - entry bridge for `eris build --target android-apk`.
//
// The packaging pipeline compiles this file together with the NDK's
// android_native_app_glue.c and the ErisScript program object. The glue
// exports ANativeActivity_onCreate (declared as android.app.lib_name in the
// generated AndroidManifest.xml) and calls android_main() on its own thread
// once the activity is up. The ErisScript program entry is a plain C
// `int main(int, char**)` (see selfhost/codegen.ers), so android_main simply
// forwards to it with a synthetic argv.
//
// The bridge also publishes the activity's current ANativeWindow through a
// small contract that linked libraries (eris-wgpu) consume via weak symbols:
//
//   void *eris_android_native_window(void);    current ANativeWindow* or NULL
//   void  eris_android_pump_events(void);      drive the glue looper once
//   int   eris_android_destroy_requested(void) 1 when the activity is finishing
//
// (Contract addition requested from eris-wgpu's Android surface work,
// erisscript#57; the state pointer used to be discarded here.)

#include <android_native_app_glue.h>
#include <android/looper.h>

extern int main(int argc, char **argv);

static struct android_app *eris_android_state = 0;

void *eris_android_native_window(void) {
    if (eris_android_state == 0) {
        return 0;
    }
    return (void *)eris_android_state->window;
}

void eris_android_pump_events(void) {
    if (eris_android_state == 0) {
        return;
    }
    int ident;
    int events;
    struct android_poll_source *source;
    while ((ident = ALooper_pollOnce(0, 0, &events, (void **)&source)) >= 0) {
        if (source != 0) {
            source->process(eris_android_state, source);
        }
        if (eris_android_state->destroyRequested) {
            return;
        }
    }
}

int eris_android_destroy_requested(void) {
    if (eris_android_state == 0) {
        return 1;
    }
    return eris_android_state->destroyRequested != 0 ? 1 : 0;
}

void android_main(struct android_app *state) {
    eris_android_state = state;
    char arg0[] = "eris_app";
    char *argv[2];
    argv[0] = arg0;
    argv[1] = 0;
    (void)main(1, argv);
    eris_android_state = 0;
}
