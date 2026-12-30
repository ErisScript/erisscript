#include <stdio.h>
#include <stdlib.h>

typedef struct { double x, y, z; } Vec3;

int main(void) {
    Vec3 *a = malloc(10 * sizeof(Vec3));
    for (int i = 0; i < 10; i++) { a[i].x = 1.0; a[i].y = 2.0; a[i].z = 3.0; }
    for (int p = 0; p < 50000000; p++) {
        for (int i = 0; i < 10; i++) {
            a[i].x += 0.5;
            a[i].y += 0.25;
            a[i].z += 0.125;
        }
    }
    double total = 0.0;
    for (int i = 0; i < 10; i++) total += a[i].x + a[i].y + a[i].z;
    printf("%.0f\n", total);
    free(a);
    return 0;
}
