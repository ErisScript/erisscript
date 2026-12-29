/* Minimal Windows console entry point shim for standalone lld-link builds.
 * Calls C main(argc, argv) via UCRT __p___argc / __p___argv without needing
 * Microsoft Visual C++ CRT startup objects (msvcrt.lib / libcmt.lib).
 */
#ifdef _WIN32

extern int __cdecl main(int argc, char **argv);
extern int *__cdecl __p___argc(void);
extern char ***__cdecl __p___argv(void);
extern int __cdecl _configure_narrow_argv(int mode);
extern void __stdcall ExitProcess(unsigned int uExitCode);

/* _fltused is referenced by MSVC-target floating-point codegen. */
int _fltused = 0;

void mainCRTStartup(void) {
    _configure_narrow_argv(1); /* _crt_argv_unexpanded_arguments */
    int argc = *__p___argc();
    char **argv = *__p___argv();
    int rc = main(argc, argv);
    ExitProcess((unsigned int)rc);
}

#endif
