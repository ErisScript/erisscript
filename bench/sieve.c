#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
    const int n = 10000000;
    long total = 0;
    for (int r = 0; r < 10; r++) {
        unsigned char *flags = malloc((size_t)n + 1);
        memset(flags, 1, (size_t)n + 1);
        flags[0] = 0;
        flags[1] = 0;
        for (int i = 2; i * i <= n; i++) {
            if (flags[i]) {
                for (int j = i * i; j <= n; j += i) flags[j] = 0;
            }
        }
        long count = 0;
        for (int k = 2; k <= n; k++) if (flags[k]) count++;
        total += count;
        free(flags);
    }
    printf("%ld\n", total);
    return 0;
}
