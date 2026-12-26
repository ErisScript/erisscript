#include <stdio.h>
#include <stdint.h>
int main(void) {
    int64_t acc = 0;
    for (int64_t i = 0; i < 100000000; i++) {
        acc = (acc * 31 + i * 3 + 1) % 1000000007;
    }
    printf("%lld\n", (long long)acc);
    return 0;
}
