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

extern void __cdecl _cexit(void);

/* exit(): run atexit handlers / flush stdio (_cexit), then terminate.
 * Needed because libucrt.a + this shim provide no `exit` symbol. */
void __cdecl exit(int code) {
    _cexit();
    ExitProcess((unsigned int)code);
    for (;;) {}
}

/* ---- Minimal PE TLS support (equivalent of MSVC tlssup.obj) ----
 * The linker merges `.tls`, `.tls$...` sections; _tls_start/_tls_end delimit
 * the TLS template, and _tls_used (IMAGE_TLS_DIRECTORY) is auto-detected by
 * lld-link / link.exe to fill the PE TLS data directory. The loader then
 * allocates a TLS slot per thread and stores the slot in _tls_index. */
typedef void(__stdcall *eris_tls_cb)(void *, unsigned long, void *);

unsigned long _tls_index = 0;


__attribute__((section(".tls"))) char _tls_start = 0;
__attribute__((section(".tls$ZZZ"))) char _tls_end = 0;

__attribute__((section(".CRT$XLA"))) eris_tls_cb __xl_a = 0;
__attribute__((section(".CRT$XLZ"))) eris_tls_cb __xl_z = 0;

#ifdef _WIN64
typedef unsigned long long eris_va;
#else
typedef unsigned long eris_va;
#endif

typedef struct {
    eris_va StartAddressOfRawData;
    eris_va EndAddressOfRawData;
    eris_va AddressOfIndex;
    eris_va AddressOfCallBacks;
    unsigned long SizeOfZeroFill;
    unsigned long Characteristics;
} eris_tls_dir;

#ifdef _WIN64
#define ERIS_TLS_USED _tls_used
#else
#define ERIS_TLS_USED __tls_used
#endif

__attribute__((used, section(".rdata$T")))
const eris_tls_dir ERIS_TLS_USED = {
    (eris_va)&_tls_start,
    (eris_va)&_tls_end,
    (eris_va)&_tls_index,
    (eris_va)(&__xl_a + 1),
    0,
    0};

void mainCRTStartup(void) {
    _configure_narrow_argv(1); /* _crt_argv_unexpanded_arguments */
    int argc = *__p___argc();
    char **argv = *__p___argv();
    int rc = main(argc, argv);
    ExitProcess((unsigned int)rc);
}

#endif
