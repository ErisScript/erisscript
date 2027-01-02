#include <stdint.h>

extern uint32_t _estack;
extern int64_t eris_kernelCompute(int64_t n);

void Reset_Handler(void) {
  volatile int64_t result = eris_kernelCompute(10);
  (void)result;
  for (;;) {
    __asm__ volatile ("wfi");
  }
}

__attribute__((section(".isr_vector")))
void (*const g_vectors[])(void) = {
  (void (*)(void))&_estack,
  Reset_Handler,
};
