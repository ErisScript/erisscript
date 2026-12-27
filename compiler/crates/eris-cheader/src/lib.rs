//! Phase 9 (SPEC §6): parse a C header with libclang and generate
//! an ErisScript binding module (source text) for it, plus the
//! variadic table the checker needs for the generated declarations.
//!
//! Mapping (the supported surface — anything outside it is skipped
//! and recorded in `skipped`):
//!
//! - functions with mappable signatures → `export declare function`
//!   (internal-linkage `static` functions are skipped);
//! - complete struct definitions → `export struct` (C layout,
//!   verified field-by-field against libclang's offsets; a struct
//!   is skipped when verification fails, when it has bitfields, a
//!   union anywhere inside, an array-of-struct field, or a field
//!   whose type does not map). Fixed-size scalar array fields are
//!   flattened to `name_0 .. name_{N-1}`, which preserves layout;
//! - enums → one `export const` per enumerator, typed by the
//!   enum's underlying integer type;
//! - simple `#define` constants → `export const`: integer
//!   expressions over literals and previously defined constants
//!   (parentheses, unary `-`/`~`, `| & << >> + - * / %`), and plain
//!   string literals without escapes. Function-like macros and
//!   everything else are skipped;
//! - typedefs resolve to their underlying type, except record
//!   typedefs, which name the generated struct.
//!
//! Type mapping (LP64): `_Bool`→bool, plain `char`→int8,
//! `signed char`→int8, `unsigned char`→uint8, short/int/long/long
//! long→int16/int32/int64/int64 (and unsigned counterparts),
//! `float`→float32, `double`→float64, `long double`→float64
//! (lossy, documented). `char*`/`const char*`→`cstr`; a pointer to
//! a complete mapped struct→`ptr<Name>`; any other pointer→
//! `ptr<T>` recursively, with function pointers and pointers to
//! incomplete/opaque structs→`ptr<void>`. `const` is not tracked
//! across the boundary. File-scope variables are not imported in
//! v1. Only declarations from the header itself or headers in the
//! same directory are imported.

use clang_sys::*;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};

pub struct CHeaderModule {
    /// The generated ErisScript module source.
    pub source: String,
    /// Declared function name -> is variadic (printf-style tail).
    pub variadic: HashMap<String, bool>,
    /// Human-readable notes about declarations that were skipped.
    pub skipped: Vec<String>,
}

/// ErisScript keywords and builtin type names a generated binding
/// must never reuse as an identifier.
fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "break" | "case" | "catch" | "class" | "const" | "continue"
            | "debugger" | "default" | "delete" | "do" | "else" | "export"
            | "extends" | "false" | "finally" | "for" | "function" | "if"
            | "import" | "in" | "instanceof" | "new" | "null" | "return"
            | "super" | "switch" | "this" | "throw" | "true" | "try"
            | "typeof" | "var" | "void" | "while" | "async" | "await"
            | "static" | "interface" | "type" | "declare" | "value"
            | "unsafe" | "let" | "of" | "get" | "set" | "string" | "str"
            | "number" | "float" | "float32" | "float64" | "bool"
            | "boolean" | "char" | "char32" | "byte" | "int" | "int8"
            | "int16" | "int32" | "int64" | "int128" | "uint8" | "uint16"
            | "uint32" | "uint64" | "uint128" | "usize" | "ptr" | "cstr"
            | "Error" | "Map" | "Set" | "Array" | "Promise" | "console"
            | "Math" | "JSON"
    )
}

fn valid_ident(name: &str) -> bool {
    !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !is_reserved(name)
}

// ---------------------------------------------------------------------
// libclang string/cursor helpers
// ---------------------------------------------------------------------

unsafe fn cx_string(s: CXString) -> String {
    unsafe {
        let ptr = clang_getCString(s);
        let out = if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        };
        clang_disposeString(s);
        out
    }
}

fn spelling(cursor: CXCursor) -> String {
    unsafe { cx_string(clang_getCursorSpelling(cursor)) }
}

fn kind(cursor: CXCursor) -> CXCursorKind {
    unsafe { clang_getCursorKind(cursor) }
}

