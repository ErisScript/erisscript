# Bare-metal / Freestanding Sample (`no_std`)

Minimal zero-heap, zero-libc sample demonstrating ErisScript object emission for freestanding ARM Cortex-M / RISC-V targets.

## Build (ARM Cortex-M under QEMU)

```bash
eris build examples/baremetal/kernel.ers --target thumbv7em-none-eabihf --release -o kernel.o
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -ffreestanding -nostdlib \
  -T examples/baremetal/linker.ld \
  examples/baremetal/entry.c kernel.o -o kernel.elf
qemu-system-arm -M lm3s6965evb -nographic -kernel kernel.elf
```
