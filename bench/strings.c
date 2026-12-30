#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
    const char *piece = "abcdefghijklmnop";
    size_t total_len = 0;
    long total_parts = 0;
    int all_ok = 1;
    for (int r = 0; r < 300; r++) {
        size_t cap = 1 << 16, len = 0;
        char *s = malloc(cap);
        for (int i = 0; i < 50000; i++) {
            if (len + 16 + 1 > cap) { cap *= 2; s = realloc(s, cap); }
            memcpy(s + len, piece, 16);
            len += 16;
        }
        s[len] = '\0';
        total_len += len;
        long parts = 1;
        for (size_t i = 0; i < len; i++) if (s[i] == 'e') parts++;
        total_parts += parts;
        char *joined = malloc(len + 1);
        size_t out = 0, start = 0;
        for (size_t i = 0; i <= len; i++) {
            if (i == len || s[i] == 'e') {
                size_t span = i - start;
                memcpy(joined + out, s + start, span);
                out += span;
                if (i < len) joined[out++] = 'e';
                start = i + 1;
            }
        }
        joined[out] = '\0';
        if (strcmp(joined, s) != 0) all_ok = 0;
        free(joined);
        free(s);
    }
    printf("%zu\n%ld\n%s\n", total_len, total_parts, all_ok ? "true" : "false");
    return 0;
}
