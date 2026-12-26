//! Pure type helpers shared by the MIR lowering and LLVM codegen.
//! These were the AST codegen's type utilities (PLAN.md Phase 7.5
//! moved them here so both sides of the MIR boundary use one
//! implementation).

use eris_checker::Type;
use eris_lexer::Span;
use eris_parser::{Literal, TypeAlias, TypeExpr, TypeExprKind};
use std::collections::HashMap;

use crate::{err, MResult};

// Runtime element-kind codes (shared with the runtime crate's
// element layout table).
pub const EK_I8: u64 = 1;
pub const EK_I16: u64 = 2;
pub const EK_I32: u64 = 3;
pub const EK_I64: u64 = 4;
pub const EK_I128: u64 = 5;
pub const EK_U8: u64 = 6;
pub const EK_U16: u64 = 7;
pub const EK_U32: u64 = 8;
pub const EK_U64: u64 = 9;
pub const EK_U128: u64 = 10;
pub const EK_F32: u64 = 11;
pub const EK_F64: u64 = 12;
pub const EK_BOOL: u64 = 13;
pub const EK_CHAR: u64 = 14;
pub const EK_STRING: u64 = 15;
pub const EK_ARRAY: u64 = 16;
pub const EK_ERROR: u64 = 17;
pub const EK_STRVIEW: u64 = 18;
pub const EK_HEAP: u64 = 19;
/// Phase 9: raw bytes with no ownership — raw pointers, `cstr`, and
/// value types (C structs) stored inline in arrays. The runtime
/// copies the bytes and never retains or releases through them.
pub const EK_BLOB: u64 = 20;
/// Must match the runtime crate (runtime/src/lib.rs) and the code
/// generator: the nullable flag bit in a stored element kind.
pub const EK_NULLABLE: u64 = 256;

pub fn is_stringy(ty: &Type) -> bool {
    matches!(ty, Type::String | Type::StringView | Type::StrLit(_))
}

/// Types whose values are pointers to heap objects.
pub fn is_heap_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::String
            | Type::Error
            | Type::StrLit(_)
            | Type::Object(_)
            | Type::Tuple(_)
            | Type::Map(..)
            | Type::Set(_)
            | Type::Named(..)
            | Type::Function(..)
            | Type::Union(_)
    ) || matches!(ty, Type::Array(_))
}

/// Types that own a heap reference (and so participate in retain /
/// release / temporary tracking). A nullable heap type owns its
/// (possibly null) pointer.
pub fn is_heap_owning(ty: &Type) -> bool {
    if is_heap_type(ty) {
        return true;
    }
    match ty {
        Type::Nullable(inner) => is_heap_type(inner),
        _ => false,
    }
}

pub fn is_signed_int(ty: &Type) -> bool {
    matches!(ty, Type::Int8 | Type::Int16 | Type::Int32 | Type::Int64 | Type::Int128)
}

pub fn is_unsigned_int(ty: &Type) -> bool {
    matches!(
        ty,
        Type::UInt8 | Type::UInt16 | Type::UInt32 | Type::UInt64 | Type::UInt128 | Type::Usize
    )
}

pub fn is_int(ty: &Type) -> bool {
    is_signed_int(ty) || is_unsigned_int(ty) || matches!(ty, Type::Char32)
}

pub fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Float32 | Type::Float64)
}

pub fn is_numeric(ty: &Type) -> bool {
    is_int(ty) || is_float(ty)
}

pub fn int_width(ty: &Type) -> u32 {
    match ty {
        Type::Int8 | Type::UInt8 => 8,
        Type::Int16 | Type::UInt16 => 16,
        Type::Int32 | Type::UInt32 | Type::Char32 => 32,
        Type::Int64 | Type::UInt64 | Type::Usize => 64,
        Type::Int128 | Type::UInt128 => 128,
        _ => 0,
    }
}

