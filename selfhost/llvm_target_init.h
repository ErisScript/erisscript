/* Thin declarations for LLVM's token-pasted target init functions.
 * llvm-c/Target.h expands these via Targets.def token-pasting, so
 * libclang reports their spelling location in <scratch space>.
 */
#ifndef ERIS_LLVM_TARGET_INIT_H
#define ERIS_LLVM_TARGET_INIT_H

#ifdef __cplusplus
extern "C" {
#endif

void LLVMInitializeX86TargetInfo(void);
void LLVMInitializeX86Target(void);
void LLVMInitializeX86TargetMC(void);
void LLVMInitializeX86AsmPrinter(void);
void LLVMInitializeWebAssemblyTargetInfo(void);
void LLVMInitializeWebAssemblyTarget(void);
void LLVMInitializeWebAssemblyTargetMC(void);
void LLVMInitializeWebAssemblyAsmPrinter(void);
void LLVMInitializeAArch64TargetInfo(void);
void LLVMInitializeAArch64Target(void);
void LLVMInitializeAArch64TargetMC(void);
void LLVMInitializeAArch64AsmPrinter(void);
#include <stddef.h>
void *malloc(size_t size);
void free(void *ptr);

#ifdef __cplusplus
}
#endif

#endif
