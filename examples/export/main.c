/* Phase 9 (M4): a C program calling ErisScript functions from
   the shared library built out of mathlib.ers. */
#include <stdio.h>
#include <stdlib.h>

extern int add(int a, int b);
extern char *greet(const char *name);
extern double distance(double x, double y);

int main(void) {
    printf("add(19, 23) = %d\n", add(19, 23));
    char *g = greet("eris");
    printf("greet = %s\n", g);
    free(g);
    printf("distance(3, 4) = %.1f\n", distance(3.0, 4.0));
    return 0;
}