/// Numeric promotion, mirroring the checker's `promote_numeric`.
pub fn promote_numeric(left: &Type, right: &Type) -> Option<Type> {
    if !is_numeric(left) || !is_numeric(right) || matches!(left, Type::Char32) || matches!(right, Type::Char32) {
        if left == right && is_numeric(left) {
            return Some(left.clone());
        }
        return None;
    }
    if is_float(left) || is_float(right) {
        return Some(match (left, right) {
            (Type::Float64, _) | (_, Type::Float64) => Type::Float64,
            _ => Type::Float32,
        });
    }
    if left == right {
        return Some(left.clone());
    }
    if *left == Type::Usize || *right == Type::Usize {
        let other = if *left == Type::Usize { right } else { left };
        return Some(match other {
            Type::UInt8 | Type::UInt16 | Type::UInt32 | Type::UInt64 | Type::Usize => Type::Usize,
            Type::UInt128 => Type::UInt128,
            _ => Type::Int128,
        });
    }
    let width = |ty: &Type| int_width(ty);
    let signed_width = |w: u32| match w {
        8 => Type::Int8,
        16 => Type::Int16,
        32 => Type::Int32,
        64 => Type::Int64,
        _ => Type::Int128,
    };
    let unsigned_width = |w: u32| match w {
        8 => Type::UInt8,
        16 => Type::UInt16,
        32 => Type::UInt32,
        64 => Type::UInt64,
        _ => Type::UInt128,
    };
    match (is_signed_int(left), is_signed_int(right)) {
        (true, true) => Some(signed_width(width(left).max(width(right)))),
        (false, false) => Some(unsigned_width(width(left).max(width(right)))),
        _ => {
            let (signed_ty, unsigned_ty) =
                if is_signed_int(left) { (left, right) } else { (right, left) };
            if width(signed_ty) > width(unsigned_ty) {
                Some(signed_ty.clone())
            } else {
                Some(signed_width((width(unsigned_ty) * 2).min(128)))
            }
        }
    }
}

/// Join two branch types the way the checker does for conditionals:
/// equal types, numeric promotion, null widening, string/stringview.
pub fn join_types(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        return Some(left.clone());
    }
    if *left == Type::Never {
        return Some(right.clone());
    }
    if *right == Type::Never {
        return Some(left.clone());
    }
    if *left == Type::Null {
        return Some(Type::nullable(right.clone()));
    }
    if *right == Type::Null {
        return Some(Type::nullable(left.clone()));
    }
    if let (Type::Nullable(a), Type::Nullable(b)) = (left, right) {
        return join_types(a, b).map(Type::nullable);
    }
    if let Type::Nullable(a) = left {
        return join_types(a, right).map(Type::nullable);
    }
    if let Type::Nullable(b) = right {
        return join_types(left, b).map(Type::nullable);
    }
    if let Some(promoted) = promote_numeric(left, right) {
        return Some(promoted);
    }
    if is_stringy(left) && is_stringy(right) {
        return Some(Type::StringView);
    }
    None
}

