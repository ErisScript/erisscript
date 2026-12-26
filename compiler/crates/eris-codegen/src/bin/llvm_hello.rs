//! Phase 0 experiment (PLAN.md): prove that Rust -> inkwell -> LLVM 18 can
//! produce a native object file whose binary prints a string via libc `puts`.
//!
//! Usage: llvm_hello <output.o>
//! The caller links the object with cc and runs the result.

use inkwell::context::Context;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
};
use inkwell::AddressSpace;
use inkwell::OptimizationLevel;
use std::env;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let out = match env::args().nth(1) {
        Some(p) => p,
        None => {
            eprintln!("usage: llvm_hello <output.o>");
            return ExitCode::FAILURE;
        }
    };

    let context = Context::create();
    let module = context.create_module("eris_hello");
    let builder = context.create_builder();

    // declare: i32 @puts(i8*)
    let i32_type = context.i32_type();
    let i8_ptr = context.i8_type().ptr_type(AddressSpace::default());
    let puts_type = i32_type.fn_type(&[i8_ptr.into()], false);
    let puts = module.add_function("puts", puts_type, None);

    // define: i32 @main() { call puts("..."); ret 0 }
    let main_type = i32_type.fn_type(&[], false);
    let main_fn = module.add_function("main", main_type, None);
    let block = context.append_basic_block(main_fn, "entry");
    builder.position_at_end(block);
    let msg = builder
        .build_global_string_ptr("Hello from ErisScript (LLVM experiment)", "msg")
        .expect("global string");
    builder
        .build_call(puts, &[msg.as_pointer_value().into()], "call_puts")
        .expect("call");
    builder
        .build_return(Some(&i32_type.const_zero()))
        .expect("ret");

    if module.verify().is_err() {
        eprintln!("LLVM module verification failed");
        return ExitCode::FAILURE;
    }

    Target::initialize_native(&InitializationConfig::default())
        .expect("initialize native target");
    let triple = TargetMachine::get_default_triple();
    let target = Target::from_triple(&triple).expect("target from triple");
    let machine = target
        .create_target_machine(
            &triple,
            "generic",
            "",
            OptimizationLevel::Default,
            RelocMode::PIC,
            CodeModel::Default,
        )
        .expect("target machine");
    machine
        .write_to_file(&module, FileType::Object, Path::new(&out))
        .expect("write object file");

    println!("wrote object file: {out}");
    ExitCode::SUCCESS
}
