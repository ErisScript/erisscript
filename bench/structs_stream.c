#include <stdio.h>
#include <stdlib.h>
typedef struct { double x, y, z; } Vec3;
int main(void) {
    const int n = 100000;
    Vec3 *a = malloc(sizeof(Vec3) * n);
    for (int i = 0; i < n; i++) { a[i].x = i % 13; a[i].y = i % 7; a[i].z = i % 5; }
    for (int p = 0; p < 100; p++) {
        for (int i = 0; i < n; i++) {
            a[i].x += 0.5;
            a[i].y += 0.25;
            a[i].z += 0.125;
        }
    }
    double total = 0.0;
    for (int i = 0; i < n; i++) total += a[i].x + a[i].y + a[i].z;
    printf("%.0f\n", total);
    free(a);
    return 0;
}