/// Substitute type variables using `map` (recursively).
pub fn subst_type_map(ty: &Type, map: &HashMap<String, Type>) -> Type {
    match ty {
        Type::TypeVar(name) => map.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Array(inner) => Type::Array(Box::new(subst_type_map(inner, map))),
        Type::Map(k, v) => Type::Map(
            Box::new(subst_type_map(k, map)),
            Box::new(subst_type_map(v, map)),
        ),
        Type::Set(inner) => Type::Set(Box::new(subst_type_map(inner, map))),
        Type::Tuple(items) => {
            Type::Tuple(items.iter().map(|t| subst_type_map(t, map)).collect())
        }
        Type::Function(params, ret) => Type::Function(
            params.iter().map(|t| subst_type_map(t, map)).collect(),
            Box::new(subst_type_map(ret, map)),
        ),
        Type::Nullable(inner) => Type::nullable(subst_type_map(inner, map)),
        Type::Object(fields) => Type::object(
            fields
                .iter()
                .map(|(n, t)| (n.clone(), subst_type_map(t, map)))
                .collect(),
        ),
        Type::Named(name, args) => Type::Named(
            name.clone(),
            args.iter().map(|t| subst_type_map(t, map)).collect(),
        ),
        Type::Union(members) => {
            Type::union(members.iter().map(|t| subst_type_map(t, map)).collect())
        }
        Type::Pointer(inner) => Type::Pointer(Box::new(subst_type_map(inner, map))),
        Type::ValueStruct(name, fields) => Type::ValueStruct(
            name.clone(),
            fields
                .iter()
                .map(|(n, t)| (n.clone(), subst_type_map(t, map)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Phase 9: rewrite nominal references to declared value types
/// into `Type::ValueStruct` (which carries the resolved fields).
/// The checker's types already have this form; types resolved from
/// annotations inside the MIR layer do not, so they are fixed up
/// with the checker's value-type table.
pub fn fix_value_types(
    ty: &Type,
    value_types: &HashMap<String, Vec<(String, Type)>>,
) -> Type {
    match ty {
        Type::Named(name, args) if args.is_empty() && value_types.contains_key(name) => {
            Type::ValueStruct(name.clone(), value_types[name].clone())
        }
        Type::Array(inner) => {
            Type::Array(Box::new(fix_value_types(inner, value_types)))
        }
        Type::Map(k, v) => Type::Map(
            Box::new(fix_value_types(k, value_types)),
            Box::new(fix_value_types(v, value_types)),
        ),
        Type::Set(inner) => Type::Set(Box::new(fix_value_types(inner, value_types))),
        Type::Tuple(items) => Type::Tuple(
            items.iter().map(|t| fix_value_types(t, value_types)).collect(),
        ),
        Type::Function(params, ret) => Type::Function(
            params.iter().map(|t| fix_value_types(t, value_types)).collect(),
            Box::new(fix_value_types(ret, value_types)),
        ),
        Type::Nullable(inner) => {
            Type::nullable(fix_value_types(inner, value_types))
        }
        Type::Object(fields) => Type::object(
            fields
                .iter()
                .map(|(n, t)| (n.clone(), fix_value_types(t, value_types)))
                .collect(),
        ),
        Type::Union(members) => Type::union(
            members.iter().map(|t| fix_value_types(t, value_types)).collect(),
        ),
        Type::Pointer(inner) => {
            Type::Pointer(Box::new(fix_value_types(inner, value_types)))
        }
        Type::ValueStruct(name, fields) => Type::ValueStruct(
            name.clone(),
            fields
                .iter()
                .map(|(n, t)| (n.clone(), fix_value_types(t, value_types)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Resolve a type annotation the same way the checker does (canonical
/// two-name types). Unknown names stay nominal, as in the checker.
pub fn resolve_type_expr(ty: &TypeExpr) -> Type {
    resolve_type_expr_as(ty, &HashMap::new(), &HashMap::new())
}

/// Alias- and substitution-aware type resolution.
pub fn resolve_type_expr_as(
    ty: &TypeExpr,
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    match &ty.kind {
        TypeExprKind::Named { name, args } => resolve_named_as(name, args, aliases, subst),
        TypeExprKind::Array(inner) => {
            Type::Array(Box::new(resolve_type_expr_as(inner, aliases, subst)))
        }
        TypeExprKind::Nullable(inner) => {
            Type::nullable(resolve_type_expr_as(inner, aliases, subst))
        }
        TypeExprKind::Union(members) => Type::union(
            members
                .iter()
                .map(|m| resolve_type_expr_as(m, aliases, subst))
                .collect(),
        ),
        TypeExprKind::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|m| resolve_type_expr_as(m, aliases, subst))
                .collect(),
        ),
        TypeExprKind::Object(members) => Type::object(
            members
                .iter()
                .map(|m| {
                    let mut t = resolve_type_expr_as(&m.ty, aliases, subst);
                    if m.optional {
                        t = Type::nullable(t);
                    }
                    (m.name.clone(), t)
                })
                .collect(),
        ),
        TypeExprKind::Function { params, return_type } => Type::Function(
            params
                .iter()
                .map(|p| resolve_type_expr_as(&p.ty, aliases, subst))
                .collect(),
            Box::new(resolve_type_expr_as(return_type, aliases, subst)),
        ),
        TypeExprKind::Literal(lit) => match lit {
            Literal::String(s) => Type::StrLit(s.clone()),
            Literal::Bool(b) => Type::BoolLit(*b),
            _ => Type::Never,
        },
    }
}

pub fn resolve_named_as(
    name: &str,
    args: &[TypeExpr],
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    // A generic type parameter in scope substitutes directly.
    if args.is_empty() {
        if let Some(replacement) = subst.get(name) {
            return replacement.clone();
        }
    }
    // A type alias expands (with its own parameter substitution).
    if let Some(alias) = aliases.get(name) {
        let resolved_args: Vec<Type> =
            args.iter().map(|a| resolve_type_expr_as(a, aliases, subst)).collect();
        let mut inner: HashMap<String, Type> = subst.clone();
        for (param, arg) in alias.type_params.iter().zip(resolved_args.iter()) {
            inner.insert(param.name.clone(), arg.clone());
        }
        return resolve_type_expr_as(&alias.target, aliases, &inner);
    }
    resolve_named(name, args, aliases, subst)
}

pub fn resolve_named(
    name: &str,
    args: &[TypeExpr],
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    let scalar = match name {
        "int" | "int64" => Some(Type::Int64),
        "number" | "float" | "float64" => Some(Type::Float64),
        "float32" => Some(Type::Float32),
        "byte" | "uint8" => Some(Type::UInt8),
        "boolean" | "bool" => Some(Type::Bool),
        "char" | "char32" => Some(Type::Char32),
        "str" | "stringview" => Some(Type::StringView),
        "string" => Some(Type::String),
        "int8" => Some(Type::Int8),
        "int16" => Some(Type::Int16),
        "int32" => Some(Type::Int32),
        "int128" => Some(Type::Int128),
        "uint16" => Some(Type::UInt16),
        "uint32" => Some(Type::UInt32),
        "uint64" => Some(Type::UInt64),
        "uint128" => Some(Type::UInt128),
        "usize" => Some(Type::Usize),
        "void" => Some(Type::Void),
        "null" => Some(Type::Null),
        "Error" => Some(Type::Error),
        _ => None,
    };
    if let Some(ty) = scalar {
        return ty;
    }
    let resolved: Vec<Type> =
        args.iter().map(|a| resolve_type_expr_as(a, aliases, subst)).collect();
    match name {
        "Array" => Type::Array(Box::new(resolved.into_iter().next().unwrap_or(Type::Never))),
        "Map" => {
            let mut it = resolved.into_iter();
            Type::Map(
                Box::new(it.next().unwrap_or(Type::Never)),
                Box::new(it.next().unwrap_or(Type::Never)),
            )
        }
        "Set" => Type::Set(Box::new(resolved.into_iter().next().unwrap_or(Type::Never))),
        // Phase 9 raw boundary types.
        "ptr" => Type::Pointer(Box::new(
            resolved.into_iter().next().unwrap_or(Type::Never),
        )),
        "cstr" => Type::CString,
        _ => Type::Named(name.to_string(), resolved),
    }
}

/// (slot size in bytes, runtime element kind) for an array element type.
pub fn elem_layout(ty: &Type) -> Option<(u64, u64)> {
    Some(match ty {
        Type::Bool => (1, EK_BOOL),
        Type::Int8 => (1, EK_I8),
        Type::Int16 => (2, EK_I16),
        Type::Int32 => (4, EK_I32),
        Type::Int64 => (8, EK_I64),
        Type::Int128 => (16, EK_I128),
        Type::UInt8 => (1, EK_U8),
        Type::UInt16 => (2, EK_U16),
        Type::UInt32 => (4, EK_U32),
        Type::UInt64 | Type::Usize => (8, EK_U64),
        Type::UInt128 => (16, EK_U128),
        Type::Float32 => (4, EK_F32),
        Type::Float64 => (8, EK_F64),
        Type::Char32 => (4, EK_CHAR),
        Type::String => (8, EK_STRING),
        Type::Array(_) => (8, EK_ARRAY),
        Type::Error => (8, EK_ERROR),
        Type::StringView => (16, EK_STRVIEW),
        // Phase 6 heap values are all single pointers in slots.
        Type::StrLit(_) => (8, EK_STRING),
        Type::BoolLit(_) => (1, EK_BOOL),
        Type::Object(_)
        | Type::Tuple(_)
        | Type::Map(..)
        | Type::Set(_)
        | Type::Named(..)
        | Type::Function(..)
        | Type::Union(_) => (8, EK_HEAP),
        Type::Nullable(inner) => {
            let (size, kind) = elem_layout(inner)?;
            (8 + size, kind + EK_NULLABLE)
        }
        // Phase 9: raw pointers and `cstr` are plain 8-byte slots
        // with no ownership; value types occupy their C size inline.
        Type::Pointer(_) | Type::CString => (8, EK_BLOB),
        Type::ValueStruct(_, fields) => {
            let (size, _, _) = c_struct_layout(fields)?;
            (size, EK_BLOB)
        }
        _ => return None,
    })
}

/// Phase 9: the C size and natural alignment of a plain-data type
/// (a value-type field type). Mirrors C on LP64: scalars align to
/// their size (128-bit integers to 16), pointers to 8, and a nested
/// value type to its own alignment.
pub fn c_layout(ty: &Type) -> Option<(u64, u64)> {
    Some(match ty {
        Type::Bool | Type::Int8 | Type::UInt8 => (1, 1),
        Type::Int16 | Type::UInt16 => (2, 2),
        Type::Int32 | Type::UInt32 | Type::Char32 | Type::Float32 => (4, 4),
        Type::Int64 | Type::UInt64 | Type::Usize | Type::Float64 => (8, 8),
        Type::Int128 | Type::UInt128 => (16, 16),
        Type::Pointer(_) | Type::CString => (8, 8),
        Type::ValueStruct(_, fields) => {
            let (size, align, _) = c_struct_layout(fields)?;
            (size, align)
        }
        _ => return None,
    })
}

/// Phase 9: the C layout of a field list: each field sits at the
/// next offset that satisfies its alignment, and the struct's size
/// is rounded up to its alignment (the largest field alignment).
/// Returns (size, align, offsets). This is the layout C uses for
/// the same declaration on LP64, and the header importer verifies
/// it against libclang's offsets before accepting a struct.
pub fn c_struct_layout(fields: &[(String, Type)]) -> Option<(u64, u64, Vec<u64>)> {
    let mut offset = 0u64;
    let mut align = 1u64;
    let mut offsets = Vec::with_capacity(fields.len());
    for (_, field_ty) in fields {
        let (size, field_align) = c_layout(field_ty)?;
        align = align.max(field_align);
        offset = offset.div_ceil(field_align) * field_align;
        offsets.push(offset);
        offset += size;
    }
    let size = offset.div_ceil(align) * align;
    Some((size, align, offsets))
}

/// The static result type of a member access, computed structurally
/// (the checker's span-keyed map can lose entries for nested
/// expressions sharing a left edge). Ported from the AST codegen.
pub fn member_result_type(
    obj_ty: &Type,
    property: &eris_parser::MemberProperty,
) -> Option<Type> {
    use eris_parser::MemberProperty;
    match property {
        MemberProperty::Identifier(name) => {
            match (obj_ty, name.name.as_str()) {
                (t, "length") if is_stringy(t) => Some(Type::Int64),
                (Type::Array(_), "length") => Some(Type::Int64),
                (Type::Error, "message") => Some(Type::String),
                (Type::Error, "stack") => Some(Type::String),
                _ => None,
            }
        }
        MemberProperty::Computed(_) => match obj_ty {
            Type::Array(elem) => Some((**elem).clone()),
            t if is_stringy(t) => Some(Type::String),
            _ => None,
        },
    }
}

/// Unwrap a nullable type to its inner type (identity otherwise).
pub fn unwrap_type(ty: &Type) -> Type {
    match ty {
        Type::Nullable(inner) => (**inner).clone(),
        other => other.clone(),
    }
}

/// Check that a type is supported by code generation (the AST
/// codegen's `check_supported_type`, over the declaration tables).
pub fn check_supported_type(
    ty: &Type,
    span: Span,
    classes: &HashMap<String, ()>,
    interfaces: &HashMap<String, ()>,
) -> MResult<()> {
    match ty {
        t if is_numeric(t) || matches!(t, Type::Bool | Type::BoolLit(_) | Type::Void) || is_stringy(t) => Ok(()),
        Type::Null | Type::Never | Type::Error => Ok(()),
        Type::Array(elem) => check_supported_type(elem, span, classes, interfaces),
        Type::Nullable(inner) => check_supported_type(inner, span, classes, interfaces),
        Type::Object(fields) => {
            for (_, field_ty) in fields {
                check_supported_type(field_ty, span, classes, interfaces)?;
            }
            Ok(())
        }
        Type::Tuple(items) => {
            for item in items {
                check_supported_type(item, span, classes, interfaces)?;
            }
            Ok(())
        }
        Type::Map(k, v) => {
            check_supported_type(k, span, classes, interfaces)?;
            check_supported_type(v, span, classes, interfaces)
        }
        Type::Set(elem) => check_supported_type(elem, span, classes, interfaces),
        Type::Function(params, ret) => {
            for param in params {
                check_supported_type(param, span, classes, interfaces)?;
            }
            check_supported_type(ret, span, classes, interfaces)
        }
        Type::Union(members) => {
            for member in members {
                check_supported_type(member, span, classes, interfaces)?;
            }
            Ok(())
        }
        Type::Named(name, args) => {
            if classes.contains_key(name)
                || interfaces.contains_key(name)
                || name == "Promise"
                || name == "Channel"
            {
                for arg in args {
                    check_supported_type(arg, span, classes, interfaces)?;
                }
                Ok(())
            } else {
                crate::unsupported(span, &format!("type `{ty}`"))
            }
        }
        // Phase 9: raw boundary types. A pointer's pointee needs no
        // layout of its own (the pointer is one word); `cstr` is one
        // word; a value type checks its fields.
        Type::Pointer(_) | Type::CString => Ok(()),
        Type::ValueStruct(_, fields) => {
            for (_, field_ty) in fields {
                check_supported_type(field_ty, span, classes, interfaces)?;
            }
            Ok(())
        }
        other => crate::unsupported(span, &format!("type `{other}`")),
    }
}

/// Whether a type mentions a type variable anywhere (generic bodies
/// are lowered with symbolic types; the supported-type check only
/// applies to concrete types, at instantiation time in codegen).
pub fn contains_typevar(ty: &Type) -> bool {
    match ty {
        Type::TypeVar(_) => true,
        Type::Array(e) | Type::Nullable(e) | Type::Set(e) => contains_typevar(e),
        Type::Map(k, v) => contains_typevar(k) || contains_typevar(v),
        Type::Object(fields) => fields.iter().any(|(_, t)| contains_typevar(t)),
        Type::Tuple(items) | Type::Union(items) => items.iter().any(contains_typevar),
        Type::Function(params, ret) => {
            params.iter().any(contains_typevar) || contains_typevar(ret)
        }
        Type::Named(_, args) => args.iter().any(contains_typevar),
        Type::Pointer(inner) => contains_typevar(inner),
        Type::ValueStruct(_, fields) => fields.iter().any(|(_, t)| contains_typevar(t)),
        _ => false,
    }
}

pub fn parse_int_literal(raw: &str) -> u128 {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    let (digits, radix) = if let Some(hex) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        (hex, 16)
    } else if let Some(bin) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        (bin, 2)
    } else if let Some(oct) = cleaned.strip_prefix("0o").or_else(|| cleaned.strip_prefix("0O")) {
        (oct, 8)
    } else {
        (cleaned.as_str(), 10)
    };
    u128::from_str_radix(digits, radix).unwrap_or(0)
}

pub fn int_min_bits(ty: &Type) -> u64 {
    match int_width(ty) {
        8 => 0x80,
        16 => 0x8000,
        32 => 0x8000_0000,
        _ => 0x8000_0000_0000_0000,
    }
}

/// A short, LLVM-name-safe rendering of a type for symbol mangling.
pub fn mangle_type(ty: &Type) -> String {
    let raw = format!("{ty}");
    raw.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

pub fn align_up(value: u64, align: u64) -> u64 {
    if align <= 1 {
        value
    } else {
        (value + align - 1) / align * align
    }
}

pub fn slot_align(size: u64) -> u64 {
    match size {
        0 => 1,
        s if s >= 8 => 8,
        s => s,
    }
}

pub fn err_at<T>(span: Span, message: impl Into<String>) -> MResult<T> {
    err(span, message)
}

/// The `typeof` name of a type (codegen's `gen_unary` table).
pub fn type_name_of(ty: &Type) -> &'static str {
    match ty {
        t if is_int(t) || matches!(t, Type::Float32 | Type::Float64) => "number",
        Type::Bool => "boolean",
        t if is_stringy(t) => "string",
        Type::Null => "object",
        Type::Array(_) | Type::Error => "object",
        _ => "undefined",
    }
}

/// The `typeof` name of a nullable's inner type (present branch):
/// like `type_name_of`, but the fallback is "object".
pub fn type_name_of_inner(ty: &Type) -> &'static str {
    match ty {
        t if is_int(t) || matches!(t, Type::Float32 | Type::Float64) => "number",
        Type::Bool => "boolean",
        t if is_stringy(t) => "string",
        _ => "object",
    }
}

/// Unwrap a literal union (e.g. `"a" | "b"`) to its base type;
/// anything else is returned unchanged.
pub fn unwrap_literal(ty: &Type) -> Type {
    match ty {
        Type::Union(members) if members.iter().all(|m| matches!(m, Type::StrLit(_))) => {
            Type::String
        }
        Type::Union(members) if members.iter().all(|m| matches!(m, Type::BoolLit(_))) => {
            Type::Bool
        }
        other => other.clone(),
    }
}
