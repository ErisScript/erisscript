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
//
// Launch-path checkpoints (erisscript#57 diagnosis): the BLOG lines go to
// logcat under the tag "eris-bridge" and bracket android_main -> main() and
// the first window delivery, so a crash before the first frame still shows
// the last stage reached. Together with eris-wgpu's "eris-wgpu" tag the
// full startup sequence is observable via `adb logcat -s eris-bridge
// eris-wgpu`.
//
// Immersive full-screen: the game is presented fixed full-screen with the
// status bar AND the navigation bar hidden (owner requirement). This is a
// pipeline-side concern only -- user code is unchanged. The flags are set
// in android_main and re-applied on APP_CMD_INIT_WINDOW /
// APP_CMD_GAINED_FOCUS, because the system restores the bars when the
// window is recreated or focus returns.

#include <android_native_app_glue.h>
#include <android/log.h>
#include <android/looper.h>
#include <android/native_window.h>
#include <android/window.h>
#include <jni.h>

#define BLOG(...) __android_log_print(ANDROID_LOG_INFO, "eris-bridge", __VA_ARGS__)

extern int main(int argc, char **argv);
extern void eris_wgpu_android_on_term_window(void) __attribute__((weak));

static struct android_app *eris_android_state = 0;

// 0x1706 = SYSTEM_UI_FLAG_IMMERSIVE_STICKY (0x1000)
//        | SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN (0x0400)
//        | SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION (0x0200)
//        | SYSTEM_UI_FLAG_LAYOUT_STABLE (0x0100)
//        | SYSTEM_UI_FLAG_FULLSCREEN (0x0004)
//        | SYSTEM_UI_FLAG_HIDE_NAVIGATION (0x0002)
#define ERIS_SYSTEM_UI_IMMERSIVE 5894
#define ERIS_FLAG_FULLSCREEN 0x00000400 // WindowManager.LayoutParams.FLAG_FULLSCREEN

static void eris_apply_immersive(struct android_app *state) {
    if (state == 0 || state->activity == 0) {
        return;
    }
    ANativeActivity *activity = state->activity;
    ANativeActivity_setWindowFlags(activity, AWINDOW_FLAG_FULLSCREEN, 0);
    JavaVM *vm = activity->vm;
    if (vm == 0) {
        return;
    }
    JNIEnv *env = 0;
    int attached = 0;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) == JNI_EDETACHED) {
        if ((*vm)->AttachCurrentThread(vm, &env, 0) != JNI_OK) {
            env = 0;
        } else {
            attached = 1;
        }
    }
    if (env != 0) {
        jobject activityObj = activity->clazz;
        jclass activityClass = (*env)->GetObjectClass(env, activityObj);
        jmethodID getWindow = activityClass != 0
            ? (*env)->GetMethodID(env, activityClass, "getWindow", "()Landroid/view/Window;")
            : 0;
        jobject window = getWindow != 0
            ? (*env)->CallObjectMethod(env, activityObj, getWindow)
            : 0;
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
            window = 0;
        }
        if (window != 0) {
            jclass windowClass = (*env)->GetObjectClass(env, window);
            if (windowClass != 0) {
                jmethodID addFlags = (*env)->GetMethodID(env, windowClass, "addFlags", "(I)V");
                if (addFlags != 0) {
                    (*env)->CallVoidMethod(env, window, addFlags, ERIS_FLAG_FULLSCREEN);
                }
                if ((*env)->ExceptionCheck(env)) {
                    (*env)->ExceptionClear(env);
                }
                jmethodID getDecorView = (*env)->GetMethodID(env, windowClass, "getDecorView", "()Landroid/view/View;");
                jobject decorView = getDecorView != 0
                    ? (*env)->CallObjectMethod(env, window, getDecorView)
                    : 0;
                if ((*env)->ExceptionCheck(env)) {
                    (*env)->ExceptionClear(env);
                    decorView = 0;
                }
                if (decorView != 0) {
                    jclass viewClass = (*env)->GetObjectClass(env, decorView);
                    jmethodID setVisibility = viewClass != 0
                        ? (*env)->GetMethodID(env, viewClass, "setSystemUiVisibility", "(I)V")
                        : 0;
                    if (setVisibility != 0) {
                        (*env)->CallVoidMethod(env, decorView, setVisibility, ERIS_SYSTEM_UI_IMMERSIVE);
                    }
                    if ((*env)->ExceptionCheck(env)) {
                        (*env)->ExceptionClear(env);
                    }
                }
            }
        }
        if (attached) {
            (*vm)->DetachCurrentThread(vm);
        }
    }
    BLOG("immersive: full-screen applied (FLAG_FULLSCREEN + IMMERSIVE_STICKY mask 0x1706)");
}

static void eris_on_app_cmd(struct android_app *state, int32_t cmd) {
    if (cmd == APP_CMD_INIT_WINDOW || cmd == APP_CMD_GAINED_FOCUS) {
        eris_apply_immersive(state);
    } else if (cmd == APP_CMD_TERM_WINDOW) {
        if (eris_wgpu_android_on_term_window) {
            BLOG("APP_CMD_TERM_WINDOW: detaching wgpu surface synchronously");
            eris_wgpu_android_on_term_window();
        }
    }
}

void *eris_android_native_window(void) {
    static void *eris_last_window_logged = 0;
    if (eris_android_state == 0) {
        return 0;
    }
    if (eris_android_state->window != 0 && eris_android_state->window != eris_last_window_logged) {
        eris_last_window_logged = (void *)eris_android_state->window;
        BLOG("window acquired: %p (%dx%d)", (void *)eris_android_state->window,
             (int)ANativeWindow_getWidth(eris_android_state->window),
             (int)ANativeWindow_getHeight(eris_android_state->window));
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
    static int eris_destroy_logged = 0;
    if (eris_android_state == 0) {
        return 1;
    }
    if (eris_android_state->destroyRequested && !eris_destroy_logged) {
        eris_destroy_logged = 1;
        BLOG("destroy requested");
    }
    return eris_android_state->destroyRequested != 0 ? 1 : 0;
}

void android_main(struct android_app *state) {
    BLOG("android_main entered");
    eris_android_state = state;
    state->onAppCmd = eris_on_app_cmd;
    eris_apply_immersive(state);
    char arg0[] = "eris_app";
    char *argv[2];
    argv[0] = arg0;
    argv[1] = 0;
    BLOG("calling eris main");
    int rc = main(1, argv);
    BLOG("eris main returned rc=%d", rc);
    eris_android_state = 0;
}