fn cursor_type(cursor: CXCursor) -> CXType {
    unsafe { clang_getCursorType(cursor) }
}

fn children(cursor: CXCursor) -> Vec<CXCursor> {
    let mut out: Vec<CXCursor> = Vec::new();
    extern "C" fn collect(
        cursor: CXCursor,
        _parent: CXCursor,
        data: CXClientData,
    ) -> CXChildVisitResult {
        unsafe {
            (*(data as *mut Vec<CXCursor>)).push(cursor);
        }
        CXChildVisit_Continue
    }
    unsafe {
        clang_visitChildren(
            cursor,
            collect,
            &mut out as *mut Vec<CXCursor> as CXClientData,
        );
    }
    out
}

fn normalize_path_str(raw: &str) -> String {
    let s = raw.strip_prefix(r"\\?\").unwrap_or(raw).replace('\\', "/");
    #[cfg(windows)]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn cursor_file(cursor: CXCursor) -> Option<String> {
    unsafe {
        let loc = clang_getCursorLocation(cursor);
        let mut file: CXFile = std::ptr::null_mut();
        clang_getSpellingLocation(
            loc,
            &mut file,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        if file.is_null() {
            return None;
        }
        Some(cx_string(clang_getFileName(file)))
    }
}

fn type_size(ty: CXType) -> i64 {
    unsafe { clang_Type_getSizeOf(ty) }
}

fn type_align(ty: CXType) -> i64 {
    unsafe { clang_Type_getAlignOf(ty) }
}

/// Unwrap typedef/elaborated layers to the underlying type.
fn unwrap(ty: CXType) -> CXType {
    unsafe {
        match ty.kind {
            CXType_Typedef => {
                let decl = clang_getTypeDeclaration(ty);
                unwrap(clang_getTypedefDeclUnderlyingType(decl))
            }
            CXType_Elaborated => unwrap(clang_Type_getNamedType(ty)),
            _ => ty,
        }
    }
}

/// The record declaration a (possibly wrapped) type refers to.
fn record_decl(ty: CXType) -> Option<CXCursor> {
    let base = unwrap(ty);
    if base.kind == CXType_Record {
        Some(unsafe { clang_getTypeDeclaration(base) })
    } else {
        None
    }
}

// ---------------------------------------------------------------------
// Collection
// ---------------------------------------------------------------------

struct StructInfo {
    cursor: CXCursor,
    ty: CXType,
}

struct FnInfo {
    name: String,
    cursor: CXCursor,
}

struct Cx {
    tu: CXTranslationUnit,
    target_file: String,
    target_dir: String,
    typedefs: Vec<(String, CXType)>,
    structs: Vec<StructInfo>,
    enums: Vec<CXCursor>,
    functions: Vec<FnInfo>,
    macros: Vec<(String, Vec<String>)>,
    skipped: Vec<String>,
}

impl Cx {
    fn in_scope(&self, cursor: CXCursor) -> bool {
        match cursor_file(cursor) {
            Some(file) => {
                let norm = normalize_path_str(&file);
                if norm == self.target_file {
                    return true;
                }
                Path::new(&norm)
                    .parent()
                    .map(|p| p.to_string_lossy() == self.target_dir)
                    .unwrap_or(false)
            }
            None => false,
        }
    }

    fn collect(&mut self, cursor: CXCursor) {
        for child in children(cursor) {
            match kind(child) {
                CXCursor_LinkageSpec | CXCursor_UnexposedDecl => {
                    self.collect(child);
                }
                CXCursor_TypedefDecl => {
                    if self.in_scope(child) {
                        let name = spelling(child);
                        let underlying =
                            unsafe { clang_getTypedefDeclUnderlyingType(child) };
                        self.typedefs.push((name, underlying));
                    }
                }
                CXCursor_StructDecl => {
                    if self.in_scope(child)
                        && unsafe { clang_isCursorDefinition(child) } != 0
                    {
                        self.structs.push(StructInfo {
                            cursor: child,
                            ty: cursor_type(child),
                        });
                    }
                }
                CXCursor_EnumDecl => {
                    if self.in_scope(child)
                        && unsafe { clang_isCursorDefinition(child) } != 0
                    {
                        self.enums.push(child);
                    }
                }
                CXCursor_FunctionDecl => {
                    if self.in_scope(child)
                        && unsafe { clang_getCursorLinkage(child) } != CXLinkage_Internal
                    {
                        let name = spelling(child);
                        if valid_ident(&name) {
                            self.functions.push(FnInfo { name, cursor: child });
                        }
                    }
                }
                CXCursor_MacroDefinition => {
                    if self.in_scope(child)
                        && unsafe { clang_Cursor_isMacroFunctionLike(child) } == 0
                    {
                        if let Some(tokens) = self.macro_tokens(child) {
                            if let Some((name, body)) = tokens.split_first() {
                                if valid_ident(name) {
                                    self.macros
                                        .push((name.clone(), body.to_vec()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn macro_tokens(&self, cursor: CXCursor) -> Option<Vec<String>> {
        unsafe {
            let range = clang_getCursorExtent(cursor);
            let mut tokens: *mut CXToken = std::ptr::null_mut();
            let mut count: c_uint = 0;
            clang_tokenize(self.tu, range, &mut tokens, &mut count);
            if tokens.is_null() {
                return None;
            }
            let mut out = Vec::new();
            for i in 0..count as isize {
                let token = *tokens.offset(i);
                out.push(cx_string(clang_getTokenSpelling(self.tu, token)));
            }
            clang_disposeTokens(self.tu, tokens, count);
            Some(out)
        }
    }

    /// The name a struct is known by: a typedef naming it wins over
    /// the tag name.
    fn struct_name(&self, decl: CXCursor) -> Option<String> {
        for (name, underlying) in &self.typedefs {
            if let Some(rec) = record_decl(*underlying) {
                if unsafe { clang_equalCursors(rec, decl) } != 0 && valid_ident(name) {
                    return Some(name.clone());
                }
            }
        }
        let tag = spelling(decl);
        if valid_ident(&tag) {
            Some(tag)
        } else {
            None
        }
    }

    fn enum_int_name(&self, decl: CXCursor) -> Option<String> {
        let ty = unsafe { clang_getEnumDeclIntegerType(decl) };
        self.map_scalar(ty)
    }

    fn map_scalar(&self, ty: CXType) -> Option<String> {
        let name = match ty.kind {
            CXType_Void => "void",
            CXType_Bool => "bool",
            CXType_Char_S | CXType_SChar => "int8",
            CXType_Char_U | CXType_UChar => "uint8",
            CXType_Short => "int16",
            CXType_UShort => "uint16",
            CXType_Int => "int32",
            CXType_UInt => "uint32",
            CXType_Long => "int64",
            CXType_ULong => "uint64",
            CXType_LongLong => "int64",
            CXType_ULongLong => "uint64",
            CXType_Float => "float32",
            CXType_Double => "float64",
            CXType_LongDouble => "float64",
            _ => return None,
        };
        Some(name.to_string())
    }

    /// Map a C type to its ErisScript type name. `good` holds the
    /// names of structs that will be generated as structes.
    fn map_type(&self, ty: CXType, good: &HashSet<String>) -> Option<String> {
        if let Some(scalar) = self.map_scalar(ty) {
            return Some(scalar);
        }
        match ty.kind {
            CXType_Pointer => self.map_pointer(unsafe { clang_getPointeeType(ty) }, good),
            CXType_Record => {
                let decl = unsafe { clang_getTypeDeclaration(ty) };
                let name = self.struct_name(decl)?;
                if good.contains(&name) {
                    Some(name)
                } else {
                    None
                }
            }
            CXType_Enum => {
                let decl = unsafe { clang_getTypeDeclaration(ty) };
                self.enum_int_name(decl)
            }
            CXType_Typedef => {
                let decl = unsafe { clang_getTypeDeclaration(ty) };
                if let Some(rec) = record_decl(ty) {
                    let _ = decl;
                    let name = self.struct_name(rec)?;
                    if good.contains(&name) {
                        return Some(name);
                    }
                    return None;
                }
                let underlying = unsafe { clang_getTypedefDeclUnderlyingType(decl) };
                self.map_type(underlying, good)
            }
            CXType_Elaborated => {
                let named = unsafe { clang_Type_getNamedType(ty) };
                self.map_type(named, good)
            }
            CXType_FunctionProto | CXType_FunctionNoProto => Some("ptr<void>".to_string()),
            _ => None,
        }
    }

    fn map_pointer(&self, pointee: CXType, good: &HashSet<String>) -> Option<String> {
        let base = unwrap(pointee);
        match base.kind {
            CXType_Char_S | CXType_Char_U | CXType_SChar | CXType_UChar => {
                Some("cstr".to_string())
            }
            CXType_Void => Some("ptr<void>".to_string()),
            CXType_FunctionProto | CXType_FunctionNoProto => {
                Some("ptr<void>".to_string())
            }
            CXType_Record => {
                let decl = unsafe { clang_getTypeDeclaration(base) };
                // A struct-kind check: unions and incomplete or
                // ungenerated structs are opaque handles.
                if kind(decl) == CXCursor_UnionDecl {
                    return Some("ptr<void>".to_string());
                }
                match self.struct_name(decl) {
                    Some(name) if good.contains(&name) => Some(format!("ptr<{name}>")),
                    _ => Some("ptr<void>".to_string()),
                }
            }
            _ => Some(format!("ptr<{}>", self.map_type(pointee, good)?)),
        }
    }

    // -----------------------------------------------------------------
    // Struct generation (with C layout verification)
    // -----------------------------------------------------------------

    fn try_gen_struct(
        &self,
        info: &StructInfo,
        good: &HashSet<String>,
    ) -> Option<(String, Vec<(String, String)>)> {
        let name = self.struct_name(info.cursor)?;
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut sizes: Vec<(u64, u64)> = Vec::new();
        let mut offsets: Vec<u64> = Vec::new(); // per C field
        let mut seen: HashSet<String> = HashSet::new();
        for child in children(info.cursor) {
            if kind(child) != CXCursor_FieldDecl {
                continue;
            }
            if unsafe { clang_getFieldDeclBitWidth(child) } >= 0 {
                return None; // bitfield
            }
            let fname = spelling(child);
            if !valid_ident(&fname) {
                return None;
            }
            let fty = cursor_type(child);
            offsets.push(
                (unsafe { clang_Cursor_getOffsetOfField(child) } / 8) as u64,
            );
            if fty.kind == CXType_ConstantArray {
                let elem = unsafe { clang_getElementType(fty) };
                let n = unsafe { clang_getNumElements(fty) };
                if !(0..=4096).contains(&n) || record_decl(elem).is_some() {
                    return None; // array of structs: not in v1
                }
                let elem_name = self.map_type(elem, good)?;
                let (esize, ealign) = (type_size(elem) as u64, type_align(elem) as u64);
                for i in 0..n {
                    let flat = format!("{fname}_{i}");
                    if !seen.insert(flat.clone()) {
                        return None;
                    }
                    fields.push((flat, elem_name.clone()));
                    sizes.push((esize, ealign));
                }
            } else {
                if record_decl(fty).is_some_and(|d| kind(d) == CXCursor_UnionDecl) {
                    return None;
                }
                let tname = self.map_type(fty, good)?;
                if !seen.insert(fname.clone()) {
                    return None;
                }
                fields.push((fname, tname));
                sizes.push((type_size(fty) as u64, type_align(fty) as u64));
            }
        }
        // Verify the computed C layout against libclang's.
        let (size, _align, computed_offsets) = c_layout(&sizes);
        if size as i64 != type_size(info.ty) {
            return None;
        }
        // Map C-field offsets to emitted-field offsets: an array
        // field's first element sits at the field offset.
        let mut emitted = 0usize;
        let mut field_index = 0usize;
        let child_fields: Vec<CXCursor> = children(info.cursor)
            .into_iter()
            .filter(|c| kind(*c) == CXCursor_FieldDecl)
            .collect();
        for (ci, child) in child_fields.iter().enumerate() {
            let fty = cursor_type(*child);
            if computed_offsets.get(emitted).copied() != Some(offsets[ci]) {
                return None;
            }
            if fty.kind == CXType_ConstantArray {
                emitted += unsafe { clang_getNumElements(fty) } as usize;
            } else {
                emitted += 1;
            }
            field_index += 1;
        }
        let _ = field_index;
        Some((name, fields))
    }
}

/// The C natural-alignment layout algorithm (same rules as
/// `eris_mir::types::c_struct_layout`): returns (size, align,
/// offsets).
fn c_layout(fields: &[(u64, u64)]) -> (u64, u64, Vec<u64>) {
    let mut offsets = Vec::with_capacity(fields.len());
    let mut offset = 0u64;
    let mut max_align = 1u64;
    for &(size, align) in fields {
        let align = align.max(1);
        max_align = max_align.max(align);
        offset = offset.div_ceil(align) * align;
        offsets.push(offset);
        offset += size;
    }
    let size = offset.div_ceil(max_align) * max_align;
    (size, max_align, offsets)
}

// ---------------------------------------------------------------------
// #define constant evaluation
// ---------------------------------------------------------------------

fn parse_int_literal(token: &str) -> Option<i64> {
    let mut text = token;
    // Strip integer suffixes (u/U/l/L in any combination).
    while let Some(last) = text.chars().last() {
        if matches!(last, 'u' | 'U' | 'l' | 'L') {
            text = &text[..text.len() - 1];
        } else {
            break;
        }
    }
    if text.is_empty() {
        return None;
    }
    let (radix, digits) = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        (16, hex)
    } else if let Some(bin) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        (2, bin)
    } else if text.len() > 1 && text.starts_with('0') {
        (8, &text[1..])
    } else {
        (10, text)
    };
    i64::from_str_radix(digits, radix).ok()
}

struct Evaluator<'a> {
    tokens: &'a [String],
    pos: usize,
    env: &'a HashMap<String, i64>,
}

impl<'a> Evaluator<'a> {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(|s| s.as_str())
    }

    fn next(&mut self) -> Option<String> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn expr(&mut self) -> Option<i64> {
        self.binary(0)
    }

    fn binary(&mut self, min_prec: u8) -> Option<i64> {
        fn prec(op: &str) -> Option<u8> {
            Some(match op {
                "|" => 1,
                "&" => 2,
                "<<" | ">>" => 3,
                "+" | "-" => 4,
                "*" | "/" | "%" => 5,
                _ => return None,
            })
        }
        let mut lhs = self.unary()?;
        loop {
            let Some(op) = self.peek() else { break };
            let Some(p) = prec(op) else { break };
            if p < min_prec {
                break;
            }
            let op = op.to_string();
            self.next();
            let rhs = self.binary(p + 1)?;
            lhs = match op.as_str() {
                "|" => lhs | rhs,
                "&" => lhs & rhs,
                "<<" => lhs.wrapping_shl(rhs as u32),
                ">>" => lhs.wrapping_shr(rhs as u32),
                "+" => lhs.wrapping_add(rhs),
                "-" => lhs.wrapping_sub(rhs),
                "*" => lhs.wrapping_mul(rhs),
                "/" => {
                    if rhs == 0 {
                        return None;
                    }
                    lhs.wrapping_div(rhs)
                }
                "%" => {
                    if rhs == 0 {
                        return None;
                    }
                    lhs.wrapping_rem(rhs)
                }
                _ => return None,
            };
        }
        Some(lhs)
    }

    fn unary(&mut self) -> Option<i64> {
        match self.peek() {
            Some("-") => {
                self.next();
                Some(self.unary()?.wrapping_neg())
            }
            Some("~") => {
                self.next();
                Some(!self.unary()?)
            }
            Some("+") => {
                self.next();
                self.unary()
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> Option<i64> {
        match self.next()?.as_str() {
            "(" => {
                let value = self.expr()?;
                if self.next().as_deref() != Some(")") {
                    return None;
                }
                Some(value)
            }
            token => {
                if let Some(value) = parse_int_literal(token) {
                    return Some(value);
                }
                self.env.get(token).copied()
            }
        }
    }
}

// ---------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------

/// Load libclang once. The toolchain is pinned to LLVM 18 (the
/// codegen links LLVM 18 via inkwell), and newer libclang versions
/// report newer CXType kinds this mapping does not know, so when
/// the LLVM 18 library is present and the user has not chosen a
/// library themselves, prefer it via `LIBCLANG_PATH`.
fn load_libclang() -> Result<(), String> {
    static LOAD: std::sync::Once = std::sync::Once::new();
    static RESULT: std::sync::Mutex<Option<Result<(), String>>> = std::sync::Mutex::new(None);
    LOAD.call_once(|| {
        if std::env::var_os("LIBCLANG_PATH").is_none()
            && Path::new("/usr/lib/llvm-18/lib/libclang.so").exists()
        {
            std::env::set_var("LIBCLANG_PATH", "/usr/lib/llvm-18/lib");
        }
        *RESULT.lock().unwrap() = Some(
            clang_sys::load()
                .map_err(|e| format!("libclang could not be loaded: {e}")),
        );
    });
    RESULT.lock().unwrap().as_ref().unwrap().clone()
}

pub fn parse_header(path: &Path, include_dirs: &[PathBuf]) -> Result<CHeaderModule, String> {
    load_libclang()?;
    let canon = std::fs::canonicalize(path)
        .map_err(|e| format!("cannot read header {}: {e}", path.display()))?;
    let target_file = normalize_path_str(&canon.to_string_lossy());
    let target_dir = canon
        .parent()
        .map(|p| normalize_path_str(&p.to_string_lossy()))
        .unwrap_or_default();

    let mut args: Vec<CString> = Vec::new();
    for dir in include_dirs {
        args.push(
            CString::new(format!("-I{}", dir.display()))
                .map_err(|_| "bad include path".to_string())?,
        );
    }
    let arg_ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    let fname = CString::new(canon.to_string_lossy().as_bytes())
        .map_err(|_| "bad header path".to_string())?;

    unsafe {
        let index = clang_createIndex(0, 0);
        let tu = clang_parseTranslationUnit(
            index,
            fname.as_ptr(),
            arg_ptrs.as_ptr(),
            arg_ptrs.len() as c_int,
            std::ptr::null_mut(),
            0,
            CXTranslationUnit_DetailedPreprocessingRecord,
        );
        if tu.is_null() {
            clang_disposeIndex(index);
            return Err(format!(
                "libclang could not parse {}",
                path.display()
            ));
        }
        let mut cx = Cx {
            tu,
            target_file,
            target_dir,
            typedefs: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            functions: Vec::new(),
            macros: Vec::new(),
            skipped: Vec::new(),
        };
        let root = clang_getTranslationUnitCursor(tu);
        cx.collect(root);
        let out = cx.generate(path);
        clang_disposeTranslationUnit(tu);
        clang_disposeIndex(index);
        Ok(out)
    }
}

impl Cx {
    fn generate(mut self, path: &Path) -> CHeaderModule {
        let mut out = String::new();
        out.push_str(&format!(
            "// Generated by eris-cheader from `{}` - do not edit.\n\
             // Mapping boundary: see SPEC section 6 and the eris-cheader crate docs.\n\n",
            path.display()
        ));

        // Struct fixpoint: a struct is generated when every field
        // maps and its layout verifies; structs depending on failed
        // structs fail in turn.
        let mut good: HashSet<String> = HashSet::new();
        let mut generated: Vec<(String, Vec<(String, String)>)> = Vec::new();
        loop {
            let mut progress = false;
            for info in &self.structs {
                let Some(name) = self.struct_name(info.cursor) else {
                    continue;
                };
                if good.contains(&name) {
                    continue;
                }
                if let Some((name, fields)) = self.try_gen_struct(info, &good) {
                    good.insert(name.clone());
                    generated.push((name, fields));
                    progress = true;
                }
            }
            if !progress {
                break;
            }
        }
        for info in &self.structs {
            if let Some(name) = self.struct_name(info.cursor) {
                if !good.contains(&name) {
                    self.skipped.push(format!(
                        "struct {name}: not mapped (bitfields, union, \
                         unmappable field, or layout mismatch)"
                    ));
                }
            }
        }
        let mut used_names: HashSet<String> = HashSet::new();
        for (name, fields) in &generated {
            if !used_names.insert(name.clone()) {
                continue;
            }
            out.push_str(&format!("export struct {name} {{\n"));
            for (fname, fty) in fields {
                out.push_str(&format!("  {fname}: {fty};\n"));
            }
            out.push_str("}\n\n");
        }

        // Functions.
        let mut variadic: HashMap<String, bool> = HashMap::new();
        let mut fn_seen: HashSet<String> = HashSet::new();
        for info in &self.functions {
            if !fn_seen.insert(info.name.clone()) || used_names.contains(&info.name) {
                continue;
            }
            let ty = cursor_type(info.cursor);
            let ret_ty = unsafe { clang_getResultType(ty) };
            let Some(ret) = self.map_type(ret_ty, &good) else {
                self.skipped.push(format!(
                    "function {}: return type does not map",
                    info.name
                ));
                continue;
            };
            let argc = unsafe { clang_getNumArgTypes(ty) };
            let mut params: Vec<String> = Vec::new();
            let mut ok = true;
            let mut param_names: HashSet<String> = HashSet::new();
            for i in 0..argc {
                let aty = unsafe { clang_getArgType(ty, i as c_uint) };
                let Some(mapped) = self.map_type(aty, &good) else {
                    ok = false;
                    break;
                };
                let arg_cursor = unsafe { clang_Cursor_getArgument(info.cursor, i as c_uint) };
                let mut pname = spelling(arg_cursor);
                if !valid_ident(&pname) || !param_names.insert(pname.clone()) {
                    pname = format!("arg{i}");
                    param_names.insert(pname.clone());
                }
                params.push(format!("{pname}: {mapped}"));
            }
            if !ok {
                self.skipped.push(format!(
                    "function {}: an argument type does not map",
                    info.name
                ));
                continue;
            }
            let is_variadic = unsafe { clang_isFunctionTypeVariadic(ty) } != 0;
            variadic.insert(info.name.clone(), is_variadic);
            out.push_str(&format!(
                "export declare function {}({}): {};\n",
                info.name,
                params.join(", "),
                ret
            ));
        }
        if !variadic.is_empty() {
            out.push('\n');
        }

        // Enum constants.
        for decl in &self.enums {
            let Some(int_name) = self.enum_int_name(*decl) else {
                continue;
            };
            let unsigned = int_name.starts_with('u');
            for child in children(*decl) {
                if kind(child) != CXCursor_EnumConstantDecl {
                    continue;
                }
                let name = spelling(child);
                if !valid_ident(&name) || !used_names.insert(name.clone()) {
                    continue;
                }
                let text = if unsigned {
                    let value = unsafe {
                        clang_getEnumConstantDeclUnsignedValue(child)
                    };
                    if value > i64::MAX as u64 {
                        continue;
                    }
                    value.to_string()
                } else {
                    unsafe { clang_getEnumConstantDeclValue(child) }.to_string()
                };
                out.push_str(&format!("export const {name}: {int_name} = {text};\n"));
            }
        }

        // #define constants, in order (later ones may reference
        // earlier ones).
        let mut env: HashMap<String, i64> = HashMap::new();
        for (name, body) in &self.macros {
            if used_names.contains(name) {
                continue;
            }
            // A single string literal without escapes.
            if body.len() == 1 {
                let token = &body[0];
                if token.len() >= 2
                    && token.starts_with('"')
                    && token.ends_with('"')
                    && !token[1..token.len() - 1].contains(['\\', '"'])
                {
                    used_names.insert(name.clone());
                    out.push_str(&format!(
                        "export const {name}: string = {token};\n"
                    ));
                    continue;
                }
            }
            let mut evaluator = Evaluator {
                tokens: body,
                pos: 0,
                env: &env,
            };
            if let Some(value) = evaluator.expr() {
                if evaluator.pos == body.len() {
                    env.insert(name.clone(), value);
                    used_names.insert(name.clone());
                    out.push_str(&format!(
                        "export const {name}: int64 = {value};\n"
                    ));
                }
            }
        }

        CHeaderModule {
            source: out,
            variadic,
            skipped: self.skipped,
        }
    }
}

// Keep the raw-pointer import used on all paths.
#[allow(dead_code)]
fn _unused(_: *mut c_void) {}
