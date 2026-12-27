//! Canonical layout battery for the Phase 11 Stage 4a
//! differential harness.
//!
//! Usage: `layoutdump` (no arguments)
//!
//! Prints `elem_layout`, `c_layout` and `c_struct_layout` results
//! for a fixed battery of types (scalars, containers, nullable
//! combinations, nested value structs with mixed alignments,
//! 128-bit ints, unrepresentable shapes). The ErisScript port's
//! battery driver (`selfhost/layoutdump_main.ers`) prints the
//! identical lines; the harness diffs the two byte-for-byte.
//! Harness tooling only.

use eris_checker::Type;
use eris_mir::types::{c_layout, c_struct_layout, elem_layout};

fn fields(pairs: Vec<(&str, Type)>) -> Vec<(String, Type)> {
    pairs.into_iter().map(|(n, t)| (n.to_string(), t)).collect()
}

fn battery() -> Vec<Type> {
    let s1 = Type::ValueStruct(
        "S1".to_string(),
        fields(vec![
            ("a", Type::Int8),
            ("b", Type::Int64),
            ("c", Type::Int8),
        ]),
    );
    let s2 = Type::ValueStruct(
        "S2".to_string(),
        fields(vec![("a", Type::Int128), ("b", Type::Int8)]),
    );
    let s3 = Type::ValueStruct(
        "S3".to_string(),
        fields(vec![("p", s1.clone()), ("x", Type::Float32)]),
    );
    let s4 = Type::ValueStruct(
        "S4".to_string(),
        fields(vec![
            ("p", Type::Pointer(Box::new(Type::Int8))),
            ("s", Type::CString),
        ]),
    );
    let s5 = Type::ValueStruct(
        "S5".to_string(),
        fields(vec![("a", Type::Array(Box::new(Type::Int32)))]),
    );
    vec![
        Type::Int8,
        Type::Int16,
        Type::Int32,
        Type::Int64,
        Type::Int128,
        Type::UInt8,
        Type::UInt16,
        Type::UInt32,
        Type::UInt64,
        Type::UInt128,
        Type::Usize,
        Type::Float32,
        Type::Float64,
        Type::Bool,
        Type::Char32,
        Type::String,
        Type::StringView,
        Type::Error,
        Type::Void,
        Type::Null,
        Type::Never,
        Type::CString,
        Type::Array(Box::new(Type::Int32)),
        Type::Array(Box::new(Type::String)),
        Type::Array(Box::new(Type::Array(Box::new(Type::Int64)))),
        Type::Array(Box::new(s1.clone())),
        Type::Array(Box::new(Type::nullable(Type::Int32))),
        Type::nullable(Type::Int32),
        Type::nullable(Type::String),
        Type::nullable(s1.clone()),
        Type::nullable(Type::Array(Box::new(Type::Int64))),
        Type::nullable(Type::StringView),
        Type::nullable(Type::nullable(Type::Int32)),
        Type::Map(Box::new(Type::String), Box::new(Type::Int64)),
        Type::Set(Box::new(Type::Int32)),
        Type::Tuple(vec![Type::Int32, Type::String]),
        Type::Function(vec![Type::Int64], Box::new(Type::Bool)),
        Type::object(fields(vec![("a", Type::Int32)])),
        Type::Named("Foo".to_string(), vec![]),
        Type::union(vec![Type::Int32, Type::String]),
        Type::Pointer(Box::new(Type::Int32)),
        Type::TypeVar("T".to_string()),
        Type::ValueStruct("Empty".to_string(), vec![]),
        s1,
        s2,
        s3,
        s4,
        s5,
    ]
}

fn struct_battery() -> Vec<(&'static str, Vec<(String, Type)>)> {
    vec![
        ("empty", vec![]),
        (
            "s1",
            fields(vec![
                ("a", Type::Int8),
                ("b", Type::Int64),
                ("c", Type::Int8),
            ]),
        ),
        (
            "s2",
            fields(vec![("a", Type::Int128), ("b", Type::Int8)]),
        ),
        (
            "nested",
            fields(vec![
                (
                    "p",
                    Type::ValueStruct(
                        "S1".to_string(),
                        fields(vec![
                            ("a", Type::Int8),
                            ("b", Type::Int64),
                            ("c", Type::Int8),
                        ]),
                    ),
                ),
                ("x", Type::Float32),
            ]),
        ),
        (
            "ptrs",
            fields(vec![
                ("p", Type::Pointer(Box::new(Type::Int8))),
                ("s", Type::CString),
            ]),
        ),
        (
            "witharray",
            fields(vec![("a", Type::Array(Box::new(Type::Int32)))]),
        ),
        (
            "mixed",
            fields(vec![
                ("a", Type::Bool),
                ("b", Type::Float64),
                ("c", Type::UInt16),
                ("d", Type::Pointer(Box::new(Type::Void))),
                ("e", Type::Int128),
                ("f", Type::UInt8),
            ]),
        ),
    ]
}

fn main() {
    for ty in battery() {
        match elem_layout(&ty) {
            Some((size, kind)) => println!("elem {} = {} {}", ty, size, kind),
            None => println!("elem {} = none", ty),
        }
        match c_layout(&ty) {
            Some((size, align)) => println!("c {} = {} {}", ty, size, align),
            None => println!("c {} = none", ty),
        }
    }
    for (name, fields) in struct_battery() {
        match c_struct_layout(&fields) {
            Some((size, align, offsets)) => {
                let offs: Vec<String> = offsets.iter().map(|o| o.to_string()).collect();
                println!("struct {} = {} {} {}", name, size, align, offs.join(","));
            }
            None => println!("struct {} = none", name),
        }
    }
}
