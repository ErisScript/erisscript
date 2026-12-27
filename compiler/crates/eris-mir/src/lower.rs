//! AST -> MIR lowering (PLAN.md Phase 7.5).
//!
//! The lowering mirrors the old AST codegen's traversal *statically*:
//! it walks the same statement/expression structure with the same
//! scope, temporary-frame, loop and try stacks the codegen used
//! dynamically, and writes down as MIR statements everything the
//! codegen used to do implicitly — block structure, branch-result
//! slots, scope-exit releases, statement temporary frames, call
//! argument cleanup, finally inlining along exit paths. Where the
//! codegen's emission helpers worked on values (member dispatch,
//! method calls, JSON, printing, ...), the lowering emits one MIR
//! operation per combine step and codegen replays the helper on the
//! resulting locals.
//!
//! Produced types are computed bottom-up exactly as the codegen
//! computed them (the checker's span-keyed type map is only consulted
//! at the same places the codegen consulted it: identifier/member
//! static adjustment, conditional and nullish results, declared
//! variable types, return-type inference, object/array literal
//! target types).

use crate::types::*;
use crate::*;
use eris_checker::{CheckOutput, Type};
use eris_lexer::Span;
use eris_parser::{InterfaceMember, VariableDeclarator, 
    ArrowBody, ArrayElement, AssignmentOperator, BinaryOperator, CallArgument, CatchClause,
    ClassDecl, ClassMember, Expr, ExprKind, ForEachHead, ForEachKind, ForInit, Function, Ident,
    InterfaceDecl, Literal, LogicalOperator, MemberProperty, ObjectKey, ObjectProperty, Pattern,
    PatternElem, PatternProp, Program, Stmt, StmtKind, SwitchCase, TypeAlias, TypeExpr,
    UnaryOperator, UpdateOperator, VariableDeclaration, VariableKind,
};
use std::collections::{HashMap, HashSet};

// ======================================================================
// AST analyses ported from the AST codegen (boxed variables, captures)
// ======================================================================

fn collect_pattern_names(pattern: &Pattern, out: &mut std::collections::HashSet<String>) {
    match pattern {
        Pattern::Identifier(ident) => {
            out.insert(ident.name.clone());
        }
        Pattern::Array(elements) => {
            for element in elements {
                match element {
                    PatternElem::Pattern { pattern, .. } => collect_pattern_names(pattern, out),
                    PatternElem::Rest(inner) => collect_pattern_names(inner, out),
                    PatternElem::Hole => {}
                }
            }
        }
        Pattern::Object(properties) => {
            for property in properties {
                match property {
                    PatternProp::Field { pattern, .. } => collect_pattern_names(pattern, out),
                    PatternProp::Rest(ident) => {
                        out.insert(ident.name.clone());
                    }
                }
            }
        }
    }
}

/// Names declared anywhere in a statement list (not descending into
/// nested function bodies or class declarations).
fn collect_declared_names(stmts: &[Stmt], out: &mut std::collections::HashSet<String>) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    collect_pattern_names(&declarator.pattern, out);
                }
            }
            StmtKind::Block(body) => collect_declared_names(body, out),
            StmtKind::If { consequent, alternate, .. } => {
                collect_declared_names(std::slice::from_ref(consequent.as_ref()), out);
                if let Some(alternate) = alternate {
                    collect_declared_names(std::slice::from_ref(alternate.as_ref()), out);
                }
            }
            StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => {
                collect_declared_names(std::slice::from_ref(body.as_ref()), out)
            }
            StmtKind::ForEach { head, body, .. } => {
                if let ForEachHead::Declaration { pattern, .. } = head {
                    collect_pattern_names(pattern, out);
                }
                collect_declared_names(std::slice::from_ref(body.as_ref()), out);
            }
            StmtKind::For { init, body, .. } => {
                if let Some(init) = init {
                    if let ForInit::VariableDeclaration(decl) = &**init {
                        for declarator in &decl.declarations {
                            collect_pattern_names(&declarator.pattern, out);
                        }
                    }
                }
                collect_declared_names(std::slice::from_ref(body.as_ref()), out);
            }
            StmtKind::Try { block, handler, finalizer } => {
                collect_declared_names(block, out);
                if let Some(handler) = handler {
                    if let Some(pattern) = &handler.param {
                        collect_pattern_names(pattern, out);
                    }
                    collect_declared_names(&handler.body, out);
                }
                if let Some(finalizer) = finalizer {
                    collect_declared_names(finalizer, out);
                }
            }
            StmtKind::Switch { cases, .. } => {
                for case in cases {
                    collect_declared_names(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// A function value nested in a body: a declaration/expression with
/// a `Function` node, or an arrow (which has its own AST shape).
enum NestedFn<'a> {
    Decl(&'a Function),
    Arrow(&'a Expr),
}

/// Build a `Function` node from an arrow expression (an expression
/// body becomes a single `return`).
fn arrow_to_function(expr: &Expr) -> Function {
    let ExprKind::ArrowFunction { params, return_type, body, is_async } = &expr.kind else {
        unreachable!("arrow_to_function on a non-arrow")
    };
    let body = match body {
        ArrowBody::Block(stmts) => stmts.clone(),
        ArrowBody::Expression(e) => vec![Stmt {
            kind: StmtKind::Return(Some((**e).clone())),
            span: e.span,
        }],
    };
    Function {
        name: None,
        type_params: Vec::new(),
        params: params.clone(),
        return_type: return_type.clone(),
        body,
        is_async: *is_async,
        is_native: false,
        span: expr.span,
    }
}

/// Function values nested directly in a statement list (their own
/// bodies are not descended into: their free variables already account
/// for everything deeper).
fn collect_nested_functions_stmts<'a>(stmts: &'a [Stmt], out: &mut Vec<NestedFn<'a>>) {
    for stmt in stmts {
        collect_nested_functions_stmt(stmt, out);
    }
}

fn collect_nested_functions_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<NestedFn<'a>>) {
    match &stmt.kind {
        StmtKind::FunctionDeclaration(f) => out.push(NestedFn::Decl(f)),
        StmtKind::Expression(e) => collect_nested_functions_expr(e, out),
        StmtKind::VariableDeclaration(decl) => {
            for declarator in &decl.declarations {
                if let Some(init) = &declarator.init {
                    collect_nested_functions_expr(init, out);
                }
            }
        }
        StmtKind::Block(body) => collect_nested_functions_stmts(body, out),
        StmtKind::Return(Some(e)) => collect_nested_functions_expr(e, out),
        StmtKind::If { condition, consequent, alternate } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_stmt(consequent, out);
            if let Some(alternate) = alternate {
                collect_nested_functions_stmt(alternate, out);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                match &**init {
                    ForInit::VariableDeclaration(decl) => {
                        for declarator in &decl.declarations {
                            if let Some(init) = &declarator.init {
                                collect_nested_functions_expr(init, out);
                            }
                        }
                    }
                    ForInit::Expression(e) => collect_nested_functions_expr(e, out),
                }
            }
            if let Some(condition) = condition {
                collect_nested_functions_expr(condition, out);
            }
            if let Some(update) = update {
                collect_nested_functions_expr(update, out);
            }
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::ForEach { iterable, body, .. } => {
            collect_nested_functions_expr(iterable, out);
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::Throw(e) => collect_nested_functions_expr(e, out),
        StmtKind::Try { block, handler, finalizer } => {
            collect_nested_functions_stmts(block, out);
            if let Some(handler) = handler {
                collect_nested_functions_stmts(&handler.body, out);
            }
            if let Some(finalizer) = finalizer {
                collect_nested_functions_stmts(finalizer, out);
            }
        }
        StmtKind::Switch { discriminant, cases } => {
            collect_nested_functions_expr(discriminant, out);
            for case in cases {
                if let Some(test) = &case.test {
                    collect_nested_functions_expr(test, out);
                }
                collect_nested_functions_stmts(&case.body, out);
            }
        }
        _ => {}
    }
}

fn collect_nested_functions_expr<'a>(expr: &'a Expr, out: &mut Vec<NestedFn<'a>>) {
    match &expr.kind {
        ExprKind::Function(f) => out.push(NestedFn::Decl(f)),
        ExprKind::ArrowFunction { .. } => out.push(NestedFn::Arrow(expr)),
        ExprKind::Array(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(e) | ArrayElement::Spread(e) => {
                        collect_nested_functions_expr(e, out)
                    }
                }
            }
        }
        ExprKind::Object(properties) => {
            for property in properties {
                match property {
                    ObjectProperty::KeyValue { key, value } => {
                        if let ObjectKey::Computed(key_expr) = key {
                            collect_nested_functions_expr(key_expr, out);
                        }
                        collect_nested_functions_expr(value, out);
                    }
                    ObjectProperty::Spread(e) => collect_nested_functions_expr(e, out),
                    ObjectProperty::Method { function, .. } => out.push(NestedFn::Decl(function)),
                    ObjectProperty::Shorthand(_) => {}
                }
            }
        }
        ExprKind::Template { expressions, .. } => {
            for e in expressions {
                collect_nested_functions_expr(e, out);
            }
        }
        ExprKind::Unary { argument, .. } => collect_nested_functions_expr(argument, out),
        ExprKind::Update { argument, .. } => collect_nested_functions_expr(argument, out),
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            collect_nested_functions_expr(left, out);
            collect_nested_functions_expr(right, out);
        }
        ExprKind::Assignment { target, value, .. } => {
            collect_nested_functions_expr(target, out);
            collect_nested_functions_expr(value, out);
        }
        ExprKind::Conditional { condition, consequent, alternate } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_expr(consequent, out);
            collect_nested_functions_expr(alternate, out);
        }
        ExprKind::Call { callee, arguments, .. } => {
            collect_nested_functions_expr(callee, out);
            for arg in arguments {
                match arg {
                    CallArgument::Expression(e) | CallArgument::Spread(e) => {
                        collect_nested_functions_expr(e, out)
                    }
                }
            }
        }
        ExprKind::Member { object, property, .. } => {
            collect_nested_functions_expr(object, out);
            if let MemberProperty::Computed(e) = property {
                collect_nested_functions_expr(e, out);
            }
        }
        ExprKind::New { callee, arguments, .. } => {
            collect_nested_functions_expr(callee, out);
            if let Some(arguments) = arguments {
                for arg in arguments {
                    match arg {
                        CallArgument::Expression(e) | CallArgument::Spread(e) => {
                            collect_nested_functions_expr(e, out)
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// The free variables of a function value: names it uses that are
/// bound neither inside it nor at top level. When `bind_this` is set
/// the function binds its own `this` (function declarations and
/// expressions); arrows never do, so their `this` stays free and is
/// captured from the enclosing method.
fn free_vars_of(f: &Function, bind_this: bool) -> Vec<String> {
    struct Analyzer {
        scopes: Vec<std::collections::HashSet<String>>,
        free: Vec<String>,
        seen: std::collections::HashSet<String>,
    }
    impl Analyzer {
        fn use_name(&mut self, name: &str) {
            if self.scopes.iter().any(|scope| scope.contains(name)) {
                return;
            }
            if self.seen.insert(name.to_string()) {
                self.free.push(name.to_string());
            }
        }
        fn declare(&mut self, name: &str) {
            self.scopes.last_mut().unwrap().insert(name.to_string());
        }
        fn stmts(&mut self, stmts: &[Stmt]) {
            // Function declarations are usable throughout the block.
            for stmt in stmts {
                if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                    if let Some(name) = &f.name {
                        self.declare(&name.name);
                    }
                }
            }
            for stmt in stmts {
                self.stmt(stmt);
            }
        }
        fn stmt(&mut self, stmt: &Stmt) {
            match &stmt.kind {
                StmtKind::Block(body) => {
                    self.scopes.push(Default::default());
                    self.stmts(body);
                    self.scopes.pop();
                }
                StmtKind::Expression(e) => self.expr(e),
                StmtKind::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        if let Some(init) = &declarator.init {
                            self.expr(init);
                        }
                        let mut names = std::collections::HashSet::new();
                        collect_pattern_names(&declarator.pattern, &mut names);
                        for name in names {
                            self.declare(&name);
                        }
                    }
                }
                StmtKind::FunctionDeclaration(f) => {
                    for name in free_vars_of(f, true) {
                        self.use_name(&name);
                    }
                }
                StmtKind::Return(Some(e)) => self.expr(e),
                StmtKind::If { condition, consequent, alternate } => {
                    self.expr(condition);
                    self.stmt(consequent);
                    if let Some(alternate) = alternate {
                        self.stmt(alternate);
                    }
                }
                StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
                    self.expr(condition);
                    self.stmt(body);
                }
                StmtKind::For { init, condition, update, body } => {
                    self.scopes.push(Default::default());
                    if let Some(init) = init {
                        match &**init {
                            ForInit::VariableDeclaration(decl) => {
                                for declarator in &decl.declarations {
                                    if let Some(init) = &declarator.init {
                                        self.expr(init);
                                    }
                                    let mut names = std::collections::HashSet::new();
                                    collect_pattern_names(&declarator.pattern, &mut names);
                                    for name in names {
                                        self.declare(&name);
                                    }
                                }
                            }
                            ForInit::Expression(e) => self.expr(e),
                        }
                    }
                    if let Some(condition) = condition {
                        self.expr(condition);
                    }
                    self.stmt(body);
                    if let Some(update) = update {
                        self.expr(update);
                    }
                    self.scopes.pop();
                }
                StmtKind::ForEach { head, iterable, body, .. } => {
                    self.expr(iterable);
                    self.scopes.push(Default::default());
                    if let ForEachHead::Declaration { pattern, .. } = head {
                        let mut names = std::collections::HashSet::new();
                        collect_pattern_names(pattern, &mut names);
                        for name in names {
                            self.declare(&name);
                        }
                    }
                    self.stmt(body);
                    self.scopes.pop();
                }
                StmtKind::Throw(e) => self.expr(e),
                StmtKind::Try { block, handler, finalizer } => {
                    self.scopes.push(Default::default());
                    self.stmts(block);
                    self.scopes.pop();
                    if let Some(handler) = handler {
                        self.scopes.push(Default::default());
                        if let Some(pattern) = &handler.param {
                            let mut names = std::collections::HashSet::new();
                            collect_pattern_names(pattern, &mut names);
                            for name in names {
                                self.declare(&name);
                            }
                        }
                        self.stmts(&handler.body);
                        self.scopes.pop();
                    }
                    if let Some(finalizer) = finalizer {
                        self.scopes.push(Default::default());
                        self.stmts(finalizer);
                        self.scopes.pop();
                    }
                }
                StmtKind::Switch { discriminant, cases } => {
                    self.expr(discriminant);
                    self.scopes.push(Default::default());
                    for case in cases {
                        if let Some(test) = &case.test {
                            self.expr(test);
                        }
                        self.stmts(&case.body);
                    }
                    self.scopes.pop();
                }
                _ => {}
            }
        }
        fn expr(&mut self, expr: &Expr) {
            match &expr.kind {
                ExprKind::Identifier(ident) => self.use_name(&ident.name),
                ExprKind::This | ExprKind::Super => self.use_name("this"),
                ExprKind::Function(f) => {
                    for name in free_vars_of(f, true) {
                        self.use_name(&name);
                    }
                }
                ExprKind::ArrowFunction { .. } => {
                    let owned = arrow_to_function(expr);
                    for name in free_vars_of(&owned, false) {
                        self.use_name(&name);
                    }
                }
                ExprKind::Array(elements) => {
                    for element in elements {
                        match element {
                            ArrayElement::Expression(e) | ArrayElement::Spread(e) => {
                                self.expr(e)
                            }
                        }
                    }
                }
                ExprKind::Object(properties) => {
                    for property in properties {
                        match property {
                            ObjectProperty::KeyValue { key, value } => {
                                if let ObjectKey::Computed(key_expr) = key {
                                    self.expr(key_expr);
                                }
                                self.expr(value);
                            }
                            ObjectProperty::Shorthand(ident) => self.use_name(&ident.name),
                            ObjectProperty::Spread(e) => self.expr(e),
                            ObjectProperty::Method { function, .. } => {
                                for name in free_vars_of(function, false) {
                                    self.use_name(&name);
                                }
                            }
                        }
                    }
                }
                ExprKind::Template { expressions, .. } => {
                    for e in expressions {
                        self.expr(e);
                    }
                }
                ExprKind::Unary { argument, .. } => self.expr(argument),
                ExprKind::Update { argument, .. } => self.expr(argument),
                ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
                    self.expr(left);
                    self.expr(right);
                }
                ExprKind::Assignment { target, value, .. } => {
                    self.expr(target);
                    self.expr(value);
                }
                ExprKind::Conditional { condition, consequent, alternate } => {
                    self.expr(condition);
                    self.expr(consequent);
                    self.expr(alternate);
                }
                ExprKind::Call { callee, arguments, .. } => {
                    self.expr(callee);
                    for arg in arguments {
                        match arg {
                            CallArgument::Expression(e) | CallArgument::Spread(e) => {
                                self.expr(e)
                            }
                        }
                    }
                }
                ExprKind::Member { object, property, .. } => {
                    self.expr(object);
                    if let MemberProperty::Computed(e) = property {
                        self.expr(e);
                    }
                }
                ExprKind::New { callee, arguments, .. } => {
                    self.expr(callee);
                    if let Some(arguments) = arguments {
                        for arg in arguments {
                            match arg {
                                CallArgument::Expression(e) | CallArgument::Spread(e) => {
                                    self.expr(e)
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut analyzer = Analyzer {
        scopes: vec![Default::default()],
        free: Vec::new(),
        seen: Default::default(),
    };
    for param in &f.params {
        let mut names = std::collections::HashSet::new();
        collect_pattern_names(&param.pattern, &mut names);
        for name in names {
            analyzer.declare(&name);
        }
    }
    if bind_this {
        analyzer.declare("this");
    }
    analyzer.stmts(&f.body);
    analyzer.free
}


/// The names declared in `f` that must live in capture cells because
/// a nested function value captures them (ported from codegen).
fn compute_boxed(f: &Function, bind_this: bool) -> HashSet<String> {
    let mut declared = HashSet::new();
    for param in &f.params {
        collect_pattern_names(&param.pattern, &mut declared);
    }
    if bind_this {
        declared.insert("this".to_string());
    }
    collect_declared_names(&f.body, &mut declared);
    let mut boxed = HashSet::new();
    let mut nested: Vec<NestedFn<'_>> = Vec::new();
    collect_nested_functions_stmts(&f.body, &mut nested);
    for g in nested {
        match g {
            NestedFn::Decl(g) => {
                for name in free_vars_of(g, true) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
            NestedFn::Arrow(e) => {
                let owned = arrow_to_function(e);
                for name in free_vars_of(&owned, false) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
        }
    }
    boxed
}

/// Boxed-variable analysis for a bare statement list (the main body).
fn compute_boxed_stmts(stmts: &[Stmt]) -> HashSet<String> {
    let mut declared = HashSet::new();
    collect_declared_names(stmts, &mut declared);
    let mut boxed = HashSet::new();
    let mut nested: Vec<NestedFn<'_>> = Vec::new();
    collect_nested_functions_stmts(stmts, &mut nested);
    for g in nested {
        match g {
            NestedFn::Decl(g) => {
                for name in free_vars_of(g, true) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
            NestedFn::Arrow(e) => {
                let owned = arrow_to_function(e);
                for name in free_vars_of(&owned, false) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
        }
    }
    boxed
}

// ======================================================================
// The lowerer
// ======================================================================

pub struct Lowerer<'a> {
    program: &'a Program,
    expr_types: &'a HashMap<usize, Type>,
    generic_calls: &'a HashMap<usize, (usize, Vec<Type>)>,
    /// Phase 9: the checker's C-function table (merged name ->
    /// symbol/variadic) and value-type table (name -> fields).
    c_functions: &'a HashMap<String, eris_checker::CFnInfo>,
    value_types: &'a HashMap<String, Vec<(String, Type)>>,
    // Declaration tables under construction.
    fn_decls: Vec<MirFnDecl>,
    decl_by_span: HashMap<usize, usize>,
    classes: Vec<MirClass>,
    class_by_name: HashMap<String, usize>,
    interfaces: Vec<InterfaceDecl>,
    interface_by_name: HashMap<String, usize>,
    aliases: Vec<TypeAlias>,
    alias_by_name: HashMap<String, usize>,
    bodies: Vec<Option<MirBody>>,
    body_by_span: HashMap<usize, BodyId>,
    /// AST function nodes by span start (mirrors codegen's
    /// `functions_by_span`).
    fn_by_span: HashMap<usize, &'a Function>,
    /// AST class declarations by name.
    class_ast: HashMap<String, &'a ClassDecl>,
    globals: Vec<MirGlobal>,
    /// Function declarations visible at program level (name -> decl).
    program_fns: HashMap<String, usize>,
    /// Errors accumulated (lowering stops at the first, like codegen).
    failed: Option<MirError>,
    /// The reserved body id of `main`.
    main_placeholder: BodyId,
}

type LResult<T> = Result<T, MirError>;

fn err<T>(span: Span, message: impl Into<String>) -> LResult<T> {
    Err(MirError::new(message, span))
}

fn unsupported<T>(span: Span, what: &str) -> LResult<T> {
    Err(MirError::unsupported(span, what))
}

impl<'a> Lowerer<'a> {
    fn new(program: &'a Program, check: &'a CheckOutput) -> Self {
        let mut l = Lowerer {
            program,
            expr_types: &check.expr_types,
            generic_calls: &check.generic_calls,
            c_functions: &check.c_functions,
            value_types: &check.value_types,
            fn_decls: Vec::new(),
            decl_by_span: HashMap::new(),
            classes: Vec::new(),
            class_by_name: HashMap::new(),
            interfaces: Vec::new(),
            interface_by_name: HashMap::new(),
            aliases: Vec::new(),
            alias_by_name: HashMap::new(),
            bodies: Vec::new(),
            body_by_span: HashMap::new(),
            fn_by_span: HashMap::new(),
            class_ast: HashMap::new(),
            globals: Vec::new(),
            program_fns: HashMap::new(),
            failed: None,
            main_placeholder: 0,
        };
        l.main_placeholder = l.new_body_placeholder();
        l
    }
}

impl<'a> Lowerer<'a> {
    fn expr_ty(&self, expr: &Expr) -> Type {
        self.expr_types.get(&expr.span.start).cloned().unwrap_or(Type::Never)
    }

    /// Resolve a function AST node to its declaration index.
    /// `decl_by_span` alone is not enough: span starts collide
    /// across module files (every file's offsets start at 0), and
    /// with generated C-header modules in the program (hundreds of
    /// declarations at dense offsets) a collision is guaranteed.
    /// Confirm the candidate by name — names in the merged program
    /// are module-prefixed, hence unique per scope — and fall back
    /// to a name+span search.
    fn decl_for_fn(&self, f: &Function) -> Option<usize> {
        let want = f.name.as_ref().map(|n| n.name.as_str());
        if let Some(&idx) = self.decl_by_span.get(&f.span.start) {
            if self.fn_decls[idx].name.as_deref() == want {
                return Some(idx);
            }
        }
        self.fn_decls
            .iter()
            .position(|d| d.name.as_deref() == want && d.span.start == f.span.start)
    }

    fn alias_map(&self) -> HashMap<String, &TypeAlias> {
        self.aliases.iter().map(|a| (a.name.name.clone(), a)).collect()
    }

    fn resolve_type(&self, ty: &TypeExpr) -> Type {
        crate::types::fix_value_types(
            &resolve_type_expr_as(ty, &self.alias_map(), &HashMap::new()),
            self.value_types,
        )
    }

    fn resolve_type_subst(&self, ty: &TypeExpr, subst: &HashMap<String, Type>) -> Type {
        crate::types::fix_value_types(
            &resolve_type_expr_as(ty, &self.alias_map(), subst),
            self.value_types,
        )
    }

    fn class_names(&self) -> HashMap<String, ()> {
        self.class_by_name.keys().map(|k| (k.clone(), ())).collect()
    }

    fn interface_names(&self) -> HashMap<String, ()> {
        self.interface_by_name.keys().map(|k| (k.clone(), ())).collect()
    }

    fn check_supported(&self, ty: &Type, span: Span) -> LResult<()> {
        // Types mentioning type variables are checked at
        // instantiation time in codegen, with concrete types.
        if types::contains_typevar(ty) {
            return Ok(());
        }
        check_supported_type(ty, span, &self.class_names(), &self.interface_names())
    }

    /// The signature of a function, mirroring codegen's
    /// `fn_signature`: (param bind names, param types, rest index,
    /// return type). Types are resolved with the given substitution
    /// (type parameters in scope map to `TypeVar`s at lowering time).
    fn fn_signature(
        &self,
        f: &Function,
        subst: &HashMap<String, Type>,
    ) -> LResult<(Vec<String>, Vec<Type>, Option<usize>, Type)> {
        let mut param_names = Vec::new();
        let mut param_tys = Vec::new();
        let mut rest = None;
        for (i, param) in f.params.iter().enumerate() {
            if param.rest {
                rest = Some(i);
            }
            let ty = if let Some(annotation) = &param.ty {
                self.resolve_type_subst(annotation, subst)
            } else if let Some(default) = &param.default {
                self.expr_ty(default)
            } else {
                return err(
                    param.span,
                    "cannot determine the type of this parameter".to_string(),
                );
            };
            self.check_supported(&ty, param.span)?;
            param_names.push(param_bind_name(i, &param.pattern));
            param_tys.push(ty);
        }
        let ret = if let Some(annotation) = &f.return_type {
            let resolved = self.resolve_type_subst(annotation, subst);
            // An async function may be annotated with the caller-
            // visible `Promise<T>` (TS style) or the plain payload
            // type `T`; either way the body returns the unwrapped
            // payload. Callers re-wrap (see `decl_ret_ty`). Mirrors
            // the checker's unwrap in `check_function_ctx`.
            if f.is_async {
                match resolved {
                    Type::Named(name, mut args) if name == "Promise" && args.len() == 1 => {
                        args.remove(0)
                    }
                    other => other,
                }
            } else {
                resolved
            }
        } else {
            self.infer_return_type(f)?
        };
        self.check_supported(&ret, f.span)?;
        Ok((param_names, param_tys, rest, ret))
    }

    /// Infer a function's return type from its `return` statements
    /// (codegen's `infer_return_type`).
    fn infer_return_type(&self, f: &Function) -> LResult<Type> {
        fn collect<'b>(stmts: &'b [Stmt], out: &mut Vec<&'b Expr>) {
            for stmt in stmts {
                match &stmt.kind {
                    StmtKind::Return(Some(expr)) => out.push(expr),
                    StmtKind::Block(body) => collect(body, out),
                    StmtKind::If { consequent, alternate, .. } => {
                        collect(std::slice::from_ref(consequent.as_ref()), out);
                        if let Some(alternate) = alternate {
                            collect(std::slice::from_ref(alternate.as_ref()), out);
                        }
                    }
                    StmtKind::While { body, .. }
                    | StmtKind::DoWhile { body, .. }
                    | StmtKind::For { body, .. }
                    | StmtKind::ForEach { body, .. } => {
                        collect(std::slice::from_ref(body.as_ref()), out)
                    }
                    StmtKind::Try { block, handler, finalizer } => {
                        collect(block, out);
                        if let Some(handler) = handler {
                            collect(&handler.body, out);
                        }
                        if let Some(finalizer) = finalizer {
                            collect(finalizer, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut returns = Vec::new();
        collect(&f.body, &mut returns);
        let mut result: Option<Type> = None;
        for expr in returns {
            let ty = self.expr_ty(expr);
            result = Some(match result {
                None => ty,
                Some(prev) => {
                    if prev == ty {
                        ty
                    } else if let Some(joined) = join_types(&prev, &ty) {
                        joined
                    } else {
                        return err(expr.span, "cannot infer one return type for this function");
                    }
                }
            });
        }
        Ok(result.unwrap_or(Type::Void))
    }

    /// The declared type of a variable (codegen's
    /// `declared_var_type`).
    fn declared_var_type(
        &self,
        subst: &HashMap<String, Type>,
        declarator: &eris_parser::VariableDeclarator,
    ) -> LResult<Type> {
        if let Some(annotation) = &declarator.ty {
            return Ok(self.resolve_type_subst(annotation, subst));
        }
        if let Some(init) = &declarator.init {
            return Ok(self.expr_ty(init));
        }
        err(declarator.span, "cannot determine the variable's type")
    }

    // ------------------------------------------------------------------
    // Transcription: declarations and body placeholders
    // ------------------------------------------------------------------

    fn new_body_placeholder(&mut self) -> BodyId {
        self.bodies.push(None);
        self.bodies.len() - 1
    }

    fn register_fn(
        &mut self,
        f: &'a Function,
        class: Option<String>,
        is_static: bool,
    ) -> usize {
        let decl_idx = self.fn_decls.len();
        self.fn_by_span.insert(f.span.start, f);
        let body = if f.is_native { None } else { Some(self.new_body_placeholder()) };
        if let Some(b) = body {
            self.body_by_span.insert(f.span.start, b);
        }
        let params = f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| MirParam {
                bind_name: param_bind_name(i, &p.pattern),
                pattern: p.pattern.clone(),
                ty: p.ty.clone(),
                default: None, // filled when the owning body is lowered
                optional: p.optional,
                rest: p.rest,
                span: p.span,
            })
            .collect();
        self.fn_decls.push(MirFnDecl {
            span: f.span,
            name: f.name.as_ref().map(|n| n.name.clone()),
            type_params: f.type_params.iter().map(|t| t.name.clone()).collect(),
            params,
            return_type: f.return_type.clone(),
            is_async: f.is_async,
            is_native: f.is_native,
            body,
            is_method: class.is_some(),
            is_static,
            class,
        });
        self.decl_by_span.insert(f.span.start, decl_idx);
        decl_idx
    }

    /// Walk the whole program's statement structure collecting
    /// declarations, mirroring codegen's `scan_program`.
    fn transcribe(&mut self) {
        let program = self.program;
        // Interfaces and aliases: top level only.
        for stmt in &program.body {
            match &stmt.kind {
                StmtKind::InterfaceDeclaration(decl) => {
                    self.interface_by_name.insert(decl.name.name.clone(), self.interfaces.len());
                    self.interfaces.push(decl.clone());
                }
                StmtKind::TypeAliasDeclaration(alias) => {
                    self.alias_by_name.insert(alias.name.name.clone(), self.aliases.len());
                    self.aliases.push(alias.clone());
                }
                _ => {}
            }
        }
        for stmt in &program.body {
            self.transcribe_stmt(stmt);
        }
        // Program-level function scope.
        for stmt in &program.body {
            if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                if let Some(name) = &f.name {
                    if let Some(idx) = self.decl_for_fn(f) {
                        self.program_fns.insert(name.name.clone(), idx);
                    }
                }
            }
        }
    }

    fn transcribe_stmt(&mut self, stmt: &'a Stmt) {
        match &stmt.kind {
            StmtKind::FunctionDeclaration(f) => {
                self.register_fn(f, None, false);
                self.transcribe_stmts(&f.body);
            }
            StmtKind::ClassDeclaration(decl) => {
                self.transcribe_class(decl);
            }
            StmtKind::Block(body) => self.transcribe_stmts(body),
            StmtKind::Unsafe(body) => self.transcribe_stmts(body),
            StmtKind::If { consequent, alternate, .. } => {
                self.transcribe_stmt(consequent);
                if let Some(alternate) = alternate {
                    self.transcribe_stmt(alternate);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::ForEach { body, .. } => self.transcribe_stmt(body),
            StmtKind::Try { block, handler, finalizer } => {
                self.transcribe_stmts(block);
                if let Some(handler) = handler {
                    self.transcribe_stmts(&handler.body);
                }
                if let Some(finalizer) = finalizer {
                    self.transcribe_stmts(finalizer);
                }
            }
            StmtKind::Switch { cases, .. } => {
                for case in cases {
                    self.transcribe_stmts(&case.body);
                }
            }
            _ => {}
        }
    }

    fn transcribe_stmts(&mut self, stmts: &'a [Stmt]) {
        for stmt in stmts {
            self.transcribe_stmt(stmt);
        }
    }

    fn transcribe_class(&mut self, decl: &'a ClassDecl) {
        self.class_ast.insert(decl.name.name.clone(), decl);
        let class_idx = self.classes.len();
        self.class_by_name.insert(decl.name.name.clone(), class_idx);
        let mut members = Vec::new();
        for member in &decl.members {
            match member {
                ClassMember::Field { name, ty, init: _, optional, is_static, span } => {
                    members.push(MirMember::Field {
                        name: name.name.clone(),
                        ty: ty.clone(),
                        init: None, // filled below
                        optional: *optional,
                        is_static: *is_static,
                        span: *span,
                    });
                }
                ClassMember::Method { function, is_static } => {
                    let decl_idx = self.register_fn(function, Some(decl.name.name.clone()), *is_static);
                    self.transcribe_stmts(&function.body);
                    members.push(MirMember::Method { decl: decl_idx, is_static: *is_static });
                }
            }
        }
        // Field initializer bodies get placeholders (lowered with the
        // class's context).
        let mut init_bodies: Vec<Option<BodyId>> = Vec::new();
        for member in &decl.members {
            if let ClassMember::Field { init: Some(_), .. } = member {
                init_bodies.push(Some(self.new_body_placeholder()));
            } else {
                init_bodies.push(None);
            }
        }
        let mut i = 0;
        for member in members.iter_mut() {
            if let MirMember::Field { init, .. } = member {
                *init = init_bodies[i];
            }
            i += 1;
        }
        self.classes.push(MirClass {
            name: decl.name.name.clone(),
            type_params: decl.type_params.iter().map(|t| t.name.clone()).collect(),
            extends: decl.extends.clone(),
            implements: decl.implements.clone(),
            members,
            span: decl.span,
            is_value: decl.is_value,
            ctor_init: None,
        });
    }
}

// ======================================================================
// Body building
// ======================================================================

#[derive(Debug, Default)]
struct ScopeB {
    vars: HashMap<String, LocalId>,
    order: Vec<LocalId>,
}

impl ScopeB {
    fn insert(&mut self, name: String, local: LocalId) {
        if !self.vars.contains_key(&name) {
            self.order.push(local);
        }
        self.vars.insert(name, local);
    }
}

#[derive(Debug, Clone, Copy)]
struct TempB {
    local: LocalId,
    consumed: bool,
}

#[derive(Debug, Clone, Copy)]
struct LoopB {
    break_b: BlockId,
    continue_b: BlockId,
    var_depth: usize,
    temp_mark: usize,
    is_switch: bool,
}

#[derive(Debug)]
struct TryB<'a> {
    finally: Option<&'a [Stmt]>,
    loop_depth: usize,
    var_depth: usize,
    temp_mark: usize,
    handler_gone: bool,
    in_finally: bool,
    in_catch: bool,
    /// The block exceptions land in while this try is innermost
    /// (its catch/finally landing pad).
    landing: BlockId,
    /// The block holding this try's `Setjmp` terminator.
    setjmp_block: BlockId,
}

/// One body under construction: the static mirror of the old
/// codegen's per-function generation state.
struct BodyB<'a> {
    name: String,
    span: Span,
    locals: Vec<MirLocal>,
    blocks: Vec<MirBlock>,
    cur: BlockId,
    dead: bool,
    scopes: Vec<ScopeB>,
    fn_scopes: Vec<HashMap<String, usize>>,
    temps: Vec<TempB>,
    temp_marks: Vec<usize>,
    loops: Vec<LoopB>,
    trys: Vec<TryB<'a>>,
    boxed: HashSet<String>,
    ret_ty: Type,
    /// Generic type parameters in scope (the enclosing class's, then
    /// the function's own); annotations resolve them to `TypeVar`s.
    type_params: Vec<String>,
    class_ctx: Option<(String, Vec<Type>)>,
    prefix: BodyPrefix,
    this_local: Option<LocalId>,
    capture_count: usize,
    param_count: usize,
    result_ty: Option<Type>,
    decl: Option<usize>,
    /// Phase 8: this body is async (function flag, or the main body
    /// once a top-level await is seen).
    is_async: bool,
    /// Phase 8: per-block innermost-try landing snapshot, parallel
    /// to `blocks`; maintained by `emit`/`set_term`.
    block_landing: Vec<Option<BlockId>>,
    /// Set by statement positions whose value is discarded (an
    /// expression statement, a `for` init/update) when the statement
    /// expression is directly an assignment. `gen_assignment` takes
    /// (clears) it on entry, so it applies only to that outermost
    /// assignment, never to assignments nested inside its
    /// sub-expressions; the member-assignment lowering then skips
    /// producing the assignment's result value.
    discard_result: bool,
}

fn zero_span() -> Span {
    Span { start: 0, end: 0, line: 0, col: 0 }
}

impl<'a> BodyB<'a> {
    fn new(name: String, span: Span) -> Self {
        BodyB {
            name,
            span,
            locals: Vec::new(),
            blocks: vec![MirBlock {
                stmts: Vec::new(),
                term: MirTerm { span, kind: MirTermKind::Unreachable },
            }],
            cur: 0,
            dead: false,
            scopes: Vec::new(),
            fn_scopes: Vec::new(),
            temps: Vec::new(),
            temp_marks: Vec::new(),
            loops: Vec::new(),
            trys: Vec::new(),
            boxed: HashSet::new(),
            ret_ty: Type::Void,
            type_params: Vec::new(),
            class_ctx: None,
            prefix: BodyPrefix::None,
            this_local: None,
            capture_count: 0,
            param_count: 0,
            result_ty: None,
            decl: None,
            is_async: false,
            block_landing: vec![None],
            discard_result: false,
        }
    }

    /// The landing block of the innermost try whose handler is
    /// currently active (not consumed, not its own catch/finally).
    fn current_landing(&self) -> Option<BlockId> {
        self.trys
            .iter()
            .rev()
            .find(|t| !t.in_catch && !t.in_finally && !t.handler_gone)
            .map(|t| t.landing)
    }

    fn snapshot_landing(&mut self) {
        let landing = self.current_landing();
        if self.block_landing.len() <= self.cur {
            self.block_landing.resize(self.blocks.len(), None);
        }
        // Monotone: a block that runs under a handler keeps that
        // landing. The try's own exit emissions (HandlerPop, the
        // finally body) snapshot `None` for the same block after
        // the handler is marked gone — they must not erase the
        // landing the try body itself recorded.
        if landing.is_some() {
            self.block_landing[self.cur] = landing;
        }
    }

    fn finish(mut self) -> MirBody {
        self.block_landing.resize(self.blocks.len(), None);
        let block_landing = std::mem::take(&mut self.block_landing);
        MirBody {
            span: self.span,
            name: self.name,
            locals: self.locals,
            blocks: self.blocks,
            prefix: self.prefix,
            this_local: self.this_local,
            capture_count: self.capture_count,
            param_count: self.param_count,
            result_ty: self.result_ty,
            decl: self.decl,
            ret_ty: self.ret_ty,
            is_async: self.is_async,
            block_landing,
            frame_locals: Vec::new(),
            async_states: Vec::new(),
        }
    }

    fn subst(&self) -> HashMap<String, Type> {
        self.type_params
            .iter()
            .map(|n| (n.clone(), Type::TypeVar(n.clone())))
            .collect()
    }

    // -- locals ----------------------------------------------------

    fn new_local(&mut self, name: Option<String>, ty: Type, kind: LocalKind) -> LocalId {
        self.locals.push(MirLocal { name, ty, kind });
        self.locals.len() - 1
    }

    fn local_ty(&self, id: LocalId) -> Type {
        self.locals[id].ty.clone()
    }

    fn set_local_ty(&mut self, id: LocalId, ty: Type) {
        self.locals[id].ty = ty;
    }

    fn var_kind(&self, name: &str) -> LocalKind {
        if self.boxed.contains(name) {
            LocalKind::Cell
        } else {
            LocalKind::Slot
        }
    }

    /// Declare a variable in the current scope (mirrors codegen's
    /// `declare_var`): a local of the right kind plus a
    /// `DeclareLocal` statement at this point.
    fn declare_var(&mut self, name: &str, ty: &Type, span: Span) -> LocalId {
        let kind = self.var_kind(name);
        let id = self.new_local(Some(name.to_string()), ty.clone(), kind);
        self.emit(MirStmtKind::DeclareLocal(id), span);
        self.scopes.last_mut().unwrap().insert(name.to_string(), id);
        id
    }

    fn lookup_var(&self, name: &str) -> Option<LocalId> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.vars.get(name) {
                return Some(*v);
            }
        }
        None
    }

    fn lookup_fn(&self, name: &str) -> Option<usize> {
        for scope in self.fn_scopes.iter().rev() {
            if let Some(d) = scope.get(name) {
                return Some(*d);
            }
        }
        None
    }

    // -- blocks ----------------------------------------------------

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(MirBlock {
            stmts: Vec::new(),
            term: MirTerm { span: zero_span(), kind: MirTermKind::Unreachable },
        });
        self.block_landing.push(None);
        self.blocks.len() - 1
    }

    fn emit(&mut self, kind: MirStmtKind, span: Span) {
        if self.dead {
            return;
        }
        self.snapshot_landing();
        self.blocks[self.cur].stmts.push(MirStmt { span, kind });
    }

    /// Phase 8: guard a compound read-modify-write on a cell local
    /// (cells are the shared variables). Returns whether a guard was
    /// emitted (slot locals are task-private and never guarded).
    fn guard_cell(&mut self, var: LocalId, span: Span) -> bool {
        if self.locals[var].kind == LocalKind::Cell {
            self.emit(MirStmtKind::GuardCell(var), span);
            true
        } else {
            false
        }
    }

    fn unguard(&mut self, span: Span) {
        self.emit(MirStmtKind::Unguard, span);
    }

    fn set_term(&mut self, kind: MirTermKind, span: Span) {
        self.snapshot_landing();
        self.blocks[self.cur].term = MirTerm { span, kind };
        self.dead = true;
    }

    fn goto(&mut self, target: BlockId, span: Span) {
        if !self.dead {
            self.set_term(MirTermKind::Goto(target), span);
        }
    }

    fn switch_to(&mut self, block: BlockId) {
        self.cur = block;
        self.dead = false;
    }

    // -- temporaries -----------------------------------------------

    fn register_temp(&mut self, local: LocalId) {
        if self.temps.iter().any(|t| t.local == local) {
            return;
        }
        self.temps.push(TempB { local, consumed: false });
    }

    fn consume_temp(&mut self, local: LocalId) {
        if let Some(t) = self.temps.iter_mut().rev().find(|t| t.local == local) {
            t.consumed = true;
        }
    }

    fn is_temp(&self, local: LocalId) -> bool {
        self.temps.iter().any(|t| t.local == local)
    }

    fn begin_temp_frame(&mut self) {
        self.temp_marks.push(self.temps.len());
    }

    fn release_temps_from(&mut self, mark: usize, span: Span) {
        let mark = mark.min(self.temps.len());
        let pending: Vec<LocalId> = (mark..self.temps.len())
            .rev()
            .filter(|&i| !self.temps[i].consumed)
            .map(|i| self.temps[i].local)
            .collect();
        self.temps.truncate(mark);
        for local in pending {
            self.emit(MirStmtKind::Release(local), span);
        }
    }

    fn end_temp_frame(&mut self, span: Span) {
        let mark = self.temp_marks.pop().unwrap_or(0);
        self.release_temps_from(mark, span);
    }

    fn close_temp_frame_noemit(&mut self) {
        let mark = self.temp_marks.pop().unwrap_or(0);
        let mark = mark.min(self.temps.len());
        self.temps.truncate(mark);
    }

    /// Produce a value: create a fresh local, emit the assignment,
    /// and register it as a temporary when it owns a heap reference
    /// (mirrors the codegen's `reg_temp` discipline).
    fn produce(&mut self, ty: &Type, op: MirOp, span: Span) -> LocalId {
        self.produce_reg(ty, op, span, true)
    }

    fn produce_reg(&mut self, ty: &Type, op: MirOp, span: Span, register: bool) -> LocalId {
        let id = self.new_local(None, ty.clone(), LocalKind::Slot);
        self.emit(MirStmtKind::Assign { dst: id, op }, span);
        if register && is_heap_owning(ty) {
            self.register_temp(id);
        }
        id
    }

    /// A plain store of an already-produced value into a result
    /// local (branch merges, loop state): no ownership change.
    fn store_plain(&mut self, dst: LocalId, src: LocalId, span: Span) {
        self.emit(
            MirStmtKind::Assign { dst, op: MirOp::RawLoad(src) },
            span,
        );
    }

    // -- scopes ------------------------------------------------------

    /// Release every variable in scopes at index >= `depth`,
    /// innermost scope first, reverse declaration order within a
    /// scope (mirrors `release_scopes_from`). Cell locals release
    /// their cell; slot locals release when they own a heap value.
    fn release_scopes_from(&mut self, depth: usize, span: Span) {
        for i in (depth..self.scopes.len()).rev() {
            let order = self.scopes[i].order.clone();
            for local in order.iter().rev() {
                // Env-prefix capture locals are borrowed from the
                // closure's environment: the body never acquires a
                // reference to a capture cell (codegen binds the
                // cell pointer straight out of the env struct), so
                // it must not release one either — releasing here
                // consumed the env's own reference on the first call
                // and freed the cell under the still-live closure on
                // the second. The env owns the cells and releases
                // them when the closure object dies.
                if matches!(self.prefix, BodyPrefix::Env)
                    && (*local as usize) < self.capture_count
                {
                    continue;
                }
                let info = &self.locals[*local];
                if info.kind == LocalKind::Cell || is_heap_owning(&info.ty) {
                    self.emit(MirStmtKind::Release(*local), span);
                }
            }
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(ScopeB::default());
        self.fn_scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
        self.fn_scopes.pop();
    }
}

// ======================================================================
// Body construction (functions, closures, small bodies, ctor inits)
// ======================================================================

struct FnBodySpec<'a> {
    f: &'a Function,
    decl: Option<usize>,
    name: String,
    prefix: BodyPrefix,
    this_ty: Option<Type>,
    captures: Vec<(String, Type)>,
    class_ctx: Option<(String, Vec<Type>)>,
    type_params: Vec<String>,
    fn_scopes: Vec<HashMap<String, usize>>,
    sig_override: Option<(Vec<Type>, Type)>,
}

impl<'a> Lowerer<'a> {
    /// Build (once) the body of a function-like construct into its
    /// reserved placeholder.
    fn build_fn_body(&mut self, body_id: BodyId, spec: FnBodySpec<'a>) -> LResult<()> {
        if self.bodies[body_id].is_some() {
            return Ok(());
        }
        let f = spec.f;
        // Reserve the placeholder against recursive re-entry.
        self.bodies[body_id] = Some(MirBody {
            span: f.span,
            name: spec.name.clone(),
            locals: Vec::new(),
            blocks: Vec::new(),
            prefix: spec.prefix,
            this_local: None,
            capture_count: 0,
            param_count: 0,
            result_ty: None,
            decl: spec.decl,
            ret_ty: Type::Void,
            is_async: false,
            block_landing: Vec::new(),
            frame_locals: Vec::new(),
            async_states: Vec::new(),
        });
        let subst: HashMap<String, Type> = spec
            .type_params
            .iter()
            .map(|n| (n.clone(), Type::TypeVar(n.clone())))
            .collect();
        let (param_names, param_tys, _rest, ret) = match &spec.sig_override {
            Some((tys, ret)) => {
                let names = f
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| param_bind_name(i, &p.pattern))
                    .collect();
                (names, tys.clone(), f.params.iter().position(|p| p.rest), ret.clone())
            }
            None => {
                let (names, tys, rest, ret) = self.fn_signature(f, &subst)?;
                (names, tys, rest, ret)
            }
        };
        // Parameter default bodies (they may be spliced into any
        // call site, so they are built before the body itself).
        if let Some(decl_idx) = spec.decl {
            let defaults: Vec<Option<&Expr>> =
                f.params.iter().map(|p| p.default.as_ref()).collect();
            for (i, default) in defaults.iter().enumerate() {
                if let Some(default_expr) = default {
                    if self.fn_decls[decl_idx].params[i].default.is_none() {
                        let seed_vars: Vec<(String, Type)> = param_names
                            .iter()
                            .cloned()
                            .zip(param_tys.iter().cloned())
                            .collect();
                        let id = self.build_expr_body(ExprBodySpec {
                            body_id: None,
                            expr: default_expr,
                            name: format!("{} default {}", spec.name, param_names[i]),
                            fn_scopes: spec.fn_scopes.clone(),
                            vars: seed_vars,
                            this_ty: None,
                            type_params: spec.type_params.clone(),
                            class_ctx: spec.class_ctx.clone(),
                        })?;
                        self.fn_decls[decl_idx].params[i].default = Some(id);
                    }
                }
            }
        }
        let boxed = compute_boxed(f, matches!(spec.prefix, BodyPrefix::This));
        let mut b = BodyB::new(spec.name.clone(), f.span);
        b.is_async = f.is_async;
        b.ret_ty = ret.clone();
        b.type_params = spec.type_params.clone();
        b.class_ctx = spec.class_ctx.clone();
        b.prefix = spec.prefix;
        b.decl = spec.decl;
        b.boxed = boxed;
        b.fn_scopes = spec.fn_scopes.clone();
        b.push_scope();
        // Prefix bindings.
        match spec.prefix {
            BodyPrefix::This => {
                let this_ty = spec.this_ty.clone().unwrap_or(Type::Never);
                let kind = b.var_kind("this");
                let id = b.new_local(Some("this".to_string()), this_ty, kind);
                b.this_local = Some(id);
                b.scopes.last_mut().unwrap().insert("this".to_string(), id);
            }
            BodyPrefix::Env => {
                b.capture_count = spec.captures.len();
                for (name, ty) in &spec.captures {
                    let id = b.new_local(Some(name.clone()), ty.clone(), LocalKind::Cell);
                    b.scopes.last_mut().unwrap().insert(name.clone(), id);
                }
            }
            BodyPrefix::None => {}
        }
        // Parameters.
        b.param_count = f.params.len();
        let mut param_locals: Vec<LocalId> = Vec::new();
        for (i, param) in f.params.iter().enumerate() {
            let bind = &param_names[i];
            let kind = b.var_kind(bind);
            let id = b.new_local(Some(bind.clone()), param_tys[i].clone(), kind);
            param_locals.push(id);
            b.scopes.last_mut().unwrap().insert(bind.clone(), id);
        }
        // Destructuring parameters bind in the prologue.
        for (i, param) in f.params.iter().enumerate() {
            if matches!(param.pattern, Pattern::Identifier(_)) {
                continue;
            }
            let src = b.produce(&param_tys[i].clone(), MirOp::Copy(param_locals[i]), param.span);
            self.bind_pattern(&mut b, &param.pattern, src, param.span)?;
        }
        // Body.
        self.block(&mut b, &f.body)?;
        // Fallthrough: release the parameter scope, then return /
        // panic (mirrors gen_body).
        if !b.dead {
            b.release_scopes_from(0, f.span);
            if ret == Type::Void {
                b.set_term(MirTermKind::Return(None), f.span);
            } else {
                b.emit(
                    MirStmtKind::Op(MirOp::PanicMsg(
                        "function ended without returning a value".to_string(),
                    )),
                    f.span,
                );
                b.set_term(MirTermKind::Unreachable, f.span);
            }
        }
        self.bodies[body_id] = Some(b.finish());
        Ok(())
    }

    /// Build a small expression body (parameter default, field or
    /// static initializer): seed variables, evaluate the expression,
    /// return its value. The result is consumed by the return; the
    /// body's own intermediate temporaries are released first (they
    /// are dead once the value exists — the same points the old
    /// codegen's frames released them).
    fn build_expr_body(&mut self, spec: ExprBodySpec<'a>) -> LResult<BodyId> {
        let body_id = match spec.body_id {
            Some(id) => id,
            None => self.new_body_placeholder(),
        };
        let mut b = BodyB::new(spec.name.clone(), spec.expr.span);
        b.type_params = spec.type_params.clone();
        b.class_ctx = spec.class_ctx.clone();
        b.fn_scopes = spec.fn_scopes.clone();
        b.result_ty = None;
        b.push_scope();
        if let Some(this_ty) = &spec.this_ty {
            let id = b.new_local(Some("this".to_string()), this_ty.clone(), LocalKind::Slot);
            b.this_local = Some(id);
            b.scopes.last_mut().unwrap().insert("this".to_string(), id);
        }
        b.param_count = spec.vars.len();
        for (name, ty) in &spec.vars {
            let id = b.new_local(Some(name.clone()), ty.clone(), LocalKind::Slot);
            b.scopes.last_mut().unwrap().insert(name.clone(), id);
        }
        let (value, ty) = self.expr(&mut b, spec.expr)?;
        b.result_ty = Some(ty);
        b.consume_temp(value);
        b.release_temps_from(0, spec.expr.span);
        b.set_term(MirTermKind::Return(Some(value)), spec.expr.span);
        self.bodies[body_id] = Some(b.finish());
        Ok(body_id)
    }
}

struct ExprBodySpec<'a> {
    /// Fill this reserved body slot instead of allocating a new one
    /// (field initializers reserve their body id at transcribe time).
    body_id: Option<BodyId>,
    expr: &'a Expr,
    name: String,
    fn_scopes: Vec<HashMap<String, usize>>,
    /// Seed variables (parameter defaults: the function's params).
    vars: Vec<(String, Type)>,
    /// When set, a `this` local of this type is bound first.
    this_ty: Option<Type>,
    type_params: Vec<String>,
    class_ctx: Option<(String, Vec<Type>)>,
}

// ======================================================================
// Statement lowering
// ======================================================================

impl<'a> Lowerer<'a> {
    /// Whether codegen's `convert` for `source -> target` re-uses the
    /// source value's own heap reference — a pure re-interpretation
    /// with no new object: the nullable wrap of the same inner type
    /// (`wrap_nullable` returns the value itself), the nullable
    /// unwrap of the same inner type (`unwrap_nullable` returns the
    /// value itself for heap payloads), a nullable-to-nullable or
    /// nullable-to-inner conversion whose inner conversion re-uses,
    /// and a class value viewed as one of its base classes
    /// (codegen's `is_ancestor` arm). Productive conversions
    /// (union/interface boxing, shape copies, string
    /// materialisation) build a new value and are NOT transfers:
    /// the source keeps its ownership.
    fn convert_transfers_source(&self, source: &Type, target: &Type) -> bool {
        match (source, target) {
            (s, Type::Nullable(inner)) if **inner == *s => true,
            (Type::Nullable(a), Type::Nullable(b)) => {
                self.convert_transfers_source(a, b)
            }
            (Type::Nullable(inner), t) if **inner == *t => true,
            (Type::Nullable(inner), t) => self.convert_transfers_source(inner, t),
            (Type::Named(..), Type::Named(..)) => {
                self.named_convert_transfers(source, target)
            }
            _ => false,
        }
    }

    /// Class -> base class, mirroring codegen's `is_ancestor` walk.
    /// Interface targets are excluded: they box (`box_iface`), which
    /// is productive even when the target is also an ancestor.
    fn named_convert_transfers(&self, source: &Type, target: &Type) -> bool {
        let Type::Named(target_name, _) = target else {
            return false;
        };
        if self.interfaces.iter().any(|i| i.name.name == *target_name) {
            return false;
        }
        let mut current = source.clone();
        for _ in 0..64 {
            if current == *target {
                return true;
            }
            let Type::Named(name, args) = &current else {
                return false;
            };
            let Some(&decl) = self.class_ast.get(name) else {
                return false;
            };
            let Some(extends) = &decl.extends else {
                return false;
            };
            let subst: HashMap<String, Type> = self.classes[self.class_by_name[name]]
                .type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            current = self.resolve_type_subst(extends, &subst);
        }
        false
    }

    /// Convert a produced value to a target type (mirrors codegen's
    /// `convert`): identity when the types match, otherwise a
    /// `Convert` op whose result is NOT a registered temporary (the
    /// converted value's ownership passes to the immediate sink, or
    /// is a borrowed view of the source temporary).
    fn convert(&mut self, b: &mut BodyB<'a>, value: LocalId, target: &Type, span: Span) -> LocalId {
        if b.local_ty(value) == *target {
            return value;
        }
        b.produce_reg(target, MirOp::Convert { src: value, target: target.clone() }, span, false)
    }

    /// Convert a value for a sink that consumes the converted value
    /// (a store, a return, a literal element): when the conversion
    /// re-interprets the source's own heap reference (see
    /// `convert_transfers_source`), the sink takes over the SOURCE
    /// temporary's reference through the result, so consume the
    /// source too — otherwise the temp-frame cleanup releases the
    /// very reference the sink now holds (the stored element then
    /// dangles once the producing scope exits). For productive
    /// conversions the result is a new object and the source keeps
    /// its ownership, released as usual.
    fn convert_for_sink(
        &mut self,
        b: &mut BodyB<'a>,
        value: LocalId,
        target: &Type,
        span: Span,
    ) -> LocalId {
        let src_ty = b.local_ty(value).clone();
        let cv = self.convert(b, value, target, span);
        if cv != value && self.convert_transfers_source(&src_ty, target) {
            b.consume_temp(value);
        }
        cv
    }

    /// `store_var`: convert to the variable's type, consume the
    /// temporary, store (the store releases the old content).
    fn store_local(&mut self, b: &mut BodyB<'a>, local: LocalId, value: LocalId, span: Span) {
        let ty = b.local_ty(local);
        let value = self.convert_for_sink(b, value, &ty, span);
        b.consume_temp(value);
        b.emit(MirStmtKind::StoreLocal { local, src: value }, span);
    }

    /// Assignment to a top-level (global) variable: convert +
    /// consume + StoreGlobal, mirroring `store_local`.
    fn store_global(
        &mut self,
        b: &mut BodyB<'a>,
        name: &str,
        ty: &Type,
        value: LocalId,
        span: Span,
    ) {
        let value = self.convert_for_sink(b, value, ty, span);
        b.consume_temp(value);
        b.emit(
            MirStmtKind::StoreGlobal { name: name.to_string(), src: value },
            span,
        );
    }

    /// `store_result_slots`: convert + store, no retain, no consume.
    fn store_result(&mut self, b: &mut BodyB<'a>, dst: LocalId, value: LocalId, span: Span) {
        let ty = b.local_ty(dst);
        let value = self.convert(b, value, &ty, span);
        b.store_plain(dst, value, span);
    }

    /// `store_branch_result`: convert + store + retain on behalf of
    /// the slots, then release temporaries from `mark` inside this
    /// branch.
    fn store_branch_result(
        &mut self,
        b: &mut BodyB<'a>,
        dst: LocalId,
        value: LocalId,
        mark: usize,
        span: Span,
    ) {
        let ty = b.local_ty(dst);
        let value = self.convert(b, value, &ty, span);
        b.store_plain(dst, value, span);
        if is_heap_owning(&ty) {
            b.emit(MirStmtKind::Retain(dst), span);
        }
        b.release_temps_from(mark, span);
    }

    /// `load_result_slots` (retain + register) or
    /// `load_result_slots_owned` (adopt the retained reference).
    fn load_result(&mut self, b: &mut BodyB<'a>, dst: LocalId, span: Span, owned: bool) -> LocalId {
        let ty = b.local_ty(dst);
        if owned {
            b.produce(&ty, MirOp::RawLoad(dst), span)
        } else {
            b.produce(&ty, MirOp::Copy(dst), span)
        }
    }

    fn block(&mut self, b: &mut BodyB<'a>, stmts: &'a [Stmt]) -> LResult<()> {
        b.push_scope();
        for s in stmts {
            if let StmtKind::FunctionDeclaration(f) = &s.kind {
                if let Some(name) = &f.name {
                    if let Some(decl) = self.decl_for_fn(f) {
                        b.fn_scopes.last_mut().unwrap().insert(name.name.clone(), decl);
                    }
                }
            }
        }
        let mut result = Ok(());
        for s in stmts {
            if b.dead {
                break;
            }
            if let Err(e) = self.stmt(b, s) {
                result = Err(e);
                break;
            }
        }
        if !b.dead {
            let depth = b.scopes.len() - 1;
            b.release_scopes_from(depth, s_span(stmts));
        }
        b.pop_scope();
        result
    }

    fn stmt(&mut self, b: &mut BodyB<'a>, s: &'a Stmt) -> LResult<()> {
        b.begin_temp_frame();
        let result = self.stmt_inner(b, s);
        if b.dead {
            b.close_temp_frame_noemit();
        } else {
            b.end_temp_frame(s.span);
        }
        result
    }

    fn stmt_inner(&mut self, b: &mut BodyB<'a>, s: &'a Stmt) -> LResult<()> {
        match &s.kind {
            StmtKind::Empty => Ok(()),
            StmtKind::Expression(e) => {
                let discard = self.begin_discard(b, e);
                let result = self.expr(b, e);
                if discard {
                    b.discard_result = false;
                }
                result?;
                Ok(())
            }
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    self.gen_var_declarator(b, decl, declarator)?;
                }
                Ok(())
            }
            StmtKind::FunctionDeclaration(f) => {
                let Some(decl_idx) = self.decl_for_fn(f) else {
                    return Ok(());
                };
                let body_id = self.fn_decls[decl_idx]
                    .body
                    .expect("function declaration without a body");
                let mut tp: Vec<String> = b.type_params.clone();
                for t in &f.type_params {
                    if !tp.contains(&t.name) {
                        tp.push(t.name.clone());
                    }
                }
                self.build_fn_body(
                    body_id,
                    FnBodySpec {
                        f,
                        decl: Some(decl_idx),
                        name: f.name.as_ref().map(|n| n.name.clone()).unwrap_or_default(),
                        prefix: BodyPrefix::None,
                        this_ty: None,
                        captures: Vec::new(),
                        class_ctx: b.class_ctx.clone(),
                        type_params: tp,
                        fn_scopes: b.fn_scopes.clone(),
                        sig_override: None,
                    },
                )?;
                b.emit(MirStmtKind::Op(MirOp::GenFnBody { decl: decl_idx }), s.span);
                Ok(())
            }
            StmtKind::ClassDeclaration(decl) => {
                // Nested class declarations (top-level classes are
                // handled by the main-body lowering): generic nested
                // classes are not supported.
                if !decl.type_params.is_empty() {
                    return Err(MirError::unsupported(s.span, "nested generic classes"));
                }
                b.emit(
                    MirStmtKind::Op(MirOp::GenClassBodies { class: decl.name.name.clone() }),
                    s.span,
                );
                Ok(())
            }
            StmtKind::InterfaceDeclaration(_) | StmtKind::TypeAliasDeclaration(_) => Ok(()),
            StmtKind::Return(value) => self.gen_return(b, value.as_ref(), s.span),
            StmtKind::If { condition, consequent, alternate } => {
                self.gen_if(b, condition, consequent, alternate.as_deref(), s.span)
            }
            StmtKind::While { condition, body } => {
                self.gen_while(b, condition, body, false, s.span)
            }
            StmtKind::DoWhile { body, condition } => {
                self.gen_while(b, condition, body, true, s.span)
            }
            StmtKind::For { init, condition, update, body } => self.gen_for(
                b,
                init.as_deref(),
                condition.as_ref(),
                update.as_ref(),
                body,
                s.span,
            ),
            StmtKind::ForEach { kind, head, iterable, body } => {
                self.gen_for_each(b, *kind, head, iterable, body, s.span)
            }
            StmtKind::Break(_) => self.gen_break(b, s.span),
            StmtKind::Continue(_) => self.gen_continue(b, s.span),
            StmtKind::Throw(value) => self.gen_throw(b, value, s.span),
            StmtKind::Try { block, handler, finalizer } => {
                self.gen_try(b, block, handler.as_ref(), finalizer.as_deref(), s.span)
            }
            StmtKind::Switch { discriminant, cases } => {
                self.gen_switch(b, discriminant, cases, s.span)
            }
            StmtKind::Block(stmts) => self.block(b, stmts),
            // Phase 9: `unsafe {}` is a plain block for lowering —
            // the boundary discipline is the checker's.
            StmtKind::Unsafe(stmts) => self.block(b, stmts),
        }
    }

    fn gen_return(&mut self, b: &mut BodyB<'a>, value: Option<&'a Expr>, span: Span) -> LResult<()> {
        let ret_ty = b.ret_ty.clone();
        let mut ret_local = None;
        if let Some(e) = value {
            let (v, _) = self.expr(b, e)?;
            if ret_ty != Type::Void {
                // The returned value's ownership transfers to the
                // caller; `convert_for_sink` consumes the source
                // temporary too when the conversion only re-interprets
                // its reference.
                let cv = self.convert_for_sink(b, v, &ret_ty, span);
                b.consume_temp(cv);
                ret_local = Some(cv);
            }
        }
        if self.unwind_finallys(b, true, span)? {
            return Ok(());
        }
        b.release_temps_from(0, span);
        b.release_scopes_from(0, span);
        b.set_term(MirTermKind::Return(ret_local), span);
        Ok(())
    }

    fn gen_break(&mut self, b: &mut BodyB<'a>, span: Span) -> LResult<()> {
        let Some(target) = b.loops.last().copied() else {
            return Err(MirError::msg(span, "`break` outside of a loop"));
        };
        if self.unwind_finallys(b, false, span)? {
            return Ok(());
        }
        b.release_temps_from(target.temp_mark, span);
        b.release_scopes_from(target.var_depth, span);
        b.goto(target.break_b, span);
        Ok(())
    }

    fn gen_continue(&mut self, b: &mut BodyB<'a>, span: Span) -> LResult<()> {
        let Some(target) = b.loops.iter().rev().find(|l| !l.is_switch).copied() else {
            return Err(MirError::msg(span, "`continue` outside of a loop"));
        };
        if self.unwind_finallys(b, false, span)? {
            return Ok(());
        }
        b.release_temps_from(target.temp_mark, span);
        b.release_scopes_from(target.var_depth, span);
        b.goto(target.continue_b, span);
        Ok(())
    }

    /// Run the finally blocks of enclosing trys (mirrors codegen's
    /// `unwind_finallys`). Returns true when a finally exited, which
    /// replaces the pending exit.
    fn unwind_finallys(&mut self, b: &mut BodyB<'a>, all: bool, span: Span) -> LResult<bool> {
        // The HandlerPop for an exit is emitted per exit path: the
        // runtime handler is live on every path through the try body,
        // so each return/break/continue lowered here needs its own
        // pop in its own blocks. `handler_gone` therefore only
        // describes the path currently being emitted (it is set
        // while this exit's finally runs, when the pop has already
        // been emitted on this path); it is restored before
        // returning so that sibling exits lowered later still see
        // the handler as live. (Marking it permanently made the
        // second and later exits of a try body skip their pop,
        // leaving a stale handler on the runtime stack that a later
        // throw would longjmp into.)
        let mut flipped: Vec<usize> = Vec::new();
        let result = self.unwind_finallys_inner(b, all, span, &mut flipped);
        for i in flipped {
            if i < b.trys.len() {
                b.trys[i].handler_gone = false;
            }
        }
        result
    }

    fn unwind_finallys_inner(
        &mut self,
        b: &mut BodyB<'a>,
        all: bool,
        span: Span,
        flipped: &mut Vec<usize>,
    ) -> LResult<bool> {
        let mut i = b.trys.len();
        while i > 0 {
            i -= 1;
            if b.trys[i].in_finally {
                continue;
            }
            if !all && b.trys[i].loop_depth != b.loops.len() {
                continue;
            }
            if !b.trys[i].handler_gone {
                b.trys[i].handler_gone = true;
                flipped.push(i);
                b.emit(MirStmtKind::HandlerPop, span);
            }
            if let Some(finally) = b.trys[i].finally {
                b.trys[i].in_finally = true;
                let result = self.block(b, finally);
                if i < b.trys.len() {
                    b.trys[i].in_finally = false;
                }
                result?;
                if b.dead {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn gen_throw(&mut self, b: &mut BodyB<'a>, value: &'a Expr, span: Span) -> LResult<()> {
        let (v, vty) = self.expr(b, value)?;
        let obj = match &vty {
            Type::Error => {
                b.consume_temp(v);
                v
            }
            t if types::is_stringy(t) => {
                b.produce_reg(&Type::Error, MirOp::ErrorNew { src: v }, span, false)
            }
            other => {
                return Err(MirError::msg(
                    span,
                    format!("cannot throw a value of type `{other}`"),
                ))
            }
        };
        let mut i = b.trys.len();
        loop {
            if i == 0 {
                break;
            }
            i -= 1;
            let (in_catch, in_finally, handler_gone, finally, var_depth, temp_mark) = {
                let c = &b.trys[i];
                (c.in_catch, c.in_finally, c.handler_gone, c.finally, c.var_depth, c.temp_mark)
            };
            if in_catch || in_finally {
                // Same per-path discipline as `unwind_finallys`: a
                // pop emitted here belongs to this throw's path only;
                // restore the flag so sibling paths lowered later
                // still see the handler state of their own region.
                let was_gone = handler_gone;
                if !handler_gone {
                    b.trys[i].handler_gone = true;
                    b.emit(MirStmtKind::HandlerPop, span);
                }
                if let Some(fin) = finally {
                    if !in_finally {
                        b.trys[i].in_finally = true;
                        let result = self.block(b, fin);
                        if i < b.trys.len() {
                            b.trys[i].in_finally = false;
                        }
                        if i < b.trys.len() {
                            b.trys[i].handler_gone = was_gone;
                        }
                        result?;
                        if b.dead {
                            return Ok(());
                        }
                    }
                }
                if i < b.trys.len() {
                    b.trys[i].handler_gone = was_gone;
                }
                continue;
            }
            b.release_scopes_from(var_depth, span);
            b.release_temps_from(temp_mark, span);
            break;
        }
        b.set_term(MirTermKind::Throw(obj), span);
        Ok(())
    }

    fn gen_try(
        &mut self,
        b: &mut BodyB<'a>,
        block_stmts: &'a [Stmt],
        handler: Option<&'a CatchClause>,
        finalizer: Option<&'a [Stmt]>,
        span: Span,
    ) -> LResult<()> {
        let body_bb = b.new_block();
        let landing_bb = b.new_block();
        let after_bb = b.new_block();
        let setjmp_block = b.cur;
        b.set_term(MirTermKind::Setjmp { normal: body_bb, landing: landing_bb }, span);
        b.trys.push(TryB {
            finally: finalizer,
            loop_depth: b.loops.len(),
            var_depth: b.scopes.len(),
            temp_mark: b.temp_marks.last().copied().unwrap_or(0),
            handler_gone: false,
            in_finally: false,
            in_catch: false,
            landing: landing_bb,
            setjmp_block,
        });
        // ---- try body + normal exit ----
        b.switch_to(body_bb);
        self.block(b, block_stmts)?;
        if !b.dead {
            let idx = b.trys.len() - 1;
            b.trys[idx].handler_gone = true;
            b.emit(MirStmtKind::HandlerPop, span);
            if let Some(finally) = finalizer {
                b.trys[idx].in_finally = true;
                let r = self.block(b, finally);
                if idx < b.trys.len() {
                    b.trys[idx].in_finally = false;
                }
                r?;
            }
            if !b.dead {
                b.goto(after_bb, span);
            }
        }
        // ---- landing path ----
        if let Some(ctx) = b.trys.last_mut() {
            ctx.handler_gone = true;
        }
        b.switch_to(landing_bb);
        if let Some(catch) = handler {
            b.push_scope();
            let catch_depth = b.scopes.len() - 1;
            let exc_kind = b.var_kind("exc");
            let exc_local = b.new_local(Some("exc".to_string()), Type::Error, exc_kind);
            b.emit(MirStmtKind::DeclareLocal(exc_local), span);
            b.emit(
                MirStmtKind::Assign { dst: exc_local, op: MirOp::CatchValue },
                span,
            );
            match &catch.param {
                Some(Pattern::Identifier(ident)) => {
                    b.scopes.last_mut().unwrap().insert(ident.name.clone(), exc_local);
                }
                Some(pattern) => {
                    b.scopes
                        .last_mut()
                        .unwrap()
                        .insert("\u{1}exc".to_string(), exc_local);
                    let loaded = b.produce(&Type::Error, MirOp::Copy(exc_local), span);
                    self.bind_pattern(b, pattern, loaded, span)?;
                }
                None => {
                    b.scopes
                        .last_mut()
                        .unwrap()
                        .insert("\u{1}exc".to_string(), exc_local);
                }
            }
            let idx = b.trys.len() - 1;
            b.trys[idx].in_catch = true;
            let catch_result = self.block(b, &catch.body);
            if idx < b.trys.len() {
                b.trys[idx].in_catch = false;
            }
            catch_result?;
            let catch_done = !b.dead;
            if catch_done {
                b.release_scopes_from(catch_depth, span);
            }
            b.pop_scope();
            if catch_done {
                if let Some(finally) = finalizer {
                    let idx = b.trys.len() - 1;
                    b.trys[idx].in_finally = true;
                    let r = self.block(b, finally);
                    if idx < b.trys.len() {
                        b.trys[idx].in_finally = false;
                    }
                    r?;
                }
                if !b.dead {
                    b.goto(after_bb, span);
                }
            }
        } else {
            let exc_tmp = b.new_local(None, Type::Error, LocalKind::Slot);
            b.emit(
                MirStmtKind::Assign { dst: exc_tmp, op: MirOp::CatchValue },
                span,
            );
            if let Some(finally) = finalizer {
                let idx = b.trys.len() - 1;
                b.trys[idx].in_finally = true;
                let r = self.block(b, finally);
                if idx < b.trys.len() {
                    b.trys[idx].in_finally = false;
                }
                r?;
            }
            if !b.dead {
                b.set_term(MirTermKind::Rethrow(exc_tmp), span);
            }
        }
        b.trys.pop();
        b.switch_to(after_bb);
        Ok(())
    }

    // ------------------------------------------------------------------
    // Variable declarations and patterns
    // ------------------------------------------------------------------

    fn gen_var_declarator(
        &mut self,
        b: &mut BodyB<'a>,
        decl: &'a VariableDeclaration,
        declarator: &'a VariableDeclarator,
    ) -> LResult<()> {
        let ty = self.declared_var_type(&b.subst(), declarator)?;
        self.check_supported(&ty, declarator.span)?;
        match &declarator.pattern {
            Pattern::Identifier(ident) => {
                let local = b.declare_var(&ident.name, &ty, declarator.span);
                if let Some(init) = &declarator.init {
                    let (value, value_ty) = self.expr(b, init)?;
                    if declarator.ty.is_none() {
                        // The declared type came from the checker's
                        // span-keyed `expr_ty`, whose key — a
                        // file-relative span start — collides
                        // across merged modules (the module
                        // linker's documented limitation), so an
                        // unannotated local can be declared with
                        // another file's expression type. The
                        // evaluated type is computed structurally
                        // and is the truth; adopt it before the
                        // store and all later uses. (The declared
                        // type still served the initializer's own
                        // evaluation — a closure capturing the
                        // variable itself resolves against it.)
                        b.set_local_ty(local, value_ty);
                    }
                    self.store_local(b, local, value, declarator.span);
                }
                Ok(())
            }
            pattern => {
                let value = match &declarator.init {
                    Some(init) => self.expr(b, init)?.0,
                    None => b.produce_reg(&ty, MirOp::Zero, declarator.span, false),
                };
                let value = self.convert(b, value, &ty, declarator.span);
                self.bind_pattern(b, pattern, value, declarator.span)
            }
        }
    }

    /// Bind an owned value to a destructuring pattern's variables
    /// (mirrors codegen's `bind_pattern_value`).
    fn bind_pattern(
        &mut self,
        b: &mut BodyB<'a>,
        pattern: &'a Pattern,
        value: LocalId,
        span: Span,
    ) -> LResult<()> {
        match pattern {
            Pattern::Identifier(ident) => {
                let ty = b.local_ty(value);
                let local = b.declare_var(&ident.name, &ty, span);
                self.store_local(b, local, value, span);
                Ok(())
            }
            Pattern::Array(elements) => {
                let source_ty = b.local_ty(value);
                match &source_ty {
                    Type::Array(elem) => {
                        let elem = (**elem).clone();
                        for (i, element) in elements.iter().enumerate() {
                            match element {
                                PatternElem::Hole => {}
                                PatternElem::Rest(inner) => {
                                    let rest = b.produce(
                                        &source_ty,
                                        MirOp::ArrayRest {
                                            arr: value,
                                            from: i as i64,
                                            elem_ty: elem.clone(),
                                        },
                                        span,
                                    );
                                    self.bind_pattern(b, inner, rest, span)?;
                                }
                                PatternElem::Pattern { pattern, default } => {
                                    let idx = b.produce_reg(
                                        &Type::Int64,
                                        MirOp::ConstInt(format!("{i}")),
                                        span,
                                        false,
                                    );
                                    let piece = if matches!(&elem, Type::Nullable(_)) {
                                        let len = b.produce_reg(
                                            &Type::Int64,
                                            MirOp::ArrayLength { arr: value },
                                            span,
                                            false,
                                        );
                                        let in_range = b.produce_reg(
                                            &Type::Bool,
                                            MirOp::Binary {
                                                op: BinaryOperator::LessThan,
                                                l: idx,
                                                r: len,
                                            },
                                            span,
                                            false,
                                        );
                                        let result =
                                            b.new_local(None, elem.clone(), LocalKind::Slot);
                                        let some_bb = b.new_block();
                                        let none_bb = b.new_block();
                                        let end_bb = b.new_block();
                                        b.set_term(
                                            MirTermKind::Branch {
                                                cond: in_range,
                                                then_b: some_bb,
                                                else_b: none_bb,
                                            },
                                            span,
                                        );
                                        b.switch_to(some_bb);
                                        let piece = b.produce_reg(
                                            &elem,
                                            MirOp::LoadElement {
                                                arr: value,
                                                index: idx,
                                                elem_ty: elem.clone(),
                                                retain: true,
                                            },
                                            span,
                                            false,
                                        );
                                        b.store_plain(result, piece, span);
                                        b.goto(end_bb, span);
                                        b.switch_to(none_bb);
                                        let zero = b.produce_reg(&elem, MirOp::Zero, span, false);
                                        b.store_plain(result, zero, span);
                                        b.goto(end_bb, span);
                                        b.switch_to(end_bb);
                                        self.load_result(b, result, span, false)
                                    } else {
                                        b.emit(
                                            MirStmtKind::Op(MirOp::BoundsCheck {
                                                arr: value,
                                                index: idx,
                                            }),
                                            span,
                                        );
                                        b.produce(
                                            &elem,
                                            MirOp::LoadElement {
                                                arr: value,
                                                index: idx,
                                                elem_ty: elem.clone(),
                                                retain: true,
                                            },
                                            span,
                                        )
                                    };
                                    self.bind_pattern_piece(
                                        b,
                                        pattern,
                                        piece,
                                        default.as_ref(),
                                        span,
                                    )?;
                                }
                            }
                        }
                    }
                    Type::Tuple(items) => {
                        let items = items.clone();
                        for (i, element) in elements.iter().enumerate() {
                            match element {
                                PatternElem::Hole => {}
                                PatternElem::Rest(inner) => {
                                    let rest_ty =
                                        Type::Tuple(items[i.min(items.len())..].to_vec());
                                    let rest = b.produce(
                                        &rest_ty,
                                        MirOp::TupleRest {
                                            src: value,
                                            from: i,
                                            target: rest_ty.clone(),
                                        },
                                        span,
                                    );
                                    self.bind_pattern(b, inner, rest, span)?;
                                }
                                PatternElem::Pattern { pattern, default } => {
                                    let piece = b.produce(
                                        &items[i],
                                        MirOp::LoadTupleField { obj: value, index: i },
                                        span,
                                    );
                                    self.bind_pattern_piece(
                                        b,
                                        pattern,
                                        piece,
                                        default.as_ref(),
                                        span,
                                    )?;
                                }
                            }
                        }
                    }
                    _ => {
                        return Err(MirError::msg(
                            span,
                            format!("cannot destructure a value of type `{source_ty}`"),
                        ))
                    }
                }
                b.consume_temp(value);
                b.emit(MirStmtKind::Release(value), span);
                Ok(())
            }
            Pattern::Object(properties) => {
                let source_ty = b.local_ty(value);
                let mut used: HashSet<String> = HashSet::new();
                for property in properties {
                    match property {
                        PatternProp::Field { key, pattern, default, .. } => {
                            used.insert(key.clone());
                            let piece = b.produce(
                                &field_ty_of(&source_ty, key).unwrap_or(Type::Never),
                                MirOp::LoadNamedField { obj: value, name: key.clone() },
                                span,
                            );
                            self.bind_pattern_piece(b, pattern, piece, default.as_ref(), span)?;
                        }
                        PatternProp::Rest(ident) => {
                            let Type::Object(fields) = &source_ty else {
                                return Err(MirError::unsupported(
                                    span,
                                    "object rest patterns on class/interface values",
                                ));
                            };
                            let rest_fields: Vec<(String, Type)> = fields
                                .iter()
                                .filter(|(name, _)| !used.contains(name))
                                .cloned()
                                .collect();
                            let rest_ty = Type::object(rest_fields);
                            let rest = b.produce(
                                &rest_ty,
                                MirOp::ObjectRest { src: value, target: rest_ty.clone() },
                                span,
                            );
                            let local = b.declare_var(&ident.name, &rest_ty, span);
                            self.store_local(b, local, rest, span);
                        }
                    }
                }
                b.consume_temp(value);
                b.emit(MirStmtKind::Release(value), span);
                Ok(())
            }
        }
    }

    fn bind_pattern_piece(
        &mut self,
        b: &mut BodyB<'a>,
        pattern: &'a Pattern,
        piece: LocalId,
        default: Option<&'a Expr>,
        span: Span,
    ) -> LResult<()> {
        let Some(default) = default else {
            return self.bind_pattern(b, pattern, piece, span);
        };
        let piece_ty = b.local_ty(piece);
        if !matches!(piece_ty, Type::Nullable(_)) {
            return self.bind_pattern(b, pattern, piece, span);
        }
        let inner_ty = types::unwrap_type(&piece_ty);
        let present = b.produce(
            &Type::Bool,
            MirOp::NullablePresent { src: piece },
            span,
        );
        let result = b.new_local(None, inner_ty.clone(), LocalKind::Slot);
        let some_bb = b.new_block();
        let none_bb = b.new_block();
        let end_bb = b.new_block();
        b.set_term(
            MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
            span,
        );
        b.switch_to(some_bb);
        let unwrapped = b.produce_reg(
            &inner_ty,
            MirOp::UnwrapNullable { src: piece, inner: inner_ty.clone() },
            span,
            false,
        );
        b.store_plain(result, unwrapped, span);
        b.goto(end_bb, span);
        b.switch_to(none_bb);
        let (fallback, _) = self.expr(b, default)?;
        let fallback = self.convert(b, fallback, &inner_ty, span);
        b.store_plain(result, fallback, span);
        b.goto(end_bb, span);
        b.switch_to(end_bb);
        let value = self.load_result(b, result, span, false);
        self.bind_pattern(b, pattern, value, span)
    }
}

/// The span used for a block's scope-release statements: the last
/// statement's span (releases carry no user-visible location of
/// their own; the old codegen used the statement span of whichever
/// construct triggered the release).
fn s_span(stmts: &[Stmt]) -> Span {
    stmts.last().map(|s| s.span).unwrap_or_else(zero_span)
}

/// The declared field type of `key` on an object-shaped type, for
/// typing pattern pieces (the emitter re-derives it from layouts).
fn field_ty_of(ty: &Type, key: &str) -> Option<Type> {
    match ty {
        Type::Object(fields) => fields.iter().find(|(n, _)| n == key).map(|(_, t)| t.clone()),
        _ => None,
    }
}

// ======================================================================
// Control-flow statements
// ======================================================================

impl<'a> Lowerer<'a> {
    /// Evaluate an expression and immediately release the
    /// temporaries it created (the condition / init / update pattern
    /// of the old codegen): the value itself is a scalar at these
    /// sites, everything else it produced is dead.
    fn expr_releasing(&mut self, b: &mut BodyB<'a>, e: &'a Expr) -> LResult<(LocalId, Type)> {
        let mark = b.temps.len();
        let result = self.expr(b, e)?;
        b.release_temps_from(mark, e.span);
        Ok(result)
    }

    /// Arm the discard flag (see `BodyB::discard_result`) for an
    /// expression evaluated in a position that discards its value,
    /// when the expression is directly an assignment. Returns
    /// whether the flag was set; the caller clears it once the
    /// evaluation finishes. Nested assignments never see the flag:
    /// `gen_assignment` takes it on entry, before any sub-expression
    /// is evaluated.
    fn begin_discard(&self, b: &mut BodyB<'a>, e: &'a Expr) -> bool {
        if matches!(e.kind, ExprKind::Assignment { .. }) {
            b.discard_result = true;
            true
        } else {
            false
        }
    }

    fn gen_if(
        &mut self,
        b: &mut BodyB<'a>,
        condition: &'a Expr,
        consequent: &'a Stmt,
        alternate: Option<&'a Stmt>,
        span: Span,
    ) -> LResult<()> {
        let (cond, _) = self.expr_releasing(b, condition)?;
        let then_bb = b.new_block();
        let else_bb = alternate.map(|_| b.new_block());
        let end_bb = b.new_block();
        b.set_term(
            MirTermKind::Branch { cond, then_b: then_bb, else_b: else_bb.unwrap_or(end_bb) },
            span,
        );
        b.switch_to(then_bb);
        self.stmt(b, consequent)?;
        b.goto(end_bb, span);
        if let (Some(alternate), Some(else_bb)) = (alternate, else_bb) {
            b.switch_to(else_bb);
            self.stmt(b, alternate)?;
            b.goto(end_bb, span);
        }
        b.switch_to(end_bb);
        Ok(())
    }

    fn gen_while(
        &mut self,
        b: &mut BodyB<'a>,
        condition: &'a Expr,
        body: &'a Stmt,
        do_first: bool,
        span: Span,
    ) -> LResult<()> {
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let end_bb = b.new_block();
        if do_first {
            b.goto(body_bb, span);
        } else {
            b.goto(cond_bb, span);
        }
        // Body (entered first for do-while).
        b.switch_to(body_bb);
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: cond_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temp_marks.last().copied().unwrap_or(0),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        b.goto(cond_bb, span);
        // Condition.
        b.switch_to(cond_bb);
        let (cond, _) = self.expr_releasing(b, condition)?;
        b.set_term(
            MirTermKind::Branch { cond, then_b: body_bb, else_b: end_bb },
            span,
        );
        b.switch_to(end_bb);
        Ok(())
    }

    fn gen_for(
        &mut self,
        b: &mut BodyB<'a>,
        init: Option<&'a ForInit>,
        condition: Option<&'a Expr>,
        update: Option<&'a Expr>,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        b.push_scope();
        if let Some(init) = init {
            match init {
                ForInit::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        self.gen_var_declarator(b, decl, declarator)?;
                    }
                }
                ForInit::Expression(e) => {
                    let discard = self.begin_discard(b, e);
                    let result = self.expr_releasing(b, e);
                    if discard {
                        b.discard_result = false;
                    }
                    result?;
                }
            }
        }
        // JS: `let`/`const` in a for head create a FRESH binding per
        // iteration. For head variables that are boxed (captured by a
        // closure), collect their locals now: the loop tail rebinds
        // each one (copy the value out, release the old cell, declare
        // a fresh cell, store the value) so closures created in an
        // iteration keep that iteration's cell, while the update
        // expression runs on the next iteration's binding — exactly
        // the JS evaluation order.
        let mut rebind_vars: Vec<LocalId> = Vec::new();
        if let Some(ForInit::VariableDeclaration(decl)) = init {
            let mut names = std::collections::HashSet::new();
            for declarator in &decl.declarations {
                collect_pattern_names(&declarator.pattern, &mut names);
            }
            for name in names {
                if let Some(id) = b.lookup_var(&name) {
                    if b.locals[id as usize].kind == LocalKind::Cell {
                        rebind_vars.push(id);
                    }
                }
            }
            rebind_vars.sort_unstable();
            rebind_vars.dedup();
        }
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let rebind_bb = b.new_block();
        let update_bb = b.new_block();
        let end_bb = b.new_block();
        b.goto(cond_bb, span);
        b.switch_to(cond_bb);
        match condition {
            Some(condition) => {
                let (cond, _) = self.expr_releasing(b, condition)?;
                b.set_term(
                    MirTermKind::Branch { cond, then_b: body_bb, else_b: end_bb },
                    span,
                );
            }
            None => {
                b.goto(body_bb, span);
            }
        }
        b.switch_to(body_bb);
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: rebind_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temp_marks.last().copied().unwrap_or(0),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        b.goto(rebind_bb, span);
        b.switch_to(rebind_bb);
        // Per-iteration rebind of boxed head variables (see above).
        // The copy retains the value out of the old cell before the
        // release, so a heap value survives the cell swap; closures
        // of this iteration hold their own reference to the old cell.
        for var in rebind_vars {
            let ty = b.local_ty(var).clone();
            let tmp = b.produce(&ty, MirOp::Copy(var), span);
            b.emit(MirStmtKind::Release(var), span);
            b.emit(MirStmtKind::DeclareLocal(var), span);
            self.store_local(b, var, tmp, span);
        }
        b.goto(update_bb, span);
        b.switch_to(update_bb);
        if let Some(update) = update {
            let discard = self.begin_discard(b, update);
            let result = self.expr_releasing(b, update);
            if discard {
                b.discard_result = false;
            }
            result?;
        }
        b.goto(cond_bb, span);
        b.switch_to(end_bb);
        let depth = b.scopes.len() - 1;
        b.release_scopes_from(depth, span);
        b.pop_scope();
        Ok(())
    }

    fn gen_switch(
        &mut self,
        b: &mut BodyB<'a>,
        discriminant: &'a Expr,
        cases: &'a [SwitchCase],
        span: Span,
    ) -> LResult<()> {
        let (disc, disc_ty) = self.expr(b, discriminant)?;
        let disc_local = b.new_local(None, disc_ty.clone(), LocalKind::Slot);
        self.store_result(b, disc_local, disc, span);
        let end_bb = b.new_block();
        let body_bbs: Vec<BlockId> = cases.iter().map(|_| b.new_block()).collect();
        let check_bbs: Vec<Option<BlockId>> = cases
            .iter()
            .map(|c| c.test.as_ref().map(|_| b.new_block()))
            .collect();
        let default_target = cases
            .iter()
            .position(|c| c.test.is_none())
            .map(|i| body_bbs[i])
            .unwrap_or(end_bb);
        let first_check = check_bbs.iter().flatten().next().copied().unwrap_or(default_target);
        b.goto(first_check, span);
        // Dispatch checks, in source order.
        let test_indices: Vec<usize> = cases
            .iter()
            .enumerate()
            .filter(|(_, c)| c.test.is_some())
            .map(|(i, _)| i)
            .collect();
        for (order, &i) in test_indices.iter().enumerate() {
            let check_bb = check_bbs[i].unwrap();
            b.switch_to(check_bb);
            // Temporaries produced while lowering this check (the
            // test expression's, chiefly) belong to this block
            // alone: they are released at its end, on exactly the
            // paths that created them. Leaving them on the shared
            // temp stack let a case body's exit release them in a
            // block whose path never ran this check (a release of a
            // never-assigned slot), and dropped their releases on
            // the paths that did run it.
            let mark = b.temps.len();
            let disc_val = b.produce_reg(&disc_ty, MirOp::RawLoad(disc_local), span, false);
            let test = cases[i].test.as_ref().unwrap();
            let (test_val, test_ty) = self.expr(b, test)?;
            let eq = if matches!(disc_ty, Type::Nullable(_)) || matches!(test_ty, Type::Nullable(_)) {
                // Nullable comparison: compare at the nullable
                // level, exactly like `===` — the non-nullable side
                // converts up to the nullable type and codegen's
                // nullable equality checks presence before the inner
                // value. (Unwrapping the discriminant to the test's
                // inner type instead drops the presence bit, so
                // `null` compared equal to the inner type's zero
                // value — `null` matched `case false:` for `bool?`.)
                let (l, r) = if matches!(disc_ty, Type::Nullable(_)) {
                    let r = self.convert(b, test_val, &disc_ty, span);
                    (disc_val, r)
                } else {
                    let l = self.convert(b, disc_val, &test_ty, span);
                    (l, test_val)
                };
                b.produce_reg(
                    &Type::Bool,
                    MirOp::ValuesEqual { l, r },
                    span,
                    false,
                )
            } else {
                let disc_u = b.produce_reg(
                    &test_ty,
                    MirOp::UnwrapLiteralUnion { src: disc_val, target: test_ty.clone() },
                    span,
                    false,
                );
                let disc_u_ty = b.local_ty(disc_u).clone();
                let test_u = b.produce_reg(
                    &disc_u_ty,
                    MirOp::UnwrapLiteralUnion { src: test_val, target: disc_u_ty.clone() },
                    span,
                    false,
                );
                b.produce_reg(
                    &Type::Bool,
                    MirOp::ValuesEqual { l: disc_u, r: test_u },
                    span,
                    false,
                )
            };
            b.release_temps_from(mark, span);
            let next = test_indices
                .get(order + 1)
                .map(|&j| check_bbs[j].unwrap())
                .unwrap_or(default_target);
            b.set_term(
                MirTermKind::Branch { cond: eq, then_b: body_bbs[i], else_b: next },
                span,
            );
        }
        // Bodies, with one shared scope for the whole switch.
        b.push_scope();
        let switch_depth = b.scopes.len() - 1;
        let continue_target = b
            .loops
            .iter()
            .rev()
            .find(|l| !l.is_switch)
            .map(|l| (l.continue_b, l.var_depth, l.temp_mark));
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: continue_target.map(|t| t.0).unwrap_or(end_bb),
            var_depth: switch_depth,
            temp_mark: b.temp_marks.last().copied().unwrap_or(0),
            is_switch: true,
        });
        let mut result: LResult<()> = Ok(());
        for (i, case) in cases.iter().enumerate() {
            b.switch_to(body_bbs[i]);
            for stmt in &case.body {
                if b.dead {
                    break;
                }
                if let Err(e) = self.stmt(b, stmt) {
                    result = Err(e);
                    break;
                }
            }
            if result.is_err() {
                break;
            }
            if !b.dead {
                match body_bbs.get(i + 1) {
                    Some(next) => {
                        let next = *next;
                        b.goto(next, span);
                    }
                    None => {
                        b.release_scopes_from(switch_depth, span);
                        b.goto(end_bb, span);
                    }
                }
            }
        }
        b.loops.pop();
        b.pop_scope();
        b.switch_to(end_bb);
        result
    }
}

// ======================================================================
// for-of / for-in
// ======================================================================

impl<'a> Lowerer<'a> {
    fn gen_for_each(
        &mut self,
        b: &mut BodyB<'a>,
        kind: ForEachKind,
        head: &'a ForEachHead,
        iterable: &'a Expr,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        let (iter, iter_ty) = self.expr(b, iterable)?;
        match (kind, &iter_ty) {
            (ForEachKind::Of, Type::Array(elem)) => {
                let elem = (**elem).clone();
                self.for_each_array(b, iter, elem, head, body, span)
            }
            (ForEachKind::In, Type::Array(_)) => {
                let count = b.produce_reg(&Type::Int64, MirOp::ArrayLength { arr: iter }, span, false);
                self.for_each_index(b, count, head, body, span)
            }
            (ForEachKind::Of, t) if types::is_stringy(t) => {
                self.for_each_string(b, iter, head, body, span)
            }
            (ForEachKind::In, t) if types::is_stringy(t) => {
                let count = b.produce_reg(&Type::Int64, MirOp::StrLenChars { src: iter }, span, false);
                self.for_each_index(b, count, head, body, span)
            }
            (ForEachKind::Of, Type::Map(key_ty, val_ty)) => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                self.for_each_map(b, iter, key_ty, Some(val_ty), false, head, body, span)
            }
            (ForEachKind::In, Type::Map(key_ty, _)) => {
                let key_ty = (**key_ty).clone();
                self.for_each_map(b, iter, key_ty, None, true, head, body, span)
            }
            (ForEachKind::Of, Type::Set(elem_ty)) | (ForEachKind::In, Type::Set(elem_ty)) => {
                let elem_ty = (**elem_ty).clone();
                self.for_each_map(b, iter, elem_ty, None, false, head, body, span)
            }
            _ => Err(MirError::unsupported(span, "`for-of`/`for-in` over this type")),
        }
    }

    /// (scope pushed, iteration variable, pattern to bind from it)
    fn for_each_target(
        &mut self,
        b: &mut BodyB<'a>,
        head: &'a ForEachHead,
        elem_ty: &Type,
        span: Span,
    ) -> LResult<(bool, LocalId, Option<&'a Pattern>)> {
        match head {
            ForEachHead::Declaration { pattern, ty, .. } => {
                let declared = ty
                    .as_ref()
                    .map(|t| self.resolve_type_subst(t, &b.subst()))
                    .unwrap_or_else(|| elem_ty.clone());
                b.push_scope();
                match pattern {
                    Pattern::Identifier(name) => {
                        let var = b.declare_var(&name.name, &declared, span);
                        Ok((true, var, None))
                    }
                    pattern => {
                        let var = b.declare_var("\u{1}foreach", &declared, span);
                        Ok((true, var, Some(pattern)))
                    }
                }
            }
            ForEachHead::Expression(target) => {
                if let ExprKind::Identifier(ident) = &target.kind {
                    if let Some(var) = b.lookup_var(&ident.name) {
                        return Ok((false, var, None));
                    }
                }
                Err(MirError::unsupported(span, "this `for-of`/`for-in` loop head"))
            }
        }
    }

    /// JS per-iteration binding for a `for-of`/`for-in` declaration
    /// head: when the iteration variable is boxed (captured by a
    /// closure), each iteration gets a fresh cell — release the
    /// previous iteration's cell (closures created in it hold their
    /// own references to it) and declare a new one before the
    /// element is stored. Pattern heads bind through `bind_pattern`,
    /// which already declares fresh locals inside the body block,
    /// so they need no rebind here.
    fn rebind_each_var(
        &mut self,
        b: &mut BodyB<'a>,
        pushed: bool,
        var: LocalId,
        pattern: Option<&Pattern>,
        span: Span,
    ) {
        if pushed && pattern.is_none() && b.locals[var as usize].kind == LocalKind::Cell {
            b.emit(MirStmtKind::Release(var), span);
            b.emit(MirStmtKind::DeclareLocal(var), span);
        }
    }

    fn bind_loop_pattern(
        &mut self,
        b: &mut BodyB<'a>,
        pattern: Option<&'a Pattern>,
        var: LocalId,
        span: Span,
    ) -> LResult<()> {
        if let Some(pattern) = pattern {
            let ty = b.local_ty(var);
            let value = b.produce(&ty, MirOp::Copy(var), span);
            self.bind_pattern(b, pattern, value, span)?;
        }
        Ok(())
    }

    fn finish_for_each_scope(&mut self, b: &mut BodyB<'a>, pushed: bool, var: LocalId, span: Span) {
        if pushed {
            if !b.dead {
                b.emit(MirStmtKind::Release(var), span);
            }
            b.pop_scope();
        }
    }

    fn hidden_int(&mut self, b: &mut BodyB<'a>, span: Span) -> LocalId {
        let id = b.new_local(None, Type::Int64, LocalKind::Slot);
        let zero = b.produce_reg(&Type::Int64, MirOp::ConstInt("0".to_string()), span, false);
        b.store_plain(id, zero, span);
        id
    }

    fn for_each_array(
        &mut self,
        b: &mut BodyB<'a>,
        arr: LocalId,
        elem_ty: Type,
        head: &'a ForEachHead,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        let (pushed, var, pattern) = self.for_each_target(b, head, &elem_ty, span)?;
        let idx = self.hidden_int(b, span);
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let incr_bb = b.new_block();
        let end_bb = b.new_block();
        b.goto(cond_bb, span);
        b.switch_to(cond_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let len = b.produce_reg(&Type::Int64, MirOp::ArrayLength { arr }, span, false);
        let has = b.produce_reg(
            &Type::Bool,
            MirOp::Binary { op: BinaryOperator::LessThan, l: idx_v, r: len },
            span,
            false,
        );
        b.set_term(MirTermKind::Branch { cond: has, then_b: body_bb, else_b: end_bb }, span);
        b.switch_to(body_bb);
        self.rebind_each_var(b, pushed, var, pattern, span);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let elem = b.produce_reg(
            &elem_ty,
            MirOp::LoadElement { arr, index: idx_v, elem_ty: elem_ty.clone(), retain: true },
            span,
            false,
        );
        self.store_local(b, var, elem, span);
        self.bind_loop_pattern(b, pattern, var, span)?;
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: incr_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temps.len(),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        b.goto(incr_bb, span);
        b.switch_to(incr_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let one = b.produce_reg(&Type::Int64, MirOp::ConstInt("1".to_string()), span, false);
        let next = b.produce_reg(
            &Type::Int64,
            MirOp::Binary { op: BinaryOperator::Add, l: idx_v, r: one },
            span,
            false,
        );
        b.store_plain(idx, next, span);
        b.goto(cond_bb, span);
        b.switch_to(end_bb);
        self.finish_for_each_scope(b, pushed, var, span);
        Ok(())
    }

    fn for_each_index(
        &mut self,
        b: &mut BodyB<'a>,
        count: LocalId,
        head: &'a ForEachHead,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        let (pushed, var, pattern) = self.for_each_target(b, head, &Type::Int64, span)?;
        let idx = self.hidden_int(b, span);
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let incr_bb = b.new_block();
        let end_bb = b.new_block();
        b.goto(cond_bb, span);
        b.switch_to(cond_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let has = b.produce_reg(
            &Type::Bool,
            MirOp::Binary { op: BinaryOperator::LessThan, l: idx_v, r: count },
            span,
            false,
        );
        b.set_term(MirTermKind::Branch { cond: has, then_b: body_bb, else_b: end_bb }, span);
        b.switch_to(body_bb);
        self.rebind_each_var(b, pushed, var, pattern, span);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        self.store_local(b, var, idx_v, span);
        self.bind_loop_pattern(b, pattern, var, span)?;
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: incr_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temps.len(),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        b.goto(incr_bb, span);
        b.switch_to(incr_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let one = b.produce_reg(&Type::Int64, MirOp::ConstInt("1".to_string()), span, false);
        let next = b.produce_reg(
            &Type::Int64,
            MirOp::Binary { op: BinaryOperator::Add, l: idx_v, r: one },
            span,
            false,
        );
        b.store_plain(idx, next, span);
        b.goto(cond_bb, span);
        b.switch_to(end_bb);
        self.finish_for_each_scope(b, pushed, var, span);
        Ok(())
    }

    fn for_each_string(
        &mut self,
        b: &mut BodyB<'a>,
        src: LocalId,
        head: &'a ForEachHead,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        let (pushed, var, pattern) = self.for_each_target(b, head, &Type::Char32, span)?;
        let pos = self.hidden_int(b, span);
        let cp = b.new_local(None, Type::Char32, LocalKind::Slot);
        let next = b.new_local(None, Type::Int64, LocalKind::Slot);
        let ok = b.new_local(None, Type::Bool, LocalKind::Slot);
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let end_bb = b.new_block();
        b.goto(cond_bb, span);
        b.switch_to(cond_bb);
        let pos_v = b.produce_reg(&Type::Int64, MirOp::Copy(pos), span, false);
        b.emit(
            MirStmtKind::StrCharIterNext { src, pos: pos_v, cp, next, ok },
            span,
        );
        let has = b.produce_reg(&Type::Bool, MirOp::Copy(ok), span, false);
        b.set_term(MirTermKind::Branch { cond: has, then_b: body_bb, else_b: end_bb }, span);
        b.switch_to(body_bb);
        self.rebind_each_var(b, pushed, var, pattern, span);
        let cp_v = b.produce_reg(&Type::Char32, MirOp::Copy(cp), span, false);
        self.store_local(b, var, cp_v, span);
        self.bind_loop_pattern(b, pattern, var, span)?;
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: cond_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temps.len(),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        if !b.dead {
            let next_v = b.produce_reg(&Type::Int64, MirOp::Copy(next), span, false);
            b.store_plain(pos, next_v, span);
            b.goto(cond_bb, span);
        }
        b.switch_to(end_bb);
        self.finish_for_each_scope(b, pushed, var, span);
        Ok(())
    }

    fn for_each_map(
        &mut self,
        b: &mut BodyB<'a>,
        map: LocalId,
        key_ty: Type,
        val_ty: Option<Type>,
        keys_only: bool,
        head: &'a ForEachHead,
        body: &'a Stmt,
        span: Span,
    ) -> LResult<()> {
        let item_ty = match (&val_ty, keys_only) {
            (Some(v), false) => Type::Tuple(vec![key_ty.clone(), v.clone()]),
            _ => key_ty.clone(),
        };
        let (pushed, var, pattern) = self.for_each_target(b, head, &item_ty, span)?;
        let idx = self.hidden_int(b, span);
        let cond_bb = b.new_block();
        let body_bb = b.new_block();
        let incr_bb = b.new_block();
        let end_bb = b.new_block();
        b.goto(cond_bb, span);
        b.switch_to(cond_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let len = b.produce_reg(&Type::Int64, MirOp::MapLength { map }, span, false);
        let has = b.produce_reg(
            &Type::Bool,
            MirOp::Binary { op: BinaryOperator::LessThan, l: idx_v, r: len },
            span,
            false,
        );
        b.set_term(MirTermKind::Branch { cond: has, then_b: body_bb, else_b: end_bb }, span);
        b.switch_to(body_bb);
        self.rebind_each_var(b, pushed, var, pattern, span);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let item = b.produce_reg(
            &item_ty,
            MirOp::ForEachMapNext {
                map,
                index: idx_v,
                key_ty: key_ty.clone(),
                val_ty: val_ty.clone(),
                keys_only,
            },
            span,
            false,
        );
        self.store_local(b, var, item, span);
        self.bind_loop_pattern(b, pattern, var, span)?;
        b.loops.push(LoopB {
            break_b: end_bb,
            continue_b: incr_bb,
            var_depth: b.scopes.len(),
            temp_mark: b.temps.len(),
            is_switch: false,
        });
        let result = self.stmt(b, body);
        b.loops.pop();
        result?;
        b.goto(incr_bb, span);
        b.switch_to(incr_bb);
        let idx_v = b.produce_reg(&Type::Int64, MirOp::Copy(idx), span, false);
        let one = b.produce_reg(&Type::Int64, MirOp::ConstInt("1".to_string()), span, false);
        let next = b.produce_reg(
            &Type::Int64,
            MirOp::Binary { op: BinaryOperator::Add, l: idx_v, r: one },
            span,
            false,
        );
        b.store_plain(idx, next, span);
        b.goto(cond_bb, span);
        b.switch_to(end_bb);
        self.finish_for_each_scope(b, pushed, var, span);
        Ok(())
    }
}

// ======================================================================
// Expression lowering
// ======================================================================

impl<'a> Lowerer<'a> {
    fn expr(&mut self, b: &mut BodyB<'a>, e: &'a Expr) -> LResult<(LocalId, Type)> {
        if b.dead {
            let ty = self.expr_ty(e);
            let id = b.new_local(None, ty.clone(), LocalKind::Slot);
            return Ok((id, ty));
        }
        match &e.kind {
            ExprKind::Literal(lit) => self.gen_literal(b, lit, e.span),
            ExprKind::Identifier(ident) => {
                if let Some(local) = b.lookup_var(&ident.name) {
                    let v = b.produce(&b.local_ty(local), MirOp::Copy(local), e.span);
                    let v = self.adjust_static_step(b, v, e);
                    let ty = b.local_ty(v);
                    return Ok((v, ty));
                }
                if self.globals.iter().any(|g| g.name == ident.name) {
                    let gty = self
                        .globals
                        .iter()
                        .find(|g| g.name == ident.name)
                        .unwrap()
                        .ty
                        .clone();
                    let v = b.produce(&gty, MirOp::LoadGlobal(ident.name.clone()), e.span);
                    let v = self.adjust_static_step(b, v, e);
                    let ty = b.local_ty(v);
                    return Ok((v, ty));
                }
                if let Some(&decl) = self.decl_by_span.get(&e.span.start) {
                    let _ = decl;
                }
                if let Some(decl) = b.lookup_fn(&ident.name) {
                                        let ty = self.expr_ty(e);
                    let v = b.produce(
                        &ty,
                        MirOp::FnValue { decl_span: self.fn_decls[decl].span.start },
                        e.span,
                    );
                    return Ok((v, ty));
                }
                Err(MirError::msg(e.span, format!("unknown identifier `{}`", ident.name)))
            }
            ExprKind::This => {
                let Some(local) = b.lookup_var("this") else {
                    return Err(MirError::msg(e.span, "`this` is not available here"));
                };
                let ty = b.local_ty(local);
                // Phase 9: inside a value type's method, `this` is
                // stored as a pointer to the value; using `this` as
                // a value loads the value itself.
                if let Type::Pointer(inner) = &ty {
                    if matches!(&**inner, Type::ValueStruct(..)) {
                        let expected = self.expr_ty(e);
                        if matches!(expected, Type::ValueStruct(..)) {
                            let p = b.produce(&ty, MirOp::Copy(local), e.span);
                            let v = b.produce(
                                &expected,
                                MirOp::DerefLoad { ptr: p },
                                e.span,
                            );
                            return Ok((v, expected));
                        }
                    }
                }
                let v = b.produce(&ty, MirOp::Copy(local), e.span);
                Ok((v, ty))
            }
            ExprKind::AddressOf(inner) => self.gen_address_of(b, inner, e),
            ExprKind::Deref(inner) => {
                let (ptr, _) = self.expr(b, inner)?;
                let ty = self.expr_ty(e);
                let v = b.produce(&ty, MirOp::DerefLoad { ptr }, e.span);
                Ok((v, ty))
            }
            ExprKind::Super => Err(MirError::msg(
                e.span,
                "`super` is only meaningful as a call or member target",
            )),
            ExprKind::Array(elements) => self.gen_array_literal(b, elements, e),
            ExprKind::Object(properties) => self.gen_object_literal(b, properties, e),
            ExprKind::Function(f) => self.gen_closure_value(b, f, e),
            ExprKind::ArrowFunction { .. } => {
                let owned = Box::leak(Box::new(arrow_to_function(e)));
                self.gen_closure_value(b, owned, e)
            }
            ExprKind::Template { parts, expressions } => {
                let mut acc: Option<LocalId> = None;
                for (i, part) in parts.iter().enumerate() {
                    let part_val = b.produce(&Type::String, MirOp::ConstString(part.clone()), e.span);
                    acc = Some(match acc {
                        None => part_val,
                        Some(prev) => b.produce(
                            &Type::String,
                            MirOp::StrConcat { l: prev, r: part_val },
                            e.span,
                        ),
                    });
                    if i < expressions.len() {
                        let (value, _) = self.expr(b, &expressions[i])?;
                        let text = b.produce(&Type::String, MirOp::ToString { src: value }, e.span);
                        acc = Some(b.produce(
                            &Type::String,
                            MirOp::StrConcat { l: acc.take().unwrap(), r: text },
                            e.span,
                        ));
                    }
                }
                match acc {
                    Some(v) => Ok((v, Type::String)),
                    None => {
                        let v = b.produce(&Type::String, MirOp::ConstString(String::new()), e.span);
                        Ok((v, Type::String))
                    }
                }
            }
            ExprKind::Unary { operator, argument } => self.gen_unary(b, *operator, argument, e),
            ExprKind::Update { operator, argument, prefix } => {
                self.gen_update(b, *operator, argument, *prefix, e.span)
            }
            ExprKind::Binary { operator, left, right } => {
                self.gen_binary(b, *operator, left, right, e)
            }
            ExprKind::Logical { operator, left, right } => {
                self.gen_logical(b, *operator, left, right, e)
            }
            ExprKind::Assignment { operator, target, value } => {
                self.gen_assignment(b, *operator, target, value, e.span)
            }
            ExprKind::Conditional { condition, consequent, alternate } => {
                let (cond, _) = self.expr_releasing(b, condition)?;
                let result_ty = self.expr_ty(e);
                let result = b.new_local(None, result_ty.clone(), LocalKind::Slot);
                let then_bb = b.new_block();
                let else_bb = b.new_block();
                let end_bb = b.new_block();
                b.set_term(
                    MirTermKind::Branch { cond, then_b: then_bb, else_b: else_bb },
                    e.span,
                );
                b.switch_to(then_bb);
                let mark = b.temps.len();
                let (v, _) = self.expr(b, consequent)?;
                self.store_branch_result(b, result, v, mark, e.span);
                b.goto(end_bb, e.span);
                b.switch_to(else_bb);
                let mark = b.temps.len();
                let (v, _) = self.expr(b, alternate)?;
                self.store_branch_result(b, result, v, mark, e.span);
                b.goto(end_bb, e.span);
                b.switch_to(end_bb);
                let v = self.load_result(b, result, e.span, true);
                Ok((v, result_ty))
            }
            ExprKind::Call { callee, arguments, optional, .. } => {
                self.gen_call(b, callee, arguments, *optional, e)
            }
            ExprKind::Member { object, property, optional } => {
                let v = self.gen_member(b, object, property, *optional, e)?;
                let v = self.adjust_static_step(b, v, e);
                let ty = b.local_ty(v);
                Ok((v, ty))
            }
            ExprKind::New { callee, type_args, arguments } => {
                self.gen_new(b, callee, type_args, arguments.as_deref(), e)
            }
        }
    }

    /// `adjust_static`: reinterpret a value at the static type the
    /// checker recorded, when the value's type is a union that
    /// differs from it.
    fn adjust_static_step(&mut self, b: &mut BodyB<'a>, v: LocalId, e: &Expr) -> LocalId {
        let static_ty = self.expr_ty(e);
        let vty = b.local_ty(v);
        // Mirror codegen's adjust_static: it only ever changes a
        // union-typed value, and only toward a nullable wrapping, a
        // sub-union, or one of its members. Any other target (including
        // a bogus expr_ty from a shared span start) is a no-op there,
        // so no op is emitted and the value keeps its union type.
        let effective = match &vty {
            Type::Union(members) if vty != static_ty => match &static_ty {
                Type::Nullable(inner) => {
                    **inner == vty || members.contains(&**inner)
                }
                Type::Union(wanted) => {
                    wanted.iter().all(|m| members.contains(m))
                }
                other => members.contains(other),
            },
            _ => false,
        };
        if effective {
            b.produce_reg(
                &static_ty.clone(),
                MirOp::AdjustStatic { src: v, target: static_ty },
                e.span,
                false,
            )
        } else {
            v
        }
    }

    fn gen_literal(&mut self, b: &mut BodyB<'a>, lit: &Literal, span: Span) -> LResult<(LocalId, Type)> {
        match lit {
            Literal::Int(raw) => {
                let v = b.produce_reg(&Type::Int64, MirOp::ConstInt(raw.clone()), span, false);
                Ok((v, Type::Int64))
            }
            Literal::Float(raw) => {
                let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
                let value: f64 = cleaned.parse().unwrap_or(0.0);
                let v = b.produce_reg(&Type::Float64, MirOp::ConstFloat(value), span, false);
                Ok((v, Type::Float64))
            }
            Literal::String(raw) => {
                let v = b.produce(&Type::String, MirOp::ConstString(raw.clone()), span);
                Ok((v, Type::String))
            }
            Literal::Bool(value) => {
                let v = b.produce_reg(&Type::Bool, MirOp::ConstBool(*value), span, false);
                Ok((v, Type::Bool))
            }
            Literal::Null => {
                let v = b.produce_reg(&Type::Null, MirOp::ConstNull, span, false);
                Ok((v, Type::Null))
            }
        }
    }

    fn gen_unary(
        &mut self,
        b: &mut BodyB<'a>,
        operator: UnaryOperator,
        argument: &'a Expr,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        match operator {
            UnaryOperator::TypeOf => {
                let (arg, arg_ty) = self.expr(b, argument)?;
                if let Type::Nullable(inner) = &arg_ty {
                    let inner = (**inner).clone();
                    let result = b.new_local(None, Type::String, LocalKind::Slot);
                    let present = b.produce_reg(
                        &Type::Bool,
                        MirOp::NullablePresent { src: arg },
                        span,
                        false,
                    );
                    let some_bb = b.new_block();
                    let none_bb = b.new_block();
                    let end_bb = b.new_block();
                    b.set_term(
                        MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
                        span,
                    );
                    b.switch_to(some_bb);
                    let name = b.produce_reg(
                        &Type::String,
                        MirOp::ConstString(types::type_name_of_inner(&inner).to_string()),
                        span,
                        false,
                    );
                    b.store_plain(result, name, span);
                    b.goto(end_bb, span);
                    b.switch_to(none_bb);
                    let obj = b.produce_reg(
                        &Type::String,
                        MirOp::ConstString("object".to_string()),
                        span,
                        false,
                    );
                    b.store_plain(result, obj, span);
                    b.goto(end_bb, span);
                    b.switch_to(end_bb);
                    let v = b.produce(&Type::String, MirOp::Copy(result), span);
                    Ok((v, Type::String))
                } else {
                    let v = b.produce(
                        &Type::String,
                        MirOp::ConstString(types::type_name_of(&arg_ty).to_string()),
                        span,
                    );
                    Ok((v, Type::String))
                }
            }
            UnaryOperator::Delete => Err(MirError::unsupported(span, "`delete`")),
            UnaryOperator::Void => Err(MirError::unsupported(span, "`void`")),
            UnaryOperator::Await => {
                let (arg, arg_ty) = self.expr(b, argument)?;
                let result_ty = self.expr_ty(e);
                let is_promise = |t: &Type| matches!(t, Type::Named(n, a) if n == "Promise" && a.len() == 1);
                if is_promise(&arg_ty) {
                    // The promise temporary stays registered: the
                    // enclosing statement's cleanup releases it after
                    // the (possibly suspended) await completes — in
                    // an async body that cleanup lands in the
                    // continuation block the transform creates.
                    let v = b.produce(&result_ty, MirOp::Await { promise: arg }, span);
                    return Ok((v, result_ty));
                }
                if let Type::Nullable(inner) = &arg_ty {
                    if is_promise(inner) {
                        let inner_ty = (**inner).clone();
                        let value_ty = match &inner_ty {
                            Type::Named(_, a) => a[0].clone(),
                            _ => unreachable!(),
                        };
                        let result = b.new_local(None, result_ty.clone(), LocalKind::Slot);
                        let present = b.produce_reg(
                            &Type::Bool,
                            MirOp::NullablePresent { src: arg },
                            span,
                            false,
                        );
                        let some_bb = b.new_block();
                        let none_bb = b.new_block();
                        let end_bb = b.new_block();
                        b.set_term(
                            MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
                            span,
                        );
                        b.switch_to(some_bb);
                        let promise = b.produce_reg(
                            &inner_ty,
                            MirOp::UnwrapNullable { src: arg, inner: inner_ty.clone() },
                            span,
                            false,
                        );
                        let awaited = b.produce_reg(
                            &value_ty,
                            MirOp::Await { promise },
                            span,
                            false,
                        );
                        let wrapped = b.produce_reg(
                            &result_ty,
                            MirOp::Convert { src: awaited, target: result_ty.clone() },
                            span,
                            false,
                        );
                        b.store_plain(result, wrapped, span);
                        b.goto(end_bb, span);
                        b.switch_to(none_bb);
                        let z = b.produce_reg(&result_ty, MirOp::Zero, span, false);
                        b.store_plain(result, z, span);
                        b.goto(end_bb, span);
                        b.switch_to(end_bb);
                        let v = b.produce(&result_ty, MirOp::Copy(result), span);
                        return Ok((v, result_ty));
                    }
                }
                // Plain values pass through unchanged.
                Ok((arg, arg_ty))
            }
            UnaryOperator::Not => {
                let (arg, _) = self.expr(b, argument)?;
                let v = b.produce(&Type::Bool, MirOp::Unary { op: operator, arg }, span);
                Ok((v, Type::Bool))
            }
            UnaryOperator::BitNot => {
                let (arg, arg_ty) = self.expr(b, argument)?;
                let ty = arg_ty.clone();
                let v = b.produce(&ty, MirOp::Unary { op: operator, arg }, span);
                Ok((v, ty))
            }
            UnaryOperator::Positive => {
                let (arg, arg_ty) = self.expr(b, argument)?;
                if types::is_numeric(&arg_ty) {
                    Ok((arg, arg_ty))
                } else {
                    Err(MirError::msg(span, "unary `+` needs a number"))
                }
            }
            UnaryOperator::Negate => {
                let (arg, arg_ty) = self.expr(b, argument)?;
                if types::is_numeric(&arg_ty) {
                    let ty = arg_ty.clone();
                    let v = b.produce(&ty, MirOp::Unary { op: operator, arg }, span);
                    Ok((v, ty))
                } else {
                    Err(MirError::msg(span, "unary `-` needs a number"))
                }
            }
        }
    }

    fn gen_update(
        &mut self,
        b: &mut BodyB<'a>,
        operator: UpdateOperator,
        argument: &'a Expr,
        prefix: bool,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        let delta: i64 = match operator {
            UpdateOperator::Increment => 1,
            UpdateOperator::Decrement => -1,
        };
        // Phase 9: `++`/`--` through raw pointers and value places.
        match &argument.kind {
            ExprKind::Deref(inner) => {
                let (ptr, _) = self.expr(b, inner)?;
                let ty = self.expr_ty(argument);
                let old = b.produce(&ty, MirOp::DerefLoad { ptr }, span);
                let new = b.produce_reg(&ty, MirOp::Bump { src: old, delta }, span, false);
                b.consume_temp(new);
                b.emit(MirStmtKind::Op(MirOp::DerefStore { ptr, value: new }), span);
                return Ok(if prefix { (new, ty) } else { (old, ty) });
            }
            ExprKind::Member { object, property, optional: false } => {
                let obj_ty = self.place_object_ty(b, object);
                if matches!(obj_ty, Type::ValueStruct(..)) {
                    let (root, steps, field_ty) = self.expr_place(b, argument)?;
                    let old = b.produce(
                        &field_ty,
                        MirOp::PlaceLoad { root: root.clone(), steps: steps.clone() },
                        span,
                    );
                    let new = b.produce_reg(
                        &field_ty,
                        MirOp::Bump { src: old, delta },
                        span,
                        false,
                    );
                    b.consume_temp(new);
                    b.emit(
                        MirStmtKind::Op(MirOp::PlaceStore { root, steps, value: new }),
                        span,
                    );
                    return Ok(if prefix { (new, field_ty) } else { (old, field_ty) });
                }
                if matches!(obj_ty, Type::Pointer(_)) {
                    let (ptr, _) = self.expr(b, object)?;
                    match property {
                        MemberProperty::Identifier(name) => {
                            let field_ty = self.place_field_ty(b, &obj_ty, property, span);
                            let name = name.name.clone();
                            let old = b.produce(
                                &field_ty,
                                MirOp::PtrFieldGet { ptr, name: name.clone() },
                                span,
                            );
                            let new = b.produce_reg(
                                &field_ty,
                                MirOp::Bump { src: old, delta },
                                span,
                                false,
                            );
                            b.consume_temp(new);
                            b.emit(
                                MirStmtKind::Op(MirOp::PtrFieldSet { ptr, name, value: new }),
                                span,
                            );
                            return Ok(if prefix { (new, field_ty) } else { (old, field_ty) });
                        }
                        MemberProperty::Computed(index) => {
                            let Type::Pointer(pointee) = &obj_ty else {
                                unreachable!()
                            };
                            let pointee = (**pointee).clone();
                            let (idx, _) = self.expr(b, index)?;
                            let elem_ptr = b.produce(
                                &obj_ty,
                                MirOp::PtrAdd {
                                    ptr,
                                    offset: idx,
                                    pointee: pointee.clone(),
                                    subtract: false,
                                },
                                span,
                            );
                            let old = b.produce(
                                &pointee,
                                MirOp::DerefLoad { ptr: elem_ptr },
                                span,
                            );
                            let new = b.produce_reg(
                                &pointee,
                                MirOp::Bump { src: old, delta },
                                span,
                                false,
                            );
                            b.consume_temp(new);
                            b.emit(
                                MirStmtKind::Op(MirOp::DerefStore { ptr: elem_ptr, value: new }),
                                span,
                            );
                            return Ok(if prefix { (new, pointee) } else { (old, pointee) });
                        }
                    }
                }
            }
            _ => {}
        }
        match &argument.kind {
            ExprKind::Identifier(ident) => {
                // Top-level variables are globals, not body locals.
                if b.lookup_var(&ident.name).is_none() {
                    if let Some(g) = self.globals.iter().find(|g| g.name == ident.name) {
                        let ty = g.ty.clone();
                        if !types::is_numeric(&ty) {
                            return Err(MirError::msg(span, "`++`/`--` needs a number"));
                        }
                        let name = ident.name.clone();
                        b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                        let old = b.produce(&ty, MirOp::LoadGlobal(name.clone()), span);
                        let new = b.produce_reg(
                            &ty,
                            MirOp::Bump { src: old, delta },
                            span,
                            false,
                        );
                        self.store_global(b, &name, &ty, new, span);
                        b.unguard(span);
                        return Ok(if prefix { (new, ty) } else { (old, ty) });
                    }
                }
                let Some(var) = b.lookup_var(&ident.name) else {
                    return Err(MirError::msg(span, "`++`/`--` needs an assignable target"));
                };
                let ty = b.local_ty(var);
                if !types::is_numeric(&ty) {
                    return Err(MirError::msg(span, "`++`/`--` needs a number"));
                }
                let guarded = b.guard_cell(var, span);
                let old = b.produce(&ty, MirOp::Copy(var), span);
                let new = b.produce_reg(&ty, MirOp::Bump { src: old, delta }, span, false);
                self.store_local(b, var, new, span);
                if guarded {
                    b.unguard(span);
                }
                Ok(if prefix { (new, ty) } else { (old, ty) })
            }
            ExprKind::Member { object, property, optional: false } => {
                let (obj, obj_ty) = self.expr(b, object)?;
                match property {
                    MemberProperty::Computed(index) => {
                        let Type::Array(elem) = &obj_ty else {
                            return Err(MirError::unsupported(span, "`++`/`--` on this target"));
                        };
                        let elem = (**elem).clone();
                        if !types::is_numeric(&elem) {
                            return Err(MirError::msg(span, "`++`/`--` needs a number"));
                        }
                        let (idx, _) = self.expr(b, index)?;
                        b.emit(MirStmtKind::Op(MirOp::BoundsCheck { arr: obj, index: idx }), span);
                        b.emit(MirStmtKind::GuardObj(obj), span);
                        let old = b.produce_reg(
                            &elem,
                            MirOp::LoadElement { arr: obj, index: idx, elem_ty: elem.clone(), retain: false },
                            span,
                            false,
                        );
                        let new = b.produce_reg(&elem, MirOp::Bump { src: old, delta }, span, false);
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreElement {
                                arr: obj,
                                index: idx,
                                value: new,
                                elem_ty: elem.clone(),
                                release_old: false,
                            }),
                            span,
                        );
                        b.unguard(span);
                        Ok(if prefix { (new, elem) } else { (old, elem) })
                    }
                    MemberProperty::Identifier(name) => {
                        let field_ty = self.named_field_ty(b, &obj_ty, &name.name, span)?;
                        if !types::is_numeric(&field_ty) {
                            return Err(MirError::msg(span, "`++`/`--` needs a number"));
                        }
                        b.emit(MirStmtKind::GuardObj(obj), span);
                        let old = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        let new = b.produce_reg(
                            &field_ty,
                            MirOp::Bump { src: old, delta },
                            span,
                            false,
                        );
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreNamedField {
                                obj,
                                name: name.name.clone(),
                                value: new,
                            }),
                            span,
                        );
                        b.unguard(span);
                        b.consume_temp(new);
                        Ok(if prefix { (new, field_ty) } else { (old, field_ty) })
                    }
                }
            }
            _ => Err(MirError::msg(span, "`++`/`--` needs an assignable target")),
        }
    }

    fn gen_binary(
        &mut self,
        b: &mut BodyB<'a>,
        operator: BinaryOperator,
        left: &'a Expr,
        right: &'a Expr,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        if operator == BinaryOperator::InstanceOf {
            let ExprKind::Identifier(target) = &right.kind else {
                return Err(MirError::msg(
                    span,
                    "the right side of `instanceof` must be a class or interface name",
                ));
            };
            let target = target.name.clone();
            if !self.class_by_name.contains_key(&target)
                && !self.interfaces.iter().any(|i| i.name.name == target)
            {
                return Err(MirError::msg(span, format!("`{target}` is not a class or interface")));
            }
            let (l, _) = self.expr(b, left)?;
            let v = b.produce(
                &Type::Bool,
                MirOp::InstanceOf { obj: l, target },
                span,
            );
            return Ok((v, Type::Bool));
        }
        if operator == BinaryOperator::In {
            return Err(MirError::unsupported(span, "`in`"));
        }
        let (l, lty) = self.expr(b, left)?;
        let (r, rty) = self.expr(b, right)?;
        // Phase 9: pointer arithmetic scales by the pointee size;
        // pointer difference and comparisons go through the
        // ordinary Binary op with pointer operands (code generation
        // handles them), typed by the checker.
        let pointerish = |ty: &Type| matches!(ty, Type::Pointer(_) | Type::CString);
        if matches!(operator, BinaryOperator::Add | BinaryOperator::Subtract)
            && (pointerish(&lty) || pointerish(&rty))
            && !(pointerish(&lty) && pointerish(&rty))
        {
            let (ptr, offset, ptr_ty, pointee) = if pointerish(&lty) {
                let pointee = match &lty {
                    Type::Pointer(inner) => (**inner).clone(),
                    _ => Type::UInt8,
                };
                (l, r, lty.clone(), pointee)
            } else {
                let pointee = match &rty {
                    Type::Pointer(inner) => (**inner).clone(),
                    _ => Type::UInt8,
                };
                (r, l, rty.clone(), pointee)
            };
            let result_ty = match &ptr_ty {
                Type::CString => Type::Pointer(Box::new(Type::UInt8)),
                other => other.clone(),
            };
            let v = b.produce(
                &result_ty,
                MirOp::PtrAdd {
                    ptr,
                    offset,
                    pointee,
                    subtract: operator == BinaryOperator::Subtract,
                },
                span,
            );
            return Ok((v, result_ty));
        }
        let result_ty = if pointerish(&lty) || pointerish(&rty) {
            self.expr_ty(e)
        } else {
            binary_result_ty(operator, &lty, &rty)
        };
        let v = b.produce(
            &result_ty,
            MirOp::Binary { op: operator, l, r },
            span,
        );
        Ok((v, result_ty))
    }

    fn gen_logical(
        &mut self,
        b: &mut BodyB<'a>,
        operator: LogicalOperator,
        left: &'a Expr,
        right: &'a Expr,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        match operator {
            LogicalOperator::NullishCoalescing => {
                let (l, lty) = self.expr(b, left)?;
                let Type::Nullable(inner) = &lty else {
                    return Err(MirError::msg(span, "`??` needs a nullable value on its left"));
                };
                let inner = (**inner).clone();
                let mut result_ty = self.expr_ty(e);
                if result_ty == Type::Never {
                    result_ty = types::join_types(&inner, &self.expr_ty(right))
                        .unwrap_or_else(|| inner.clone());
                }
                let present = b.produce_reg(
                    &Type::Bool,
                    MirOp::NullablePresent { src: l },
                    span,
                    false,
                );
                let result = b.new_local(None, result_ty.clone(), LocalKind::Slot);
                let some_bb = b.new_block();
                let none_bb = b.new_block();
                let end_bb = b.new_block();
                b.set_term(
                    MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
                    span,
                );
                b.switch_to(some_bb);
                let mark = b.temps.len();
                let unwrapped = b.produce_reg(
                    &inner,
                    MirOp::UnwrapNullable { src: l, inner: inner.clone() },
                    span,
                    false,
                );
                self.store_branch_result(b, result, unwrapped, mark, span);
                b.goto(end_bb, span);
                b.switch_to(none_bb);
                let mark = b.temps.len();
                let (r, _) = self.expr(b, right)?;
                self.store_branch_result(b, result, r, mark, span);
                b.goto(end_bb, span);
                b.switch_to(end_bb);
                let v = self.load_result(b, result, span, true);
                Ok((v, result_ty))
            }
            LogicalOperator::And | LogicalOperator::Or => {
                let is_and = operator == LogicalOperator::And;
                let result = b.new_local(None, Type::Bool, LocalKind::Slot);
                let (l, _) = self.expr(b, left)?;
                b.store_plain(result, l, span);
                let rhs_bb = b.new_block();
                let end_bb = b.new_block();
                if is_and {
                    b.set_term(
                        MirTermKind::Branch { cond: l, then_b: rhs_bb, else_b: end_bb },
                        span,
                    );
                } else {
                    b.set_term(
                        MirTermKind::Branch { cond: l, then_b: end_bb, else_b: rhs_bb },
                        span,
                    );
                }
                b.switch_to(rhs_bb);
                let mark = b.temps.len();
                let (r, _) = self.expr(b, right)?;
                b.store_plain(result, r, span);
                if !b.dead {
                    b.release_temps_from(mark, span);
                    b.goto(end_bb, span);
                }
                b.switch_to(end_bb);
                let v = b.produce_reg(&Type::Bool, MirOp::RawLoad(result), span, false);
                Ok((v, Type::Bool))
            }
        }
    }
}

/// The produced type of a binary operation (mirrors the typing in
/// codegen's `gen_binary`): string concatenation, comparisons, and
/// numeric promotion.
fn binary_result_ty(operator: BinaryOperator, l: &Type, r: &Type) -> Type {
    use BinaryOperator::*;
    match operator {
        StrictEqual | StrictNotEqual | LessThan | LessThanOrEqual | GreaterThan
        | GreaterThanOrEqual | InstanceOf => Type::Bool,
        Add if types::is_stringy(l) || types::is_stringy(r) => Type::String,
        ShiftLeft | ShiftRight | UnsignedShiftRight => types::unwrap_literal(l),
        _ => {
            let l = types::unwrap_literal(l);
            let r = types::unwrap_literal(r);
            types::promote_numeric(&l, &r).unwrap_or(Type::Never)
        }
    }
}

// ======================================================================
// Assignment and member access
// ======================================================================

impl<'a> Lowerer<'a> {
    /// The type of a named field on an object-shaped value (mirrors
    /// the field lookup in codegen's `load_named_field` /
    /// `member_field_ty`).
    fn named_field_ty(
        &self,
        b: &BodyB<'a>,
        ty: &Type,
        name: &str,
        span: Span,
    ) -> LResult<Type> {
        match ty {
            Type::Object(fields) => fields
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t.clone())
                .ok_or_else(|| {
                    MirError::msg(span, format!("type `{ty}` has no field `{name}`"))
                }),
            Type::Tuple(items) => {
                // Tuple fields are named by position in layouts.
                name.parse::<usize>()
                    .ok()
                    .and_then(|i| items.get(i).cloned())
                    .ok_or_else(|| {
                        MirError::msg(span, format!("type `{ty}` has no field `{name}`"))
                    })
            }
            Type::Named(class, args) if self.class_by_name.contains_key(class) => {
                let decl = self.class_ast[class.as_str()];
                let subst: HashMap<String, Type> = self.classes[self.class_by_name[class]]
                    .type_params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                // Own fields, then inherited.
                let mut current = Some(decl);
                let mut result = None;
                for _ in 0..64 {
                    let Some(d) = current.take() else { break };
                    for member in &d.members {
                        if let ClassMember::Field {
                            name: fname,
                            ty: fty,
                            init: finit,
                            is_static: false,
                            ..
                        } = member
                        {
                            if fname.name == name {
                                result = Some(match fty {
                                    Some(t) => self.resolve_type_subst(t, &subst),
                                    None => finit
                                        .as_ref()
                                        .map(|init| self.expr_ty(init))
                                        .unwrap_or(Type::Never),
                                });
                            }
                        }
                    }
                    if result.is_some() {
                        break;
                    }
                    current = match &d.extends {
                        Some(e) => match self.resolve_type_subst(e, &subst) {
                            Type::Named(parent, _) => self.class_ast.get(parent.as_str()).copied(),
                            _ => None,
                        },
                        None => None,
                    };
                }
                result.ok_or_else(|| {
                    MirError::msg(span, format!("class `{class}` has no field `{name}`"))
                })
            }
            Type::Named(iface, _) if self.interfaces.iter().any(|i| i.name.name == *iface) => {
                let decl = self.interfaces.iter().find(|i| i.name.name == *iface).unwrap();
                decl.members
                    .iter()
                    .find_map(|m| match m {
                        InterfaceMember::Field { name: fname, ty, .. } if fname == name => {
                            Some(self.resolve_type_subst(ty, &b.subst()))
                        }
                        _ => None,
                    })
                    .ok_or_else(|| {
                        MirError::msg(span, format!("interface `{iface}` has no field `{name}`"))
                    })
            }
            _ => Err(MirError::msg(span, format!("type `{ty}` has no field `{name}`"))),
        }
    }

    /// Assignment to a top-level variable (a MIR global): the same
    /// operator shapes as the local-variable arm of `gen_assignment`,
    /// with LoadGlobal/StoreGlobal in place of Copy/StoreLocal.
    fn gen_assignment_global(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        ident: &'a Ident,
        value: &'a Expr,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        let name = ident.name.clone();
        let var_ty = self
            .globals
            .iter()
            .find(|g| g.name == name)
            .unwrap()
            .ty
            .clone();
        let load = |b: &mut BodyB<'a>| {
            b.produce(&var_ty, MirOp::LoadGlobal(name.clone()), span)
        };
        match operator {
            Assign => {
                // `g = g + x` on a string global is the
                // owning-append form of this statement (the global
                // form of the local fast path; same exact-shape and
                // evaluation-order argument).
                if var_ty == Type::String {
                    if let ExprKind::Binary {
                        operator: BinaryOperator::Add,
                        left,
                        right,
                    } = &value.kind
                    {
                        if let ExprKind::Identifier(lid) = &left.kind {
                            if lid.name == name && b.lookup_var(&lid.name).is_none() {
                                let (v, _) = self.expr(b, right)?;
                                let vs = b.produce(
                                    &Type::String,
                                    MirOp::ToString { src: v },
                                    span,
                                );
                                b.emit(
                                    MirStmtKind::Op(MirOp::StrAppendGlobal {
                                        name: name.clone(),
                                        r: vs,
                                    }),
                                    span,
                                );
                                let result = load(b);
                                return Ok((result, var_ty));
                            }
                        }
                    }
                }
                let (v, _) = self.expr(b, value)?;
                self.store_global(b, &name, &var_ty, v, span);
                let result = load(b);
                Ok((result, var_ty))
            }
            LogicalAndAssign | LogicalOrAssign => {
                b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                let current = load(b);
                let eval_bb = b.new_block();
                let end_bb = b.new_block();
                if operator == LogicalAndAssign {
                    b.set_term(
                        MirTermKind::Branch { cond: current, then_b: eval_bb, else_b: end_bb },
                        span,
                    );
                } else {
                    b.set_term(
                        MirTermKind::Branch { cond: current, then_b: end_bb, else_b: eval_bb },
                        span,
                    );
                }
                b.switch_to(eval_bb);
                // Branch-local temps: see the global `??=` arm
                // below.
                let mark = b.temps.len();
                let (v, _) = self.expr(b, value)?;
                self.store_global(b, &name, &var_ty, v, span);
                b.release_temps_from(mark, span);
                b.goto(end_bb, span);
                b.switch_to(end_bb);
                b.unguard(span);
                let result = load(b);
                Ok((result, var_ty))
            }
            NullishAssign => {
                b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                let current = load(b);
                let present = b.produce_reg(
                    &Type::Bool,
                    MirOp::NullablePresent { src: current },
                    span,
                    false,
                );
                b.consume_temp(current);
                b.emit(MirStmtKind::Release(current), span);
                let eval_bb = b.new_block();
                let end_bb = b.new_block();
                b.set_term(
                    MirTermKind::Branch { cond: present, then_b: end_bb, else_b: eval_bb },
                    span,
                );
                b.switch_to(eval_bb);
                // Branch-local temps: released here, not by
                // statement cleanup in the merge block (a temp this
                // branch never produced has an uninitialized slot).
                // See the named-field `??=` arm in
                // `gen_named_assignment`.
                let mark = b.temps.len();
                let (v, _) = self.expr(b, value)?;
                self.store_global(b, &name, &var_ty, v, span);
                b.release_temps_from(mark, span);
                b.goto(end_bb, span);
                b.switch_to(end_bb);
                b.unguard(span);
                let result = load(b);
                Ok((result, var_ty))
            }
            AddAssign if var_ty == Type::String => {
                // Owning-append fast path (the global form of the
                // local `+=` fast path): the guard is the same one
                // the concat lowering below takes, and the runtime
                // consumes the global slot's own reference.
                b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                let (v, _) = self.expr(b, value)?;
                let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                b.emit(
                    MirStmtKind::Op(MirOp::StrAppendGlobal { name: name.clone(), r: vs }),
                    span,
                );
                b.unguard(span);
                let result = load(b);
                Ok((result, var_ty))
            }
            AddAssign if types::is_stringy(&var_ty) => {
                b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                let cur = load(b);
                let (v, _) = self.expr(b, value)?;
                let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                let joined = b.produce(
                    &Type::String,
                    MirOp::StrConcat { l: cur, r: vs },
                    span,
                );
                self.store_global(b, &name, &var_ty, joined, span);
                b.consume_temp(cur);
                b.emit(MirStmtKind::Release(cur), span);
                b.unguard(span);
                let result = load(b);
                Ok((result, var_ty))
            }
            _ => {
                b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                let cur = load(b);
                let (v, _) = self.expr(b, value)?;
                let result = b.produce_reg(
                    &var_ty,
                    MirOp::Compound {
                        op: operator,
                        cur,
                        value: v,
                        target: var_ty.clone(),
                    },
                    span,
                    false,
                );
                self.store_global(b, &name, &var_ty, result, span);
                b.consume_temp(cur);
                b.emit(MirStmtKind::Release(cur), span);
                b.unguard(span);
                let result = load(b);
                Ok((result, var_ty))
            }
        }
    }

    /// Phase 9: resolve an expression to the *place* it denotes —
    /// the storage a value type lives in — for `&place`, field
    /// stores through nested values, and method calls on nested
    /// values. Returns the place root, the steps from the root to
    /// the value, and the value's type. Only expressions the
    /// Phase 9: the type of a member-access object, resolved
    /// structurally (locals, globals, `this`, and field/index
    /// chains). The checker's span-keyed type map cannot be used
    /// for this: `a`, `a.b` and `a.b.c` all share one span start,
    /// so the map holds the OUTERMOST expression's type at that
    /// key. Returns `Type::Never` when the shape is not one a
    /// place can start from (calls, `new`, …), in which case the
    /// generic paths handle the expression.
    fn place_object_ty(&self, b: &BodyB<'a>, object: &Expr) -> Type {
        match &object.kind {
            ExprKind::Identifier(ident) => {
                if let Some(var) = b.lookup_var(&ident.name) {
                    b.local_ty(var)
                } else if let Some(g) = self.globals.iter().find(|g| g.name == ident.name) {
                    g.ty.clone()
                } else {
                    Type::Never
                }
            }
            ExprKind::This => b
                .this_local
                .map(|id| b.local_ty(id))
                .unwrap_or(Type::Never),
            ExprKind::Deref(_) => Type::Pointer(Box::new(Type::Never)),
            ExprKind::Member { object: inner, property, optional: false } => {
                let base = self.place_object_ty(b, inner);
                self.place_field_ty(b, &base, property, object.span)
            }
            _ => Type::Never,
        }
    }

    /// Phase 9: the type of `base.property` / `base[index]` for
    /// place purposes (see `place_object_ty`).
    fn place_field_ty(
        &self,
        b: &BodyB<'a>,
        base: &Type,
        property: &MemberProperty,
        span: Span,
    ) -> Type {
        match property {
            MemberProperty::Identifier(name) => {
                let struct_fields = match base {
                    Type::ValueStruct(_, fields) => Some(fields),
                    Type::Pointer(inner) => match &**inner {
                        Type::ValueStruct(_, fields) => Some(fields),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(fields) = struct_fields {
                    return fields
                        .iter()
                        .find(|(n, _)| n == &name.name)
                        .map(|(_, t)| t.clone())
                        .unwrap_or(Type::Never);
                }
                match base {
                    Type::ValueStruct(..) | Type::Pointer(_) | Type::CString => {
                        Type::Never
                    }
                    _ => self
                        .named_field_ty(b, base, &name.name, span)
                        .unwrap_or(Type::Never),
                }
            }
            MemberProperty::Computed(_) => match base {
                Type::Array(elem) => (**elem).clone(),
                Type::Pointer(inner) => (**inner).clone(),
                Type::CString => Type::UInt8,
                _ => Type::Never,
            },
        }
    }

    /// checker accepted as places reach here.
    fn expr_place(
        &mut self,
        b: &mut BodyB<'a>,
        e: &'a Expr,
    ) -> LResult<(MirPlaceRoot, Vec<MirPlaceStep>, Type)> {
        match &e.kind {
            ExprKind::Identifier(ident) => {
                if let Some(local) = b.lookup_var(&ident.name) {
                    if b.locals[local].kind == LocalKind::Cell {
                        return Err(MirError::msg(
                            e.span,
                            format!(
                                "cannot take the address of `{}`: it is captured \
                                 by a closure, so it lives in a heap cell; copy it \
                                 to a plain variable first",
                                ident.name
                            ),
                        ));
                    }
                    let ty = b.local_ty(local);
                    return Ok((MirPlaceRoot::Local(local), Vec::new(), ty));
                }
                if let Some(g) = self.globals.iter().find(|g| g.name == ident.name) {
                    let ty = g.ty.clone();
                    return Ok((MirPlaceRoot::Global(ident.name.clone()), Vec::new(), ty));
                }
                Err(MirError::msg(
                    e.span,
                    format!("`{}` does not denote a place", ident.name),
                ))
            }
            ExprKind::This => {
                let Some(this_local) = b.this_local else {
                    return Err(MirError::msg(e.span, "`this` is not available here"));
                };
                // For a class, the place is the object (addressed
                // through the `this` pointer); for a value method,
                // the pointed-to value. Either way the place's type
                // is the object/value type, not the pointer.
                let ty = match b.local_ty(this_local) {
                    Type::Pointer(inner) => (*inner).clone(),
                    other => other,
                };
                Ok((MirPlaceRoot::This, Vec::new(), ty))
            }
            ExprKind::Deref(inner) => {
                let (ptr, ptr_ty) = self.expr(b, inner)?;
                let ty = match &ptr_ty {
                    Type::Pointer(inner) => (**inner).clone(),
                    Type::CString => Type::UInt8,
                    _ => self.expr_ty(e),
                };
                Ok((MirPlaceRoot::Deref(ptr), Vec::new(), ty))
            }
            ExprKind::Member { object, property, optional: false } => {
                let (root, mut steps, obj_ty) = self.expr_place(b, object)?;
                match property {
                    MemberProperty::Identifier(name) => {
                        let field_ty = match &obj_ty {
                            Type::ValueStruct(_, fields) => fields
                                .iter()
                                .find(|(n, _)| n == &name.name)
                                .map(|(_, t)| t.clone()),
                            Type::Named(..) | Type::Object(_) | Type::Tuple(_) => {
                                Some(self.named_field_ty(b, &obj_ty, &name.name, e.span)?)
                            }
                            _ => None,
                        };
                        let Some(field_ty) = field_ty else {
                            return Err(MirError::unsupported(
                                e.span,
                                "a place through this member",
                            ));
                        };
                        steps.push(MirPlaceStep::Field(name.name.clone()));
                        Ok((root, steps, field_ty))
                    }
                    MemberProperty::Computed(index) => {
                        let Type::Array(elem) = &obj_ty else {
                            return Err(MirError::unsupported(
                                e.span,
                                "a place through this index",
                            ));
                        };
                        let elem = (**elem).clone();
                        let (idx, _) = self.expr(b, index)?;
                        steps.push(MirPlaceStep::Index(idx));
                        Ok((root, steps, elem))
                    }
                }
            }
            _ => Err(MirError::unsupported(e.span, "address of this expression")),
        }
    }

    /// Phase 9: `&place`.
    fn gen_address_of(
        &mut self,
        b: &mut BodyB<'a>,
        inner: &'a Expr,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let (root, steps, pointee) = self.expr_place(b, inner)?;
        let ty = Type::Pointer(Box::new(pointee.clone()));
        let v = b.produce(&ty, MirOp::AddrOf { root, steps, pointee }, e.span);
        Ok((v, ty))
    }

    fn gen_assignment(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        target: &'a Expr,
        value: &'a Expr,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        // Take the discard flag before evaluating anything: it
        // belongs to this assignment alone (see `begin_discard`).
        let discard = std::mem::take(&mut b.discard_result);
        match &target.kind {
            ExprKind::Identifier(ident) => {
                if b.lookup_var(&ident.name).is_none()
                    && self.globals.iter().any(|g| g.name == ident.name)
                {
                    return self.gen_assignment_global(b, operator, ident, value, span);
                }
                let Some(var) = b.lookup_var(&ident.name) else {
                    return Err(MirError::msg(span, format!("unknown variable `{}`", ident.name)));
                };
                let var_ty = b.local_ty(var);
                match operator {
                    Assign => {
                        // `var = var + x` on a slot-local string is
                        // the owning-append form of this statement
                        // (see the AddAssign fast path). The shape
                        // is exact — the whole right-hand side is a
                        // single `+` whose left operand is this
                        // variable — so evaluation order and
                        // observability match the concat lowering:
                        // `x` is evaluated (and may read the
                        // variable's current value) before the
                        // append executes. A left-nested chain
                        // (`var = var + a + b`) deliberately does
                        // NOT take this path: the second operand
                        // would be evaluated after the first append,
                        // while the plain lowering evaluates it
                        // against the variable's original value.
                        if var_ty == Type::String
                            && b.locals[var].kind == LocalKind::Slot
                        {
                            if let ExprKind::Binary {
                                operator: BinaryOperator::Add,
                                left,
                                right,
                            } = &value.kind
                            {
                                if let ExprKind::Identifier(lid) = &left.kind {
                                    if b.lookup_var(&lid.name) == Some(var) {
                                        let (v, _) = self.expr(b, right)?;
                                        let vs = b.produce(
                                            &Type::String,
                                            MirOp::ToString { src: v },
                                            span,
                                        );
                                        b.emit(
                                            MirStmtKind::Op(MirOp::StrAppendLocal {
                                                var,
                                                r: vs,
                                            }),
                                            span,
                                        );
                                        let result =
                                            b.produce(&var_ty, MirOp::Copy(var), span);
                                        return Ok((result, var_ty));
                                    }
                                }
                            }
                        }
                        let (v, _) = self.expr(b, value)?;
                        self.store_local(b, var, v, span);
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                    LogicalAndAssign | LogicalOrAssign => {
                        let guarded = b.guard_cell(var, span);
                        let current = b.produce(&var_ty, MirOp::Copy(var), span);
                        let eval_bb = b.new_block();
                        let end_bb = b.new_block();
                        if operator == LogicalAndAssign {
                            b.set_term(
                                MirTermKind::Branch { cond: current, then_b: eval_bb, else_b: end_bb },
                                span,
                            );
                        } else {
                            b.set_term(
                                MirTermKind::Branch { cond: current, then_b: end_bb, else_b: eval_bb },
                                span,
                            );
                        }
                        b.switch_to(eval_bb);
                        // Branch-local temps: released here, not by
                        // statement cleanup in the merge block (a
                        // temp this branch never produced has an
                        // uninitialized slot). See the named-field
                        // `??=` arm in `gen_named_assignment`.
                        let mark = b.temps.len();
                        let (v, _) = self.expr(b, value)?;
                        self.store_local(b, var, v, span);
                        b.release_temps_from(mark, span);
                        b.goto(end_bb, span);
                        b.switch_to(end_bb);
                        if guarded {
                            b.unguard(span);
                        }
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                    NullishAssign => {
                        let guarded = b.guard_cell(var, span);
                        let current = b.produce(&var_ty, MirOp::Copy(var), span);
                        let present = b.produce_reg(
                            &Type::Bool,
                            MirOp::NullablePresent { src: current },
                            span,
                            false,
                        );
                        b.consume_temp(current);
                        b.emit(MirStmtKind::Release(current), span);
                        let eval_bb = b.new_block();
                        let end_bb = b.new_block();
                        b.set_term(
                            MirTermKind::Branch { cond: present, then_b: end_bb, else_b: eval_bb },
                            span,
                        );
                        b.switch_to(eval_bb);
                        // Branch-local temps: released here, not by
                        // statement cleanup in the merge block (a
                        // temp this branch never produced has an
                        // uninitialized slot). See the named-field
                        // `??=` arm in `gen_named_assignment`.
                        let mark = b.temps.len();
                        let (v, _) = self.expr(b, value)?;
                        self.store_local(b, var, v, span);
                        b.release_temps_from(mark, span);
                        b.goto(end_bb, span);
                        b.switch_to(end_bb);
                        if guarded {
                            b.unguard(span);
                        }
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                    AddAssign
                        if var_ty == Type::String
                            && b.locals[var].kind == LocalKind::Slot =>
                    {
                        // Owning-append fast path: the runtime
                        // consumes the variable's own reference
                        // (growing the buffer in place when the
                        // string is uniquely owned), so there is no
                        // copy of the old value, no separate store
                        // and no old-value release. Slot locals only:
                        // a cell local's content is owned by the
                        // cell, and cells keep the concat lowering
                        // below. Evaluation order is unchanged: the
                        // value expression runs (and may read the
                        // variable's current value) before the
                        // append statement executes.
                        let (v, _) = self.expr(b, value)?;
                        let vs =
                            b.produce(&Type::String, MirOp::ToString { src: v }, span);
                        b.emit(
                            MirStmtKind::Op(MirOp::StrAppendLocal { var, r: vs }),
                            span,
                        );
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                    AddAssign if types::is_stringy(&var_ty) => {
                        let guarded = b.guard_cell(var, span);
                        let cur = b.produce(&var_ty, MirOp::Copy(var), span);
                        let (v, _) = self.expr(b, value)?;
                        let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                        let joined = b.produce(
                            &Type::String,
                            MirOp::StrConcat { l: cur, r: vs },
                            span,
                        );
                        self.store_local(b, var, joined, span);
                        b.consume_temp(cur);
                        b.emit(MirStmtKind::Release(cur), span);
                        if guarded {
                            b.unguard(span);
                        }
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                    _ => {
                        let guarded = b.guard_cell(var, span);
                        let cur = b.produce(&var_ty, MirOp::Copy(var), span);
                        let (v, _) = self.expr(b, value)?;
                        let result = b.produce_reg(
                            &var_ty,
                            MirOp::Compound {
                                op: operator,
                                cur,
                                value: v,
                                target: var_ty.clone(),
                            },
                            span,
                            false,
                        );
                        self.store_local(b, var, result, span);
                        b.consume_temp(cur);
                        b.emit(MirStmtKind::Release(cur), span);
                        if guarded {
                            b.unguard(span);
                        }
                        let result = b.produce(&var_ty, MirOp::Copy(var), span);
                        Ok((result, var_ty))
                    }
                }
            }
            ExprKind::Member { object, property, optional: false } => {
                // Phase 9: assignments through value types and raw
                // pointers go through places / pointer ops — the
                // generic path would store into a detached copy.
                let obj_ty = self.place_object_ty(b, object);
                if matches!(
                    obj_ty,
                    Type::ValueStruct(..) | Type::Pointer(_) | Type::CString
                ) {
                    return self.gen_place_assignment(b, operator, target, value, span);
                }
                self.gen_member_assignment(b, operator, object, property, value, span, discard)
            }
            ExprKind::Deref(inner) => {
                // Phase 9: `*p = value` and compound forms.
                let (ptr, _) = self.expr(b, inner)?;
                let pointee = self.expr_ty(target);
                match operator {
                    Assign => {
                        let (v, _) = self.expr(b, value)?;
                        let v = self.convert_for_sink(b, v, &pointee, span);
                        b.consume_temp(v);
                        b.emit(
                            MirStmtKind::Op(MirOp::DerefStore { ptr, value: v }),
                            span,
                        );
                        let result = b.produce(&pointee, MirOp::DerefLoad { ptr }, span);
                        Ok((result, pointee))
                    }
                    _ => {
                        let old = b.produce(&pointee, MirOp::DerefLoad { ptr }, span);
                        let (v, _) = self.expr(b, value)?;
                        let result = b.produce_reg(
                            &pointee,
                            MirOp::Compound {
                                op: operator,
                                cur: old,
                                value: v,
                                target: pointee.clone(),
                            },
                            span,
                            false,
                        );
                        b.consume_temp(result);
                        b.emit(
                            MirStmtKind::Op(MirOp::DerefStore { ptr, value: result }),
                            span,
                        );
                        b.consume_temp(old);
                        b.emit(MirStmtKind::Release(old), span);
                        let result = b.produce(&pointee, MirOp::DerefLoad { ptr }, span);
                        Ok((result, pointee))
                    }
                }
            }
            _ => Err(MirError::unsupported(span, "assignment to this target")),
        }
    }

    /// Phase 9: assignment whose target is a member of a value type
    /// or of a raw pointer's pointee: `v.field = x`, `arr[i].field
    /// = x`, `p.field = x`, `p[i] = x`, `cs[i] = x`, and the
    /// compound forms.
    fn gen_place_assignment(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        target: &'a Expr,
        value: &'a Expr,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        let ExprKind::Member { object, property, .. } = &target.kind else {
            unreachable!()
        };
        let obj_ty = self.place_object_ty(b, object);
        // Through a raw pointer: `p.field` / `p[i]`.
        if matches!(obj_ty, Type::Pointer(_) | Type::CString) {
            let (ptr, _) = self.expr(b, object)?;
            let pointee = match &obj_ty {
                Type::Pointer(inner) => (**inner).clone(),
                _ => Type::UInt8,
            };
            match property {
                MemberProperty::Identifier(name) => {
                    let field_ty = self.place_field_ty(b, &obj_ty, property, span);
                    let name = name.name.clone();
                    match operator {
                        Assign => {
                            let (v, _) = self.expr(b, value)?;
                            let v = self.convert_for_sink(b, v, &field_ty, span);
                            b.consume_temp(v);
                            b.emit(
                                MirStmtKind::Op(MirOp::PtrFieldSet {
                                    ptr,
                                    name: name.clone(),
                                    value: v,
                                }),
                                span,
                            );
                            let result = b.produce(
                                &field_ty,
                                MirOp::PtrFieldGet { ptr, name },
                                span,
                            );
                            return Ok((result, field_ty));
                        }
                        _ => {
                            let old = b.produce(
                                &field_ty,
                                MirOp::PtrFieldGet { ptr, name: name.clone() },
                                span,
                            );
                            let (v, _) = self.expr(b, value)?;
                            let result = b.produce_reg(
                                &field_ty,
                                MirOp::Compound {
                                    op: operator,
                                    cur: old,
                                    value: v,
                                    target: field_ty.clone(),
                                },
                                span,
                                false,
                            );
                            b.consume_temp(result);
                            b.emit(
                                MirStmtKind::Op(MirOp::PtrFieldSet {
                                    ptr,
                                    name,
                                    value: result,
                                }),
                                span,
                            );
                            return Ok((result, field_ty));
                        }
                    }
                }
                MemberProperty::Computed(index) => {
                    let (idx, _) = self.expr(b, index)?;
                    let elem_ptr = b.produce(
                        &obj_ty,
                        MirOp::PtrAdd {
                            ptr,
                            offset: idx,
                            pointee: pointee.clone(),
                            subtract: false,
                        },
                        span,
                    );
                    match operator {
                        Assign => {
                            let (v, _) = self.expr(b, value)?;
                            let v = self.convert_for_sink(b, v, &pointee, span);
                            b.consume_temp(v);
                            b.emit(
                                MirStmtKind::Op(MirOp::DerefStore { ptr: elem_ptr, value: v }),
                                span,
                            );
                            let result =
                                b.produce(&pointee, MirOp::DerefLoad { ptr: elem_ptr }, span);
                            return Ok((result, pointee));
                        }
                        _ => {
                            let old = b.produce(
                                &pointee,
                                MirOp::DerefLoad { ptr: elem_ptr },
                                span,
                            );
                            let (v, _) = self.expr(b, value)?;
                            let result = b.produce_reg(
                                &pointee,
                                MirOp::Compound {
                                    op: operator,
                                    cur: old,
                                    value: v,
                                    target: pointee.clone(),
                                },
                                span,
                                false,
                            );
                            b.consume_temp(result);
                            b.emit(
                                MirStmtKind::Op(MirOp::DerefStore { ptr: elem_ptr, value: result }),
                                span,
                            );
                            return Ok((result, pointee));
                        }
                    }
                }
            }
        }
        // Through a value type: resolve the target's place.
        let (root, steps, field_ty) = self.expr_place(b, target)?;
        match operator {
            Assign => {
                let (v, _) = self.expr(b, value)?;
                let v = self.convert_for_sink(b, v, &field_ty, span);
                b.consume_temp(v);
                b.emit(
                    MirStmtKind::Op(MirOp::PlaceStore {
                        root: root.clone(),
                        steps: steps.clone(),
                        value: v,
                    }),
                    span,
                );
                let result = b.produce(
                    &field_ty,
                    MirOp::PlaceLoad { root, steps },
                    span,
                );
                Ok((result, field_ty))
            }
            _ => {
                // A compound update of a shared global place takes
                // the global's guard, like a plain global update.
                let guard = match &root {
                    MirPlaceRoot::Global(name) => {
                        b.emit(MirStmtKind::GuardGlobal(name.clone()), span);
                        true
                    }
                    _ => false,
                };
                let old = b.produce(
                    &field_ty,
                    MirOp::PlaceLoad { root: root.clone(), steps: steps.clone() },
                    span,
                );
                let (v, _) = self.expr(b, value)?;
                let result = b.produce_reg(
                    &field_ty,
                    MirOp::Compound {
                        op: operator,
                        cur: old,
                        value: v,
                        target: field_ty.clone(),
                    },
                    span,
                    false,
                );
                b.consume_temp(result);
                b.emit(
                    MirStmtKind::Op(MirOp::PlaceStore { root, steps, value: result }),
                    span,
                );
                if guard {
                    b.unguard(span);
                }
                Ok((result, field_ty))
            }
        }
    }

    fn gen_member_assignment(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        object: &'a Expr,
        property: &'a MemberProperty,
        value: &'a Expr,
        span: Span,
        discard: bool,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        match property {
            MemberProperty::Computed(index) => {
                let (obj, obj_ty) = self.expr(b, object)?;
                match &obj_ty {
                    Type::Array(elem) => {
                        let elem = (**elem).clone();
                        let (idx, _) = self.expr(b, index)?;
                        b.emit(MirStmtKind::Op(MirOp::BoundsCheck { arr: obj, index: idx }), span);
                        match operator {
                            Assign => {
                                let (v, _) = self.expr(b, value)?;
                                let v = self.convert_for_sink(b, v, &elem, span);
                                b.emit(
                                    MirStmtKind::Op(MirOp::StoreElement {
                                        arr: obj,
                                        index: idx,
                                        value: v,
                                        elem_ty: elem.clone(),
                                        release_old: true,
                                    }),
                                    span,
                                );
                                b.consume_temp(v);
                                if discard {
                                    // The assignment's value is
                                    // discarded by the caller: skip
                                    // the reload that would produce
                                    // it (a retain the statement
                                    // frame would only release).
                                    // `v` is returned unconsumed-by-
                                    // anyone; it was consumed by the
                                    // store above.
                                    return Ok((v, elem));
                                }
                                let result = b.produce(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                );
                                Ok((result, elem))
                            }
                            AddAssign if types::is_stringy(&elem) => {
                                b.emit(MirStmtKind::GuardObj(obj), span);
                                let old = b.produce_reg(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                    false,
                                );
                                let (v, _) = self.expr(b, value)?;
                                let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                                let joined = b.produce(
                                    &Type::String,
                                    MirOp::StrConcat { l: old, r: vs },
                                    span,
                                );
                                b.emit(
                                    MirStmtKind::Op(MirOp::StoreElement {
                                        arr: obj,
                                        index: idx,
                                        value: joined,
                                        elem_ty: elem.clone(),
                                        release_old: true,
                                    }),
                                    span,
                                );
                                b.consume_temp(joined);
                                b.emit(MirStmtKind::Release(old), span);
                                if discard {
                                    // See the `Assign` arm: no
                                    // result reload in discard
                                    // position.
                                    b.unguard(span);
                                    return Ok((joined, elem));
                                }
                                let result = b.produce(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                );
                                b.unguard(span);
                                Ok((result, elem))
                            }
                            NullishAssign => {
                                // Element `??=`: the element form of
                                // the global/local nullish arms —
                                // the value expression runs only
                                // when the element is absent. (The
                                // generic Compound path below
                                // rejects this operator outright.)
                                // The reload is kept even in discard
                                // position: with two control-flow
                                // paths there is no single stored
                                // local to return instead.
                                b.emit(MirStmtKind::GuardObj(obj), span);
                                let old = b.produce_reg(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                    false,
                                );
                                let present = b.produce_reg(
                                    &Type::Bool,
                                    MirOp::NullablePresent { src: old },
                                    span,
                                    false,
                                );
                                b.emit(MirStmtKind::Release(old), span);
                                let eval_bb = b.new_block();
                                let end_bb = b.new_block();
                                b.set_term(
                                    MirTermKind::Branch {
                                        cond: present,
                                        then_b: end_bb,
                                        else_b: eval_bb,
                                    },
                                    span,
                                );
                                b.switch_to(eval_bb);
                                // Branch-local temps: see the
                                // named-field `??=` arm.
                                let mark = b.temps.len();
                                let (v, _) = self.expr(b, value)?;
                                let v = self.convert_for_sink(b, v, &elem, span);
                                b.emit(
                                    MirStmtKind::Op(MirOp::StoreElement {
                                        arr: obj,
                                        index: idx,
                                        value: v,
                                        elem_ty: elem.clone(),
                                        release_old: true,
                                    }),
                                    span,
                                );
                                b.consume_temp(v);
                                b.release_temps_from(mark, span);
                                b.goto(end_bb, span);
                                b.switch_to(end_bb);
                                let result = b.produce(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                );
                                b.unguard(span);
                                Ok((result, elem))
                            }
                            _ => {
                                b.emit(MirStmtKind::GuardObj(obj), span);
                                let old = b.produce_reg(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                    false,
                                );
                                let (v, _) = self.expr(b, value)?;
                                let result = b.produce_reg(
                                    &elem,
                                    MirOp::Compound {
                                        op: operator,
                                        cur: old,
                                        value: v,
                                        target: elem.clone(),
                                    },
                                    span,
                                    false,
                                );
                                b.emit(
                                    MirStmtKind::Op(MirOp::StoreElement {
                                        arr: obj,
                                        index: idx,
                                        value: result,
                                        elem_ty: elem.clone(),
                                        release_old: true,
                                    }),
                                    span,
                                );
                                b.consume_temp(result);
                                b.emit(MirStmtKind::Release(old), span);
                                if discard {
                                    // See the `Assign` arm: no
                                    // result reload in discard
                                    // position.
                                    b.unguard(span);
                                    return Ok((result, elem));
                                }
                                let result = b.produce(
                                    &elem,
                                    MirOp::LoadElement {
                                        arr: obj,
                                        index: idx,
                                        elem_ty: elem.clone(),
                                        retain: true,
                                    },
                                    span,
                                );
                                b.unguard(span);
                                Ok((result, elem))
                            }
                        }
                    }
                    t if types::is_stringy(t) => {
                        Err(MirError::unsupported(span, "string index assignment"))
                    }
                    _ => Err(MirError::unsupported(span, "index assignment on this type")),
                }
            }
            MemberProperty::Identifier(name) if name.name == "message" => {
                // `error.message = ...` is special — an Error's
                // message lives outside the field layout — but only
                // for actual Error receivers. A user class may
                // declare its own `message` field; that is an
                // ordinary named-field assignment. Decide on the
                // evaluated receiver type. The static shape
                // (`Class.message = ...`, the object naming a class
                // rather than a value) cannot be an Error receiver
                // and keeps the named path, which handles statics.
                if matches!(&object.kind, ExprKind::Identifier(ns)
                    if b.lookup_var(&ns.name).is_none()
                        && b.lookup_fn(&ns.name).is_none()
                        && !self.globals.iter().any(|g| g.name == ns.name)
                        && self.class_by_name.contains_key(&ns.name))
                {
                    return self.gen_named_assignment(b, operator, object, name, value, span);
                }
                let (obj, obj_ty) = self.expr(b, object)?;
                if obj_ty != Type::Error {
                    return self.gen_named_assignment_eval(
                        b, operator, obj, obj_ty, name, value, span,
                    );
                }
                match operator {
                    Assign => {
                        let (v, _) = self.expr(b, value)?;
                        let v = self.convert_for_sink(b, v, &Type::String, span);
                        let result = b.produce(
                            &Type::String,
                            MirOp::AssignErrorMessage { obj, value: v },
                            span,
                        );
                        b.consume_temp(v);
                        Ok((result, Type::String))
                    }
                    _ => Err(MirError::unsupported(span, "compound assignment to `.message`")),
                }
            }
            MemberProperty::Identifier(name) => {
                self.gen_named_assignment(b, operator, object, name, value, span)
            }
        }
    }

    fn gen_named_assignment(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        object: &'a Expr,
        name: &'a Ident,
        value: &'a Expr,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        // Static field through the class name.
        if let ExprKind::Identifier(ns) = &object.kind {
            if b.lookup_var(&ns.name).is_none()
                && b.lookup_fn(&ns.name).is_none()
                && !self.globals.iter().any(|g| g.name == ns.name)
                && self.class_by_name.contains_key(&ns.name)
            {
                if self.has_static_field(&ns.name, &name.name) {
                    let field_ty = self.static_field_ty(&ns.name, &name.name, b);
                    return match operator {
                        Assign => {
                            let (v, _) = self.expr(b, value)?;
                            let v = self.convert_for_sink(b, v, &field_ty, span);
                            b.consume_temp(v);
                            b.emit(
                                MirStmtKind::StoreStatic {
                                    class: ns.name.clone(),
                                    type_args: Vec::new(),
                                    field: name.name.clone(),
                                    src: v,
                                },
                                span,
                            );
                            let result = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            Ok((result, field_ty))
                        }
                        AddAssign if types::is_stringy(&field_ty) => {
                            // String static field `+=`: the static
                            // form of the global string arm — load,
                            // concat, store. (The generic Compound
                            // path below cannot do strings.)
                            b.emit(
                                MirStmtKind::GuardStatic {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let old = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let (v, _) = self.expr(b, value)?;
                            let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                            let joined = b.produce(
                                &Type::String,
                                MirOp::StrConcat { l: old, r: vs },
                                span,
                            );
                            let joined = self.convert_for_sink(b, joined, &field_ty, span);
                            b.consume_temp(joined);
                            b.emit(
                                MirStmtKind::StoreStatic {
                                    class: ns.name.clone(),
                                    type_args: Vec::new(),
                                    field: name.name.clone(),
                                    src: joined,
                                },
                                span,
                            );
                            b.consume_temp(old);
                            b.emit(MirStmtKind::Release(old), span);
                            let result = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            b.unguard(span);
                            Ok((result, field_ty))
                        }
                        NullishAssign => {
                            // Static field `??=`: the static form
                            // of the global nullish arm — the value
                            // expression runs only when the field
                            // is absent.
                            b.emit(
                                MirStmtKind::GuardStatic {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let current = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let present = b.produce_reg(
                                &Type::Bool,
                                MirOp::NullablePresent { src: current },
                                span,
                                false,
                            );
                            b.consume_temp(current);
                            b.emit(MirStmtKind::Release(current), span);
                            let eval_bb = b.new_block();
                            let end_bb = b.new_block();
                            b.set_term(
                                MirTermKind::Branch {
                                    cond: present,
                                    then_b: end_bb,
                                    else_b: eval_bb,
                                },
                                span,
                            );
                            b.switch_to(eval_bb);
                            // Branch-local temps: see the named-
                            // field `??=` arm.
                            let mark = b.temps.len();
                            let (v, _) = self.expr(b, value)?;
                            let v = self.convert_for_sink(b, v, &field_ty, span);
                            b.consume_temp(v);
                            b.emit(
                                MirStmtKind::StoreStatic {
                                    class: ns.name.clone(),
                                    type_args: Vec::new(),
                                    field: name.name.clone(),
                                    src: v,
                                },
                                span,
                            );
                            b.release_temps_from(mark, span);
                            b.goto(end_bb, span);
                            b.switch_to(end_bb);
                            b.unguard(span);
                            let result = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            Ok((result, field_ty))
                        }
                        _ => {
                            b.emit(
                                MirStmtKind::GuardStatic {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let old = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            let (v, _) = self.expr(b, value)?;
                            let result = b.produce_reg(
                                &field_ty,
                                MirOp::Compound {
                                    op: operator,
                                    cur: old,
                                    value: v,
                                    target: field_ty.clone(),
                                },
                                span,
                                false,
                            );
                            let result = self.convert_for_sink(b, result, &field_ty, span);
                            b.consume_temp(result);
                            b.emit(
                                MirStmtKind::StoreStatic {
                                    class: ns.name.clone(),
                                    type_args: Vec::new(),
                                    field: name.name.clone(),
                                    src: result,
                                },
                                span,
                            );
                            let result = b.produce(
                                &field_ty,
                                MirOp::LoadStaticField {
                                    class: ns.name.clone(),
                                    field: name.name.clone(),
                                },
                                span,
                            );
                            b.unguard(span);
                            Ok((result, field_ty))
                        }
                    };
                }
                return Err(MirError::unsupported(span, "assignment to this static member"));
            }
        }
        let (obj, obj_ty) = self.expr(b, object)?;
        self.gen_named_assignment_eval(b, operator, obj, obj_ty, name, value, span)
    }

    /// Named-field assignment with the receiver already evaluated
    /// (split out of `gen_named_assignment` so the `.message`
    /// routing in `gen_member_assignment` can decide Error-vs-field
    /// on the evaluated receiver type and reuse this for real
    /// `message` fields).
    fn gen_named_assignment_eval(
        &mut self,
        b: &mut BodyB<'a>,
        operator: AssignmentOperator,
        obj: LocalId,
        obj_ty: Type,
        name: &'a Ident,
        value: &'a Expr,
        span: Span,
    ) -> LResult<(LocalId, Type)> {
        use AssignmentOperator::*;
        match &obj_ty {
            Type::Object(_) | Type::Tuple(_) | Type::Named(..) => {
                let field_ty = self.named_field_ty(b, &obj_ty, &name.name, span)?;
                match operator {
                    Assign => {
                        let (v, _) = self.expr(b, value)?;
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreNamedField {
                                obj,
                                name: name.name.clone(),
                                value: v,
                            }),
                            span,
                        );
                        b.consume_temp(v);
                        let result = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        Ok((result, field_ty))
                    }
                    AddAssign if types::is_stringy(&field_ty) => {
                        // String field `+=`: the field form of the
                        // array-element string arm in
                        // `gen_member_assignment` — load, concat,
                        // store. (The generic Compound path below
                        // cannot do strings: codegen's arithmetic
                        // expects scalars.)
                        b.emit(MirStmtKind::GuardObj(obj), span);
                        let old = b.produce_reg(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                            false,
                        );
                        let (v, _) = self.expr(b, value)?;
                        let vs = b.produce(&Type::String, MirOp::ToString { src: v }, span);
                        let joined = b.produce(
                            &Type::String,
                            MirOp::StrConcat { l: old, r: vs },
                            span,
                        );
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreNamedField {
                                obj,
                                name: name.name.clone(),
                                value: joined,
                            }),
                            span,
                        );
                        b.consume_temp(joined);
                        b.emit(MirStmtKind::Release(old), span);
                        let result = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        b.unguard(span);
                        Ok((result, field_ty))
                    }
                    NullishAssign => {
                        // Field `??=`: the field form of the
                        // global/local nullish arms — the value
                        // expression runs only when the field is
                        // absent. (The generic Compound path below
                        // rejects this operator outright.)
                        b.emit(MirStmtKind::GuardObj(obj), span);
                        let current = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        let present = b.produce_reg(
                            &Type::Bool,
                            MirOp::NullablePresent { src: current },
                            span,
                            false,
                        );
                        b.consume_temp(current);
                        b.emit(MirStmtKind::Release(current), span);
                        let eval_bb = b.new_block();
                        let end_bb = b.new_block();
                        b.set_term(
                            MirTermKind::Branch { cond: present, then_b: end_bb, else_b: eval_bb },
                            span,
                        );
                        b.switch_to(eval_bb);
                        // Temps created by the value expression are
                        // released at the end of this block (the
                        // `expr_releasing` pattern): statement-level
                        // cleanup runs in the merge block, where a
                        // release of a temp this branch never
                        // produced would read an uninitialized slot.
                        let mark = b.temps.len();
                        let (v, _) = self.expr(b, value)?;
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreNamedField {
                                obj,
                                name: name.name.clone(),
                                value: v,
                            }),
                            span,
                        );
                        b.consume_temp(v);
                        b.release_temps_from(mark, span);
                        b.goto(end_bb, span);
                        b.switch_to(end_bb);
                        b.unguard(span);
                        let result = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        Ok((result, field_ty))
                    }
                    _ => {
                        b.emit(MirStmtKind::GuardObj(obj), span);
                        let old = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        let (v, _) = self.expr(b, value)?;
                        let result = b.produce_reg(
                            &field_ty,
                            MirOp::Compound {
                                op: operator,
                                cur: old,
                                value: v,
                                target: field_ty.clone(),
                            },
                            span,
                            false,
                        );
                        b.emit(
                            MirStmtKind::Op(MirOp::StoreNamedField {
                                obj,
                                name: name.name.clone(),
                                value: result,
                            }),
                            span,
                        );
                        b.consume_temp(result);
                        b.emit(MirStmtKind::Release(old), span);
                        let result = b.produce(
                            &field_ty,
                            MirOp::LoadNamedField { obj, name: name.name.clone() },
                            span,
                        );
                        b.unguard(span);
                        Ok((result, field_ty))
                    }
                }
            }
            _ => Err(MirError::unsupported(span, "assignment to this property")),
        }
    }
}

// ======================================================================
// Member access and calls
// ======================================================================

impl<'a> Lowerer<'a> {
    fn has_static_field(&self, class: &str, field: &str) -> bool {
        let mut current = self.class_ast.get(class).copied();
        for _ in 0..64 {
            let Some(d) = current.take() else { return false };
            for member in &d.members {
                if let ClassMember::Field { name, is_static: true, .. } = member {
                    if name.name == field {
                        return true;
                    }
                }
            }
            current = match &d.extends {
                Some(e) => match self.resolve_type(e) {
                    Type::Named(parent, _) => self.class_ast.get(parent.as_str()).copied(),
                    _ => None,
                },
                None => None,
            };
        }
        false
    }

    fn static_field_ty(&self, class: &str, field: &str, b: &BodyB<'a>) -> Type {
        let mut current = self.class_ast.get(class).copied();
        for _ in 0..64 {
            let Some(d) = current.take() else { break };
            for member in &d.members {
                if let ClassMember::Field { name, ty, init, is_static: true, .. } = member {
                    if name.name == field {
                        return match ty {
                            Some(t) => self.resolve_type_subst(t, &b.subst()),
                            None => init
                                .as_ref()
                                .map(|init| self.expr_ty(init))
                                .unwrap_or(Type::Never),
                        };
                    }
                }
            }
            current = match &d.extends {
                Some(e) => match self.resolve_type(e) {
                    Type::Named(parent, _) => self.class_ast.get(parent.as_str()).copied(),
                    _ => None,
                },
                None => None,
            };
        }
        Type::Never
    }

    /// The function type of a method used as a value (bound method),
    /// or None when the class has no such method.
    fn method_fn_ty(&self, b: &BodyB<'a>, class: &str, args: &[Type], name: &str) -> Option<Type> {
        if !self.class_by_name.contains_key(class) {
            return None;
        }
        let subst: HashMap<String, Type> = self.classes[self.class_by_name[class]]
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let mut current = self.class_ast.get(class).copied();
        for _ in 0..64 {
            let Some(d) = current.take() else { return None };
            for member in &d.members {
                if let ClassMember::Method { function, is_static: false } = member {
                    if function.name.as_ref().map(|n| n.name.as_str()) == Some(name) {
                        let (_, tys, _, ret) = self.fn_signature(function, &subst).ok()?;
                        let ret = if function.is_async {
                            Type::Named("Promise".to_string(), vec![ret])
                        } else {
                            ret
                        };
                        return Some(Type::Function(tys, Box::new(ret)));
                    }
                }
            }
            current = match &d.extends {
                Some(e) => match self.resolve_type_subst(e, &subst) {
                    Type::Named(parent, _) => self.class_ast.get(parent.as_str()).copied(),
                    _ => None,
                },
                None => None,
            };
        }
        let _ = b;
        None
    }

    /// The declared (or inferred) return type of a function decl,
    /// with the given type substitution applied.
    fn decl_ret_ty(&self, decl_idx: usize, subst: &HashMap<String, Type>) -> Option<Type> {
        let decl = &self.fn_decls[decl_idx];
        let f = self.fn_by_span.get(&decl.span.start)?;
        let is_async = decl.is_async;
        self.fn_signature(f, subst).ok().map(|(_, _, _, ret)| {
            if is_async {
                Type::Named("Promise".to_string(), vec![ret])
            } else {
                ret
            }
        })
    }

    /// Whether codegen's dispatch for this method returns the
    /// receiver itself (`Map.set`, `Set.add`, `Array.sort`): the
    /// result aliases the object value's reference, so it must not
    /// be registered as a separate owned temporary — releasing it
    /// would drop the receiver's own reference.
    fn returns_receiver(obj_ty: &Type, name: &str) -> bool {
        matches!(
            (obj_ty, name),
            (Type::Map(..), "set") | (Type::Set(_), "add") | (Type::Array(_), "sort")
        )
    }

    /// The result type of a method call, mirroring the types codegen's
    /// dispatch produces (builtin tables for string/array/Map/Set,
    /// declared signatures for class and interface methods). Falls
    /// back to the checker's expression type.
    fn method_call_ty(
        &self,
        b: &BodyB<'a>,
        obj_ty: &Type,
        name: &str,
        args: &[MirCallArg],
        e: &Expr,
    ) -> Type {
        let arg_ty = |i: usize| -> Option<Type> {
            match args.get(i) {
                Some(MirCallArg::Value(id)) => Some(b.local_ty(*id)),
                _ => None,
            }
        };
        match obj_ty {
            // A method call on a nullable receiver dispatches on the
            // inner type (codegen's `dispatch_method` unwraps after a
            // presence check). Without this arm the result type fell
            // back to the checker's span-keyed `expr_ty`, whose key —
            // the expression's start offset — is shared by every call
            // in a chain (`x.m().n()` starts both calls at `x`), so a
            // chained call on a nullable receiver picked up the OUTER
            // call's result type and codegen treated the value as
            // that type (e.g. an `int` result read as a string
            // object: segfault).
            Type::Nullable(inner) => {
                let inner = (**inner).clone();
                self.method_call_ty(b, &inner, name, args, e)
            }
            Type::Named(class, targs) => {
                if let Some(Type::Function(_, ret)) = self.method_fn_ty(b, class, targs, name) {
                    return *ret;
                }
                // Interface method signatures.
                if let Some(iface) = self.interfaces.iter().find(|i| i.name.name == *class) {
                    let subst: HashMap<String, Type> = iface
                        .type_params
                        .iter()
                        .map(|t| t.name.clone())
                        .zip(targs.iter().cloned())
                        .collect();
                    for member in &iface.members {
                        if let InterfaceMember::Method { name: mname, return_type, .. } = member {
                            if mname.name == name {
                                if let Some(rt) = return_type {
                                    return self.resolve_type_subst(rt, &subst);
                                }
                            }
                        }
                    }
                }
                self.expr_ty(e)
            }
            Type::Array(elem) => {
                let elem = (**elem).clone();
                match name {
                    "push" | "forEach" => Type::Void,
                    "pop" | "at" => Type::nullable(elem),
                    "slice" | "sort" => Type::Array(Box::new(elem)),
                    "indexOf" | "findIndex" => Type::Int64,
                    "includes" | "some" | "every" => Type::Bool,
                    "join" | "toString" => Type::String,
                    "filter" => Type::Array(Box::new(elem)),
                    "find" => Type::nullable(elem),
                    "map" => match arg_ty(0) {
                        Some(Type::Function(_, ret)) => Type::Array(ret),
                        _ => self.expr_ty(e),
                    },
                    "reduce" => arg_ty(1).unwrap_or(elem),
                    _ => self.expr_ty(e),
                }
            }
            Type::Map(k, v) => match name {
                "get" => Type::nullable((**v).clone()),
                "set" => obj_ty.clone(),
                "has" | "delete" => Type::Bool,
                "clear" | "forEach" => Type::Void,
                "keys" => Type::Array(k.clone()),
                "values" => Type::Array(v.clone()),
                "entries" => Type::Array(Box::new(Type::Tuple(vec![(**k).clone(), (**v).clone()]))),
                _ => self.expr_ty(e),
            },
            Type::Set(elem) => match name {
                "add" => obj_ty.clone(),
                "has" | "delete" => Type::Bool,
                "clear" | "forEach" => Type::Void,
                "values" | "keys" => Type::Array(elem.clone()),
                _ => self.expr_ty(e),
            },
            Type::Error => match name {
                "toString" => Type::String,
                _ => self.expr_ty(e),
            },
            Type::Union(members) => {
                let mut result: Option<Type> = None;
                for m in members {
                    if let Type::Named(class, targs) = m {
                        if let Some(Type::Function(_, ret)) =
                            self.method_fn_ty(b, class, targs, name)
                        {
                            result = Some(match result {
                                None => *ret,
                                Some(prev) => types::join_types(&prev, &ret).unwrap_or(prev),
                            });
                        }
                    }
                }
                result.unwrap_or_else(|| self.expr_ty(e))
            }
            Type::Char32 => match name {
                "codePoint" => Type::Int64,
                "isAlphabetic" | "isAlphanumeric" => Type::Bool,
                _ => Type::String,
            },
            t if types::is_stringy(t) => match name {
                "charAt" => Type::String,
                "at" => Type::nullable(Type::String),
                "codePointAt" => Type::nullable(Type::Int64),
                "includes" | "startsWith" | "endsWith" => Type::Bool,
                "indexOf" => Type::Int64,
                "slice" => Type::StringView,
                "split" => Type::Array(Box::new(Type::String)),
                _ => Type::String,
            },
            _ => self.expr_ty(e),
        }
    }

    /// The return type of `super.name(...)` in the current class
    /// context: the parent class's method signature with the extends
    /// type arguments applied.
    fn super_method_ty(&self, b: &BodyB<'a>, name: &str) -> Option<Type> {
        let (class_name, class_args) = b.class_ctx.as_ref()?;
        let decl = self.class_ast.get(class_name.as_str())?;
        let extends = decl.extends.as_ref()?;
        let subst: HashMap<String, Type> = self.classes[self.class_by_name[class_name.as_str()]]
            .type_params
            .iter()
            .cloned()
            .zip(class_args.iter().cloned())
            .collect();
        let Type::Named(parent, parent_args) = self.resolve_type_subst(extends, &subst)
        else {
            return None;
        };
        match self.method_fn_ty(b, &parent, &parent_args, name) {
            Some(Type::Function(_, ret)) => Some(*ret),
            _ => None,
        }
    }

    /// The produced type of a member access (mirrors the dispatch in
    /// codegen's `gen_member_on`).
    fn member_get_ty(&self, b: &BodyB<'a>, obj_ty: &Type, prop: &MemberProperty, e: &Expr) -> Type {
        match prop {
            MemberProperty::Identifier(name) => {
                if let Some(ty) = types::member_result_type(obj_ty, prop) {
                    return ty;
                }
                match obj_ty {
                    // Phase 9: a value type's field type comes from
                    // the type itself (the span-keyed map cannot be
                    // trusted at a member chain's shared span start).
                    Type::ValueStruct(_, fields) => fields
                        .iter()
                        .find(|(n, _)| n == &name.name)
                        .map(|(_, t)| t.clone())
                        .unwrap_or_else(|| self.expr_ty(e)),
                    Type::Object(_) | Type::Tuple(_) | Type::Named(..) => {
                        if let Ok(ty) = self.named_field_ty(b, obj_ty, &name.name, e.span) {
                            return ty;
                        }
                        if let Type::Named(class, args) = obj_ty {
                            if let Some(ty) = self.method_fn_ty(b, class, args, &name.name) {
                                return ty;
                            }
                        }
                        self.expr_ty(e)
                    }
                    Type::Nullable(inner) => self.member_get_ty(b, inner, prop, e),
                    Type::Union(members) => {
                        // Mirror codegen's `gen_union_member` result
                        // type exactly: one distinct field type wins;
                        // a spread of literal types becomes the
                        // literal union; otherwise the first type.
                        let mut distinct: Vec<Type> = Vec::new();
                        for m in members {
                            if let Ok(ty) = self.named_field_ty(b, m, &name.name, e.span) {
                                if !distinct.contains(&ty) {
                                    distinct.push(ty);
                                }
                            }
                        }
                        match distinct.len() {
                            0 => self.expr_ty(e),
                            1 => distinct[0].clone(),
                            _ if distinct.iter().all(|t| {
                                matches!(t, Type::StrLit(_) | Type::BoolLit(_))
                            }) =>
                            {
                                Type::union(distinct)
                            }
                            _ => distinct[0].clone(),
                        }
                    }
                    _ => self.expr_ty(e),
                }
            }
            MemberProperty::Computed(index) => match obj_ty {
                Type::Array(elem) => (**elem).clone(),
                t if types::is_stringy(t) => Type::String,
                Type::Tuple(items) => {
                    if let ExprKind::Literal(Literal::Int(raw)) = &index.kind {
                        let i = types::parse_int_literal(raw) as usize;
                        items.get(i).cloned().unwrap_or(Type::Never)
                    } else {
                        Type::Never
                    }
                }
                Type::Nullable(inner) => {
                    let inner = (**inner).clone();
                    self.member_get_ty(b, &inner, prop, e)
                }
                _ => self.expr_ty(e),
            },
        }
    }

    fn gen_member(
        &mut self,
        b: &mut BodyB<'a>,
        object: &'a Expr,
        property: &'a MemberProperty,
        optional: bool,
        e: &'a Expr,
    ) -> LResult<LocalId> {
        let span = e.span;
        // Static member access through a class name.
        if let ExprKind::Identifier(ident) = &object.kind {
            if b.lookup_var(&ident.name).is_none()
                && b.lookup_fn(&ident.name).is_none()
                && !self.globals.iter().any(|g| g.name == ident.name)
                && self.class_by_name.contains_key(&ident.name)
            {
                if let MemberProperty::Identifier(prop) = property {
                    if self.has_static_field(&ident.name, &prop.name) {
                        let ty = self.static_field_ty(&ident.name, &prop.name, b);
                        return Ok(b.produce(
                            &ty,
                            MirOp::LoadStaticField { class: ident.name.clone(), field: prop.name.clone() },
                            span,
                        ));
                    }
                    if let Some(decl) = self.find_static_fn_decl(&ident.name, &prop.name) {
                        let ty = self.expr_ty(e);
                        return Ok(b.produce(
                            &ty,
                            MirOp::FnValue { decl_span: self.fn_decls[decl].span.start },
                            span,
                        ));
                    }
                }
                return Err(MirError::unsupported(span, "this static member"));
            }
        }
        // Math constants.
        if let ExprKind::Identifier(ident) = &object.kind {
            if ident.name == "Math"
                && b.lookup_var("Math").is_none()
                && !self.globals.iter().any(|g| g.name == "Math")
            {
                if let MemberProperty::Identifier(prop) = property {
                    let value = match prop.name.as_str() {
                        "PI" => Some(std::f64::consts::PI),
                        "E" => Some(std::f64::consts::E),
                        _ => None,
                    };
                    if let Some(value) = value {
                        return Ok(b.produce_reg(&Type::Float64, MirOp::ConstFloat(value), span, false));
                    }
                }
                return Err(MirError::unsupported(
                    span,
                    "`Math` members other than calls and the PI/E constants",
                ));
            }
        }
        let (obj, obj_ty) = self.expr(b, object)?;
        // Phase 9: member access through a raw pointer — field
        // reads go through the pointer; indexing is load-through-
        // arithmetic (`p[i]` is `*(p + i)`).
        if matches!(obj_ty, Type::Pointer(_) | Type::CString) && !optional {
            // The result type is resolved structurally: the
            // span-keyed type map holds the outermost expression's
            // type at a member chain's shared span start.
            let result_ty = self.place_field_ty(b, &obj_ty, property, span);
            match property {
                MemberProperty::Identifier(prop) => {
                    return Ok(b.produce(
                        &result_ty,
                        MirOp::PtrFieldGet { ptr: obj, name: prop.name.clone() },
                        span,
                    ));
                }
                MemberProperty::Computed(index) => {
                    let pointee = match &obj_ty {
                        Type::Pointer(inner) => (**inner).clone(),
                        _ => Type::UInt8,
                    };
                    let (idx, _) = self.expr(b, index)?;
                    let elem_ptr = b.produce(
                        &obj_ty,
                        MirOp::PtrAdd {
                            ptr: obj,
                            offset: idx,
                            pointee,
                            subtract: false,
                        },
                        span,
                    );
                    return Ok(b.produce(
                        &result_ty,
                        MirOp::DerefLoad { ptr: elem_ptr },
                        span,
                    ));
                }
            }
        }
        if optional {
            let Type::Nullable(inner) = &obj_ty else {
                let ty = self.member_get_ty(b, &obj_ty, property, e);
                let prop = self.mir_prop(b, property)?;
                return Ok(b.produce(
                    &ty,
                    MirOp::MemberGet { obj, prop, optional: false },
                    span,
                ));
            };
            let inner = (**inner).clone();
            let present = b.produce_reg(
                &Type::Bool,
                MirOp::NullablePresent { src: obj },
                span,
                false,
            );
            let some_bb = b.new_block();
            let none_bb = b.new_block();
            let end_bb = b.new_block();
            b.set_term(
                MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
                span,
            );
            b.switch_to(some_bb);
            let mark = b.temps.len();
            let unwrapped = b.produce_reg(
                &inner,
                MirOp::UnwrapNullable { src: obj, inner: inner.clone() },
                span,
                false,
            );
            let inner_ty = inner.clone();
            let v_ty = self.member_get_ty(b, &inner_ty, property, e);
            let prop = self.mir_prop(b, property)?;
            let v = b.produce(
                &v_ty,
                MirOp::MemberGet { obj: unwrapped, prop, optional: false },
                span,
            );
            let result_ty = if matches!(v_ty, Type::Nullable(_)) {
                v_ty.clone()
            } else {
                Type::nullable(v_ty.clone())
            };
            let result = b.new_local(None, result_ty.clone(), LocalKind::Slot);
            self.store_branch_result(b, result, v, mark, span);
            b.goto(end_bb, span);
            b.switch_to(none_bb);
            let zero = b.produce_reg(&result_ty, MirOp::Zero, span, false);
            b.store_plain(result, zero, span);
            b.goto(end_bb, span);
            b.switch_to(end_bb);
            let v = self.load_result(b, result, span, true);
            return Ok(v);
        }
        let ty = self.member_get_ty(b, &obj_ty, property, e);
        if let Type::Tuple(_) = &obj_ty {
            if let MemberProperty::Computed(index) = property {
                if let ExprKind::Literal(Literal::Int(raw)) = &index.kind {
                    let i = types::parse_int_literal(raw) as usize;
                    return Ok(b.produce(
                        &ty,
                        MirOp::LoadTupleField { obj, index: i },
                        span,
                    ));
                }
            }
        }
        let prop = self.mir_prop(b, property)?;
        Ok(b.produce(
            &ty,
            MirOp::MemberGet { obj, prop, optional: false },
            span,
        ))
    }

    fn mir_prop(&mut self, b: &mut BodyB<'a>, property: &'a MemberProperty) -> LResult<MirProp> {
        match property {
            MemberProperty::Identifier(name) => Ok(MirProp::Named(name.name.clone())),
            MemberProperty::Computed(index) => {
                let (idx, _) = self.expr(b, index)?;
                Ok(MirProp::Computed(idx))
            }
        }
    }

    fn find_static_fn_decl(&self, class: &str, name: &str) -> Option<usize> {
        let class_idx = *self.class_by_name.get(class)?;
        for member in &self.classes[class_idx].members {
            if let MirMember::Method { decl, is_static: true } = member {
                if self.fn_decls[*decl].name.as_deref() == Some(name) {
                    return Some(*decl);
                }
            }
        }
        // Inherited statics.
        if let Some(decl) = self.class_ast.get(class) {
            if let Some(extends) = &decl.extends {
                if let Type::Named(parent, _) = self.resolve_type(extends) {
                    return self.find_static_fn_decl(&parent, name);
                }
            }
        }
        None
    }

    /// Evaluate call arguments into locals, in source order. Every
    /// provided argument temporary is consumed by the call: the
    /// emitter's argument discipline (the old `gen_call_args`)
    /// releases them after the call returns.
    fn eval_call_args(
        &mut self,
        b: &mut BodyB<'a>,
        arguments: &'a [CallArgument],
    ) -> LResult<Vec<MirCallArg>> {
        let mut out = Vec::new();
        for arg in arguments {
            match arg {
                CallArgument::Expression(e) => {
                    let (v, _) = self.expr(b, e)?;
                    b.consume_temp(v);
                    out.push(MirCallArg::Value(v));
                }
                CallArgument::Spread(e) => {
                    let (v, _) = self.expr(b, e)?;
                    b.consume_temp(v);
                    out.push(MirCallArg::Spread(v, e.span));
                }
            }
        }
        Ok(out)
    }

    /// Arguments for the builtin-object calls and other paths that
    /// used codegen's `gen_args`: plain expressions only.
    fn eval_plain_args(
        &mut self,
        b: &mut BodyB<'a>,
        arguments: &'a [CallArgument],
    ) -> LResult<Vec<LocalId>> {
        let mut out = Vec::new();
        for arg in arguments {
            match arg {
                CallArgument::Expression(e) => {
                    let (v, _) = self.expr(b, e)?;
                    b.consume_temp(v);
                    out.push(v);
                }
                CallArgument::Spread(_) => {
                    return Err(MirError::unsupported(arg_span(arg), "spread arguments"))
                }
            }
        }
        Ok(out)
    }

    fn gen_call(
        &mut self,
        b: &mut BodyB<'a>,
        callee: &'a Expr,
        arguments: &'a [CallArgument],
        optional: bool,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        if let ExprKind::Member { object, property, optional: member_optional } = &callee.kind {
            return self.gen_method_call(b, object, property, arguments, optional || *member_optional, e);
        }
        if matches!(callee.kind, ExprKind::Super) {
            return Err(MirError::msg(
                span,
                "`super(...)` is only valid as the first statement of a derived class constructor",
            ));
        }
        if let Some((def_span, type_args)) = self.generic_calls.get(&e.span.start).cloned() {
            let args = self.eval_call_args(b, arguments)?;
            let ty = self
                .fn_by_span
                .get(&def_span)
                .and_then(|f| {
                    let subst: HashMap<String, Type> = f
                        .type_params
                        .iter()
                        .map(|t| t.name.clone())
                        .zip(type_args.iter().cloned())
                        .collect();
                    let is_async = f.is_async;
                    self.fn_signature(f, &subst).ok().map(|(_, _, _, ret)| {
                        if is_async {
                            Type::Named("Promise".to_string(), vec![ret])
                        } else {
                            ret
                        }
                    })
                })
                .unwrap_or_else(|| self.expr_ty(e));
            let v = b.produce(
                &ty,
                MirOp::CallGeneric { decl_span: def_span, type_args, args },
                span,
            );
            return Ok((v, ty));
        }
        let ExprKind::Identifier(ident) = &callee.kind else {
            let (v, vty) = self.expr(b, callee)?;
            if let Type::Function(_, ret) = &vty {
                let ret = (**ret).clone();
                let args = self.eval_call_args(b, arguments)?;
                let out = b.produce(&ret, MirOp::CallValue { callee: v, args }, span);
                return Ok((out, ret));
            }
            return Err(MirError::unsupported(span, "calls through values"));
        };
        if let Some(var) = b.lookup_var(&ident.name) {
            let vty = b.local_ty(var);
            let v = b.produce(&vty, MirOp::Copy(var), span);
            if let Type::Function(_, ret) = &vty {
                let ret = (**ret).clone();
                let args = self.eval_call_args(b, arguments)?;
                let out = b.produce(&ret, MirOp::CallValue { callee: v, args }, span);
                return Ok((out, ret));
            }
            return Err(MirError::msg(span, format!("`{}` is not a function", ident.name)));
        }
        if self.globals.iter().any(|g| g.name == ident.name) {
            let gty = self
                .globals
                .iter()
                .find(|g| g.name == ident.name)
                .unwrap()
                .ty
                .clone();
            let v = b.produce(&gty, MirOp::LoadGlobal(ident.name.clone()), span);
            if let Type::Function(_, ret) = &gty {
                let ret = (**ret).clone();
                let args = self.eval_call_args(b, arguments)?;
                let out = b.produce(&ret, MirOp::CallValue { callee: v, args }, span);
                return Ok((out, ret));
            }
            return Err(MirError::msg(span, format!("`{}` is not a function", ident.name)));
        }
        if ident.name == "parseInt" || ident.name == "parseFloat" {
            if arguments.len() != 1 {
                return Err(MirError::msg(
                    span,
                    format!("`{}` takes exactly one argument", ident.name),
                ));
            }
            let CallArgument::Expression(arg_expr) = &arguments[0] else {
                return Err(MirError::unsupported(span, "spread arguments"));
            };
            let (v, _) = self.expr(b, arg_expr)?;
            b.consume_temp(v);
            let result_ty = if ident.name == "parseInt" {
                Type::nullable(Type::Int64)
            } else {
                Type::nullable(Type::Float64)
            };
            let out = b.produce(
                &result_ty,
                MirOp::ParseCall { name: ident.name.clone(), args: vec![v] },
                span,
            );
            return Ok((out, result_ty));
        }
        if ident.name == "atomic" {
            if arguments.len() != 1 {
                return Err(MirError::msg(
                    span,
                    "`atomic` takes exactly one argument".to_string(),
                ));
            }
            let CallArgument::Expression(arg_expr) = &arguments[0] else {
                return Err(MirError::unsupported(span, "spread arguments"));
            };
            let (v, vty) = self.expr(b, arg_expr)?;
            let Type::Function(params, ret) = &vty else {
                return Err(MirError::msg(
                    span,
                    format!("`atomic` expects a `() => T` callback, found `{vty}`"),
                ));
            };
            if !params.is_empty() {
                return Err(MirError::msg(
                    span,
                    "`atomic` expects a `() => T` callback".to_string(),
                ));
            }
            let ret = (**ret).clone();
            b.consume_temp(v);
            let out = b.produce(&ret, MirOp::AtomicCall { callee: v }, span);
            return Ok((out, ret));
        }
        let Some(decl) = b.lookup_fn(&ident.name) else {
            return Err(MirError::msg(
                span,
                format!("unknown function `{}` in codegen", ident.name),
            ));
        };
        let args = self.eval_call_args(b, arguments)?;
        let ty = self
            .fn_by_span
            .get(&self.fn_decls[decl].span.start)
            .and_then(|f| {
                let subst: HashMap<String, Type> = f
                    .type_params
                    .iter()
                    .map(|t| (t.name.clone(), Type::TypeVar(t.name.clone())))
                    .collect();
                self.decl_ret_ty(decl, &subst)
            })
            .unwrap_or_else(|| self.expr_ty(e));
        // Phase 9: an imported C function calls its C symbol.
        if self.c_functions.contains_key(&ident.name) {
            let v = b.produce(&ty, MirOp::CallC { decl, args }, span);
            return Ok((v, ty));
        }
        let v = b.produce(&ty, MirOp::CallPlain { decl, args }, span);
        Ok((v, ty))
    }

    fn gen_method_call(
        &mut self,
        b: &mut BodyB<'a>,
        object: &'a Expr,
        property: &'a MemberProperty,
        arguments: &'a [CallArgument],
        optional: bool,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        let MemberProperty::Identifier(method) = property else {
            return Err(MirError::unsupported(span, "calls through members"));
        };
        let method_name = method.name.clone();
        // Builtin objects first (their "receiver" is not a value).
        if let ExprKind::Identifier(ns) = &object.kind {
            match ns.name.as_str() {
                "console" => {
                    // Arguments are evaluated and printed one at a
                    // time, in order (the old codegen's loop): a
                    // later argument's side effects print after the
                    // earlier arguments.
                    if !matches!(method_name.as_str(), "log" | "error" | "warn") {
                        return Err(MirError::unsupported(
                            span,
                            &format!("`console.{method_name}`"),
                        ));
                    }
                    let stderr = matches!(method_name.as_str(), "error" | "warn");
                    b.emit(MirStmtKind::Op(MirOp::ConsoleBegin { stderr }), span);
                    for (i, arg) in arguments.iter().enumerate() {
                        match arg {
                            CallArgument::Expression(ae) => {
                                if i > 0 {
                                    b.emit(
                                        MirStmtKind::Op(MirOp::ConsoleSpace),
                                        arg_span(arg),
                                    );
                                }
                                let (v, _) = self.expr(b, ae)?;
                                b.consume_temp(v);
                                b.emit(
                                    MirStmtKind::Op(MirOp::ConsolePrint { value: v }),
                                    arg_span(arg),
                                );
                            }
                            CallArgument::Spread(_) => {
                                return Err(MirError::unsupported(
                                    arg_span(arg),
                                    "spread call arguments",
                                ))
                            }
                        }
                    }
                    b.emit(MirStmtKind::Op(MirOp::ConsoleEnd), span);
                    let v = b.produce(&Type::Void, MirOp::Zero, span);
                    return Ok((v, Type::Void));
                }
                "Math" => {
                    for arg in arguments {
                        if matches!(arg, CallArgument::Spread(_)) {
                            return Err(MirError::unsupported(span, "spread arguments to `Math`"));
                        }
                    }
                    let args = self.eval_plain_args(b, arguments)?;
                    let v = b.produce(
                        &Type::Float64,
                        MirOp::MathCall { method: method_name, args },
                        span,
                    );
                    return Ok((v, Type::Float64));
                }
                "String" => {
                    for arg in arguments {
                        if matches!(arg, CallArgument::Spread(_)) {
                            return Err(MirError::unsupported(span, "spread arguments to `String`"));
                        }
                    }
                    let args = self.eval_plain_args(b, arguments)?;
                    let v = b.produce(
                        &Type::String,
                        MirOp::StringCall { method: method_name, args },
                        span,
                    );
                    return Ok((v, Type::String));
                }
                "JSON" => {
                    let args = self.eval_plain_args(b, arguments)?;
                    let ty = if method_name == "stringify" {
                        Type::String
                    } else {
                        self.expr_ty(e)
                    };
                    let v = b.produce(
                        &ty,
                        MirOp::JsonCall { method: method_name, args },
                        span,
                    );
                    return Ok((v, ty));
                }
                "Promise" => {
                    let args = self.eval_plain_args(b, arguments)?;
                    let ty = self.expr_ty(e);
                    let v = b.produce(
                        &ty,
                        MirOp::PromiseCall { method: method_name, args },
                        span,
                    );
                    return Ok((v, ty));
                }
                _ => {}
            }
        }
        // super.method(...)
        if matches!(object.kind, ExprKind::Super) {
            let args = self.eval_call_args(b, arguments)?;
            let ty = self
                .super_method_ty(b, &method_name)
                .unwrap_or_else(|| self.expr_ty(e));
            let v = b.produce(&ty, MirOp::CallSuperMethod { name: method_name, args }, span);
            return Ok((v, ty));
        }
        // Static method call through a class name.
        if let ExprKind::Identifier(ns) = &object.kind {
            if b.lookup_var(&ns.name).is_none()
                && b.lookup_fn(&ns.name).is_none()
                && !self.globals.iter().any(|g| g.name == ns.name)
                && self.class_by_name.contains_key(&ns.name)
            {
                if let Some(decl) = self.find_static_fn_decl(&ns.name, &method_name) {
                    let args = self.eval_call_args(b, arguments)?;
                    let type_args = match &b.class_ctx {
                        Some((c, a)) if c == &ns.name => a.clone(),
                        _ => Vec::new(),
                    };
                    let ty = self
                        .fn_by_span
                        .get(&self.fn_decls[decl].span.start)
                        .and_then(|f| {
                            let mut subst: HashMap<String, Type> = self.classes
                                [self.class_by_name[ns.name.as_str()]]
                                .type_params
                                .iter()
                                .cloned()
                                .zip(type_args.iter().cloned())
                                .collect();
                            for t in &f.type_params {
                                subst.entry(t.name.clone())
                                    .or_insert_with(|| Type::TypeVar(t.name.clone()));
                            }
                            self.decl_ret_ty(decl, &subst)
                        })
                        .unwrap_or_else(|| self.expr_ty(e));
                    let v = b.produce(
                        &ty,
                        MirOp::CallStatic {
                            class: ns.name.clone(),
                            type_args,
                            name: method_name,
                            args,
                        },
                        span,
                    );
                    return Ok((v, ty));
                }
                if self.has_static_field(&ns.name, &method_name) {
                    let fty = self.static_field_ty(&ns.name, &method_name, b);
                    let fv = b.produce(
                        &fty,
                        MirOp::LoadStaticField { class: ns.name.clone(), field: method_name.clone() },
                        span,
                    );
                    let args = self.eval_call_args(b, arguments)?;
                    let ty = match &fty {
                        Type::Function(_, ret) => (**ret).clone(),
                        _ => self.expr_ty(e),
                    };
                    let v = b.produce(&ty, MirOp::CallValue { callee: fv, args }, span);
                    return Ok((v, ty));
                }
                return Err(MirError::msg(
                    span,
                    format!("class `{}` has no static method `{method_name}`", ns.name),
                ));
            }
        }
        // Phase 9: a method call on a value type goes through the
        // value's place — the method receives the storage address,
        // so mutations land in the original storage, not a copy.
        // (A `this` receiver inside a value method has pointer
        // type; its place root is the dereferenced pointer.)
        {
            let receiver_ty = self.place_object_ty(b, object);
            let is_value_receiver = matches!(receiver_ty, Type::ValueStruct(..));
            let is_pointer_receiver = matches!(&receiver_ty, Type::Pointer(inner) if matches!(&**inner, Type::ValueStruct(..)));
            if (is_value_receiver || is_pointer_receiver) && !optional {
                let (root, steps) = if is_pointer_receiver {
                    // `p.method()`: the place is the pointee.
                    let (ptr, _) = self.expr(b, object)?;
                    (MirPlaceRoot::Deref(ptr), Vec::new())
                } else {
                    let (root, steps, _) = self.expr_place(b, object)?;
                    (root, steps)
                };
                let args = self.eval_call_args(b, arguments)?;
                let ty = self.expr_ty(e);
                let v = b.produce(
                    &ty,
                    MirOp::PlaceCall { root, steps, name: method_name.clone(), args },
                    span,
                );
                return Ok((v, ty));
            }
        }
        let (obj, obj_ty) = self.expr(b, object)?;
        if optional {
            let Type::Nullable(inner) = &obj_ty else {
                let args = self.eval_call_args(b, arguments)?;
                let ty = self.method_call_ty(b, &obj_ty, &method_name, &args, e);
                let register = !Self::returns_receiver(&obj_ty, &method_name);
                let v = b.produce_reg(
                    &ty,
                    MirOp::CallMember {
                        obj,
                        prop: MirProp::Named(method_name),
                        args,
                        optional: false,
                    },
                    span,
                    register,
                );
                return Ok((v, ty));
            };
            let inner = (**inner).clone();
            let present = b.produce_reg(
                &Type::Bool,
                MirOp::NullablePresent { src: obj },
                span,
                false,
            );
            let some_bb = b.new_block();
            let none_bb = b.new_block();
            let end_bb = b.new_block();
            b.set_term(
                MirTermKind::Branch { cond: present, then_b: some_bb, else_b: none_bb },
                span,
            );
            b.switch_to(some_bb);
            let mark = b.temps.len();
            let unwrapped = b.produce_reg(
                &inner,
                MirOp::UnwrapNullable { src: obj, inner: inner.clone() },
                span,
                false,
            );
            let args = self.eval_call_args(b, arguments)?;
            let call_ty = self.method_call_ty(b, &inner, &method_name, &args, e);
            let register = !Self::returns_receiver(&inner, &method_name);
            let v = b.produce_reg(
                &call_ty,
                MirOp::CallMember {
                    obj: unwrapped,
                    prop: MirProp::Named(method_name),
                    args,
                    optional: false,
                },
                span,
                register,
            );
            let result_ty = if matches!(call_ty, Type::Nullable(_)) {
                call_ty.clone()
            } else {
                Type::nullable(call_ty.clone())
            };
            let result = b.new_local(None, result_ty.clone(), LocalKind::Slot);
            self.store_branch_result(b, result, v, mark, span);
            b.goto(end_bb, span);
            b.switch_to(none_bb);
            let zero = b.produce_reg(&result_ty, MirOp::Zero, span, false);
            b.store_plain(result, zero, span);
            b.goto(end_bb, span);
            b.switch_to(end_bb);
            let v = self.load_result(b, result, span, true);
            return Ok((v, result_ty));
        }
        let args = self.eval_call_args(b, arguments)?;
        let ty = self.method_call_ty(b, &obj_ty, &method_name, &args, e);
        let register = !Self::returns_receiver(&obj_ty, &method_name);
        let v = b.produce_reg(
            &ty,
            MirOp::CallMember { obj, prop: MirProp::Named(method_name), args, optional: false },
            span,
            register,
        );
        Ok((v, ty))
    }
}

/// The span of a call argument (for diagnostics).
fn arg_span(arg: &CallArgument) -> Span {
    match arg {
        CallArgument::Expression(e) => e.span,
        CallArgument::Spread(e) => e.span,
    }
}

// ======================================================================
// Construction, literals, closures
// ======================================================================

impl<'a> Lowerer<'a> {
    fn gen_new(
        &mut self,
        b: &mut BodyB<'a>,
        callee: &'a Expr,
        type_args: &'a [TypeExpr],
        arguments: Option<&'a [CallArgument]>,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        let ExprKind::Identifier(name) = &callee.kind else {
            return Err(MirError::unsupported(span, "this `new` expression"));
        };
        let name = name.name.clone();
        let arguments: &'a [CallArgument] = arguments.unwrap_or(&[]);
        let resolved_args: Vec<Type> = type_args
            .iter()
            .map(|t| self.resolve_type_subst(t, &b.subst()))
            .collect();
        match name.as_str() {
            "Error" => {
                let args = self.eval_plain_args(b, arguments)?;
                let v = b.produce(
                    &Type::Error,
                    MirOp::NewBuiltin { kind: name, type_args: Vec::new(), args: args.into_iter().map(MirCallArg::Value).collect() },
                    span,
                );
                Ok((v, Type::Error))
            }
            "Channel" if !self.class_by_name.contains_key("Channel")
                && !self.interface_by_name.contains_key("Channel") =>
            {
                let elem = resolved_args.into_iter().next().unwrap_or(Type::Never);
                let ty = Type::Named("Channel".to_string(), vec![elem.clone()]);
                let v = b.produce(
                    &ty,
                    MirOp::NewBuiltin { kind: name, type_args: vec![elem], args: Vec::new() },
                    span,
                );
                Ok((v, ty))
            }
            "Array" | "Map" | "Set" => {
                let args = self.eval_call_args(b, arguments)?;
                // The result type comes from the constructor's own
                // type arguments (the expression's checker type is the
                // type of any enclosing expression sharing the span).
                let ty = match (name.as_str(), resolved_args.len()) {
                    ("Array", 1) => Type::Array(Box::new(resolved_args[0].clone())),
                    ("Map", 2) => Type::Map(
                        Box::new(resolved_args[0].clone()),
                        Box::new(resolved_args[1].clone()),
                    ),
                    ("Set", 1) => Type::Set(Box::new(resolved_args[0].clone())),
                    _ => self.expr_ty(e),
                };
                let v = b.produce(
                    &ty,
                    MirOp::NewBuiltin { kind: name, type_args: resolved_args, args },
                    span,
                );
                Ok((v, ty))
            }
            _ => {
                if !self.class_by_name.contains_key(&name) {
                    return Err(MirError::msg(span, format!("unknown class `{name}` in codegen")));
                }
                let args = self.eval_call_args(b, arguments)?;
                let ty = Type::Named(name.clone(), resolved_args.clone());
                let v = b.produce(
                    &ty,
                    MirOp::New { class: name, type_args: resolved_args, args },
                    span,
                );
                Ok((v, ty))
            }
        }
    }

    fn gen_array_literal(
        &mut self,
        b: &mut BodyB<'a>,
        elements: &'a [ArrayElement],
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        let target = self.expr_ty(e);
        if let Type::Tuple(items) = &target {
            let items = items.clone();
            let mut elems = Vec::new();
            for (i, element) in elements.iter().enumerate() {
                match element {
                    ArrayElement::Spread(_) => {
                        return Err(MirError::unsupported(span, "spread elements in a tuple literal"))
                    }
                    ArrayElement::Expression(item) => {
                        let (v, _) = self.expr(b, item)?;
                        let piece = self.convert_for_sink(b, v, &items[i], span);
                        b.consume_temp(piece);
                        elems.push(MirArrayElem::Single(piece));
                    }
                }
            }
            let v = b.produce(
                &target,
                MirOp::ArrayLiteral { elems, tuple: Some(items) },
                span,
            );
            return Ok((v, target));
        }
        let mut elem_ty = match &target {
            Type::Array(elem) => Some((**elem).clone()),
            _ => None,
        };
        let mut elems = Vec::new();
        for element in elements {
            match element {
                ArrayElement::Expression(item) => {
                    let (v, vty) = self.expr(b, item)?;
                    if elem_ty.is_none() {
                        elem_ty = Some(vty);
                    }
                    elems.push(MirArrayElem::Single(v));
                }
                ArrayElement::Spread(item) => {
                    let (v, _) = self.expr(b, item)?;
                    elems.push(MirArrayElem::Spread(v));
                }
            }
        }
        let Some(elem_ty) = elem_ty else {
            return Err(MirError::msg(
                span,
                "cannot infer the element type of an empty array literal",
            ));
        };
        let result_ty = Type::Array(Box::new(elem_ty));
        let v = b.produce(&result_ty, MirOp::ArrayLiteral { elems, tuple: None }, span);
        Ok((v, result_ty))
    }

    fn gen_object_literal(
        &mut self,
        b: &mut BodyB<'a>,
        properties: &'a [ObjectProperty],
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        // Methods are rejected before anything is evaluated.
        for property in properties {
            if matches!(property, ObjectProperty::Method { .. }) {
                return Err(MirError::unsupported(span, "methods in object literals"));
            }
        }
        let target = self.expr_ty(e);
        match &target {
            Type::Map(..) => {
                let mut items = Vec::new();
                for property in properties {
                    match property {
                        ObjectProperty::KeyValue { key, value } => {
                            let key = object_key_name(key, span)?;
                            let (v, _) = self.expr(b, value)?;
                            items.push((key, v));
                        }
                        ObjectProperty::Shorthand(ident) => {
                            let v = self.gen_shorthand(b, ident, span)?;
                            items.push((ident.name.clone(), v));
                        }
                        ObjectProperty::Spread(_) => {
                            return Err(MirError::unsupported(span, "spread into a `Map` literal"))
                        }
                        ObjectProperty::Method { .. } => unreachable!(),
                    }
                }
                let v = b.produce(&target, MirOp::MapLiteral { target: target.clone(), items }, span);
                Ok((v, target))
            }
            Type::Object(_) | Type::Named(..) | Type::Union(_) => {
                let fields = self.collect_literal_fields(b, properties, span)?;
                let target = match &target {
                    Type::Union(members) => {
                        let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                        let found = members.iter().find(|m| {
                            matches!(m, Type::Object(ofields) if
                                ofields.iter().all(|(n, _)| names.contains(&n.as_str()))
                                    && names.iter().all(|n| ofields.iter().any(|(on, _)| on == n)))
                        });
                        let Some(found) = found else {
                            return Err(MirError::msg(span, "no union member matches this object literal"));
                        };
                        found.clone()
                    }
                    t => t.clone(),
                };
                for (_, value) in &fields {
                    b.consume_temp(*value);
                }
                let v = b.produce(
                    &target,
                    MirOp::ObjectLiteral { target: target.clone(), fields },
                    span,
                );
                Ok((v, target))
            }
            // Phase 9: a value type is built by an object literal
            // against its annotation. Fields the literal omits take
            // their declared initializers, spliced in here.
            Type::ValueStruct(name, _) => {
                let mut fields = self.collect_literal_fields(b, properties, span)?;
                if let Some(&class_idx) = self.class_by_name.get(name.as_str()) {
                    let members = self.classes[class_idx].members.clone();
                    for member in &members {
                        if let MirMember::Field {
                            name: field_name,
                            init: Some(init_body),
                            is_static: false,
                            ..
                        } = member
                        {
                            if fields.iter().any(|(n, _)| n == field_name) {
                                continue;
                            }
                            let value_ty = self
                                .bodies[*init_body]
                                .as_ref()
                                .and_then(|body| body.result_ty.clone())
                                .unwrap_or(Type::Never);
                            let value = b.produce(
                                &value_ty,
                                MirOp::Splice { body: *init_body },
                                span,
                            );
                            fields.push((field_name.clone(), value));
                        }
                    }
                }
                for (_, value) in &fields {
                    b.consume_temp(*value);
                }
                let v = b.produce(
                    &target,
                    MirOp::ObjectLiteral { target: target.clone(), fields },
                    span,
                );
                Ok((v, target))
            }
            _ => Err(MirError::msg(
                span,
                format!("an object literal cannot have type `{target}`"),
            )),
        }
    }

    fn gen_shorthand(&mut self, b: &mut BodyB<'a>, ident: &Ident, span: Span) -> LResult<LocalId> {
        if let Some(local) = b.lookup_var(&ident.name) {
            let ty = b.local_ty(local);
            return Ok(b.produce(&ty, MirOp::Copy(local), span));
        }
        if self.globals.iter().any(|g| g.name == ident.name) {
            let ty = self
                .globals
                .iter()
                .find(|g| g.name == ident.name)
                .unwrap()
                .ty
                .clone();
            return Ok(b.produce(&ty, MirOp::LoadGlobal(ident.name.clone()), span));
        }
        Err(MirError::msg(span, format!("unknown identifier `{}`", ident.name)))
    }

    /// Evaluate an object literal's fields in source order (later
    /// duplicates win), expanding spreads field by field.
    fn collect_literal_fields(
        &mut self,
        b: &mut BodyB<'a>,
        properties: &'a [ObjectProperty],
        span: Span,
    ) -> LResult<Vec<(String, LocalId)>> {
        let mut fields: Vec<(String, LocalId)> = Vec::new();
        for property in properties {
            match property {
                ObjectProperty::KeyValue { key, value } => {
                    let key = object_key_name(key, span)?;
                    let (v, _) = self.expr(b, value)?;
                    fields.retain(|(n, _)| n != &key);
                    fields.push((key, v));
                }
                ObjectProperty::Shorthand(ident) => {
                    let v = self.gen_shorthand(b, ident, span)?;
                    fields.retain(|(n, _)| n != &ident.name);
                    fields.push((ident.name.clone(), v));
                }
                ObjectProperty::Spread(source) => {
                    let (v, vty) = self.expr(b, source)?;
                    let names = self.shape_field_names(&vty, span)?;
                    for name in names {
                        let piece_ty = self
                            .named_field_ty(b, &vty, &name, span)
                            .unwrap_or(Type::Never);
                        let piece = b.produce(
                            &piece_ty,
                            MirOp::LoadNamedField { obj: v, name: name.clone() },
                            span,
                        );
                        fields.retain(|(n, _)| n != &name);
                        fields.push((name, piece));
                    }
                    b.consume_temp(v);
                    b.emit(MirStmtKind::Release(v), span);
                }
                ObjectProperty::Method { .. } => unreachable!(),
            }
        }
        Ok(fields)
    }

    fn shape_field_names(&self, ty: &Type, span: Span) -> LResult<Vec<String>> {
        match ty {
            Type::Object(fields) => Ok(fields.iter().map(|(n, _)| n.clone()).collect()),
            Type::Named(class, _) if self.class_by_name.contains_key(class) => {
                let mut names = Vec::new();
                let mut current = self.class_ast.get(class.as_str()).copied();
                let mut chain = Vec::new();
                for _ in 0..64 {
                    let Some(d) = current.take() else { break };
                    chain.push(d);
                    current = match &d.extends {
                        Some(e) => match self.resolve_type(e) {
                            Type::Named(parent, _) => self.class_ast.get(parent.as_str()).copied(),
                            _ => None,
                        },
                        None => None,
                    };
                }
                for d in chain.iter().rev() {
                    for member in &d.members {
                        if let ClassMember::Field { name, is_static: false, .. } = member {
                            names.push(name.name.clone());
                        }
                    }
                }
                Ok(names)
            }
            Type::Named(iface, _) => {
                let decl = self.interfaces.iter().find(|i| i.name.name == *iface);
                match decl {
                    Some(decl) => Ok(decl
                        .members
                        .iter()
                        .filter_map(|m| match m {
                            InterfaceMember::Field { name, .. } => Some(name.clone()),
                            _ => None,
                        })
                        .collect()),
                    None => Err(MirError::unsupported(span, "spread of this value")),
                }
            }
            _ => Err(MirError::unsupported(span, "spread of this value")),
        }
    }

    fn gen_closure_value(
        &mut self,
        b: &mut BodyB<'a>,
        f: &'a Function,
        e: &'a Expr,
    ) -> LResult<(LocalId, Type)> {
        let span = e.span;
        if !f.type_params.is_empty() {
            return Err(MirError::unsupported(span, "generic function values"));
        }
        // Captures: free variables that resolve to locals (cells).
        let captures = self.captures_for(b, f);
        let mut capture_locals = Vec::new();
        for (name, _) in &captures {
            let local = b.lookup_var(name).expect("capture resolves to a local");
            capture_locals.push(local);
        }
        // Signature: the declared/inferred one, or the contextual
        // function type the checker recorded.
        let subst = b.subst();
        let sig = self.fn_signature(f, &subst);
        let (param_tys, ret_ty) = match &sig {
            Ok((_, tys, _, ret)) => (tys.clone(), ret.clone()),
            Err(err) => {
                if let Type::Function(params, ret) = self.expr_ty(e) {
                    // The checker's function type carries the
                    // caller-visible return (a Promise for async);
                    // the body returns the unwrapped value.
                    let body_ret = if f.is_async {
                        match &*ret {
                            Type::Named(n, a) if n == "Promise" && a.len() == 1 => a[0].clone(),
                            other => other.clone(),
                        }
                    } else {
                        (*ret).clone()
                    };
                    (params, body_ret)
                } else {
                    return Err(err.clone());
                }
            }
        };
        let fn_ty = Type::Function(
            param_tys.clone(),
            Box::new(if f.is_async {
                Type::Named("Promise".to_string(), vec![ret_ty.clone()])
            } else {
                ret_ty.clone()
            }),
        );
        // Register the closure as its own declaration + body.
        let decl_idx = self.fn_decls.len();
        let body_id = self.new_body_placeholder();
        let params: Vec<MirParam> = f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| MirParam {
                bind_name: param_bind_name(i, &p.pattern),
                pattern: p.pattern.clone(),
                ty: p.ty.clone(),
                default: None,
                optional: p.optional,
                rest: p.rest,
                span: p.span,
            })
            .collect();
        self.fn_decls.push(MirFnDecl {
            span: f.span,
            name: f.name.as_ref().map(|n| n.name.clone()),
            type_params: Vec::new(),
            params,
            return_type: f.return_type.clone(),
            is_async: f.is_async,
            is_native: f.is_native,
            body: Some(body_id),
            is_method: false,
            is_static: false,
            class: None,
        });
        self.decl_by_span.insert(f.span.start, decl_idx);
        let mut tp = b.type_params.clone();
        for t in &f.type_params {
            if !tp.contains(&t.name) {
                tp.push(t.name.clone());
            }
        }
        self.build_fn_body(
            body_id,
            FnBodySpec {
                f,
                decl: Some(decl_idx),
                name: "<anonymous>".to_string(),
                prefix: BodyPrefix::Env,
                this_ty: None,
                captures: captures.clone(),
                class_ctx: b.class_ctx.clone(),
                type_params: tp,
                fn_scopes: b.fn_scopes.clone(),
                sig_override: if sig.is_err() {
                    Some((param_tys.clone(), ret_ty.clone()))
                } else {
                    None
                },
            },
        )?;
        let v = b.produce(&fn_ty, MirOp::MakeClosure { body: body_id, captures: capture_locals }, span);
        Ok((v, fn_ty))
    }

    /// The captures of a closure: free variables resolving to local
    /// variables, with their types (mirrors codegen's
    /// `captures_for`).
    fn captures_for(&self, b: &BodyB<'a>, f: &Function) -> Vec<(String, Type)> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for name in free_vars_of(f, false) {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(local) = b.lookup_var(&name) {
                out.push((name, b.local_ty(local)));
            }
        }
        out
    }
}

/// The name of an object literal key (identifier or string literal).
fn object_key_name(key: &ObjectKey, span: Span) -> LResult<String> {
    match key {
        ObjectKey::Identifier(value, _) => Ok(value.clone()),
        ObjectKey::String(value, _) => Ok(value.clone()),
        ObjectKey::Number(value, _) => Ok(value.clone()),
        ObjectKey::Computed(_) => {
            Err(MirError::msg(span, "computed keys in object literals are not supported"))
        }
    }
}

// ======================================================================
// Constructor init bodies, field initializers, the driver
// ======================================================================

fn is_super_call_stmt(stmt: &Stmt) -> Option<&Vec<CallArgument>> {
    if let StmtKind::Expression(e) = &stmt.kind {
        if let ExprKind::Call { callee, arguments, .. } = &e.kind {
            if matches!(callee.kind, ExprKind::Super) {
                return Some(arguments);
            }
        }
    }
    None
}

impl<'a> Lowerer<'a> {
    /// The constructor signature of a class: its own declared
    /// constructor, or the inherited one, or empty (mirrors
    /// codegen's `compute_ctor_sig`).
    fn ctor_sig(
        &self,
        class_name: &str,
        subst: &HashMap<String, Type>,
    ) -> LResult<(Vec<String>, Vec<Type>, Option<usize>, Option<&'a Function>)> {
        let decl = self.class_ast[class_name];
        for member in &decl.members {
            if let ClassMember::Method { function, is_static: false } = member {
                if function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor") {
                    let (names, tys, rest, _) = self.fn_signature(function, subst)?;
                    return Ok((names, tys, rest, Some(function)));
                }
            }
        }
        if let Some(extends) = &decl.extends {
            if let Type::Named(parent, parent_args) = self.resolve_type_subst(extends, subst) {
                if self.class_ast.contains_key(parent.as_str()) {
                    let parent_subst: HashMap<String, Type> = self.classes
                        [self.class_by_name[parent.as_str()]]
                        .type_params
                        .iter()
                        .cloned()
                        .zip(parent_args.iter().cloned())
                        .collect();
                    return self.ctor_sig(&parent, &parent_subst);
                }
            }
        }
        Ok((Vec::new(), Vec::new(), None, None))
    }

    /// Build the field/static initializer bodies of one class.
    fn build_field_inits(&mut self, class_idx: usize) -> LResult<()> {
        let class = self.classes[class_idx].clone();
        let decl = self.class_ast[class.name.as_str()];
        let subst: HashMap<String, Type> = class
            .type_params
            .iter()
            .map(|n| (n.clone(), Type::TypeVar(n.clone())))
            .collect();
        let (param_names, param_tys, _, _) = self.ctor_sig(&class.name, &subst)?;
        let seed_vars: Vec<(String, Type)> =
            param_names.iter().cloned().zip(param_tys.iter().cloned()).collect();
        for (mi, member) in class.members.iter().enumerate() {
            let MirMember::Field { init: Some(body_id), is_static, name, .. } = member else {
                continue;
            };
            let body_id = *body_id;
            if self.bodies[body_id].is_some() {
                continue;
            }
            let ast_member = &decl.members[mi];
            let ClassMember::Field { init: Some(init_expr), .. } = ast_member else {
                continue;
            };
            let id = self.build_expr_body(ExprBodySpec {
                body_id: Some(body_id),
                expr: init_expr,
                name: format!("{}.{} init", class.name, name),
                fn_scopes: vec![self.program_fns.clone()],
                vars: if *is_static { Vec::new() } else { seed_vars.clone() },
                this_ty: if *is_static {
                    None
                } else {
                    Some(Type::Named(
                        class.name.clone(),
                        class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
                    ))
                },
                type_params: class.type_params.clone(),
                class_ctx: Some((
                    class.name.clone(),
                    class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
                )),
            })?;
            debug_assert_eq!(id, body_id);
        }
        Ok(())
    }

    /// Build the constructor init body of one class (parent init,
    /// field initializers, constructor body), mirroring codegen's
    /// `gen_ctor_init`.
    fn build_ctor_init(&mut self, class_idx: usize) -> LResult<()> {
        let class = self.classes[class_idx].clone();
        let decl = self.class_ast[class.name.as_str()];
        let subst: HashMap<String, Type> = class
            .type_params
            .iter()
            .map(|n| (n.clone(), Type::TypeVar(n.clone())))
            .collect();
        let (param_names, param_tys, _rest, ctor_f) = self.ctor_sig(&class.name, &subst)?;
        // The body id: the declared constructor's body when there is
        // one, otherwise a fresh body registered as the class's init.
        let ctor_decl = decl.members.iter().find_map(|m| match m {
            ClassMember::Method { function, is_static: false }
                if function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor") =>
            {
                self.decl_for_fn(function)
            }
            _ => None,
        });
        let body_id = match ctor_decl {
            Some(d) => self.fn_decls[d].body.expect("constructor without a body"),
            None => self.new_body_placeholder(),
        };
        if self.bodies[body_id].is_some() {
            self.classes[class_idx].ctor_init = Some(body_id);
            return Ok(());
        }
        let this_ty = Type::Named(
            class.name.clone(),
            class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
        );
        let mut b = BodyB::new(format!("new {}", class.name), decl.span);
        b.ret_ty = Type::Void;
        b.type_params = class.type_params.clone();
        b.class_ctx = Some((
            class.name.clone(),
            class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
        ));
        b.prefix = BodyPrefix::This;
        b.decl = ctor_decl;
        b.boxed = ctor_f.map(|f| compute_boxed(f, true)).unwrap_or_default();
        b.fn_scopes = vec![self.program_fns.clone()];
        b.push_scope();
        let this_kind = b.var_kind("this");
        let this_local = b.new_local(Some("this".to_string()), this_ty.clone(), this_kind);
        b.this_local = Some(this_local);
        b.scopes.last_mut().unwrap().insert("this".to_string(), this_local);
        b.param_count = param_names.len();
        let mut param_locals = Vec::new();
        for (i, name) in param_names.iter().enumerate() {
            let kind = b.var_kind(name);
            let id = b.new_local(Some(name.clone()), param_tys[i].clone(), kind);
            param_locals.push(id);
            b.scopes.last_mut().unwrap().insert(name.clone(), id);
        }
        if let Some(f) = ctor_f {
            for (i, param) in f.params.iter().enumerate() {
                if matches!(param.pattern, Pattern::Identifier(_)) {
                    continue;
                }
                let src = b.produce(&param_tys[i].clone(), MirOp::Copy(param_locals[i]), param.span);
                self.bind_pattern(&mut b, &param.pattern, src, param.span)?;
            }
        }
        // 1. Parent constructor init.
        let mut body_stmts: &[Stmt] = ctor_f.map(|f| f.body.as_slice()).unwrap_or(&[]);
        if let Some(extends) = &decl.extends {
            if let Type::Named(parent, _) = self.resolve_type_subst(extends, &subst) {
                if self.class_ast.contains_key(parent.as_str()) {
                    let super_args = ctor_f.and_then(|f| {
                        f.body.first().and_then(|s| is_super_call_stmt(s).map(|a| (a, s.span)))
                    });
                    match super_args {
                        Some((args, _)) => {
                            let args = self.eval_call_args(&mut b, args)?;
                            b.emit(
                                MirStmtKind::Op(MirOp::SuperCtor { args, forward: false }),
                                decl.span,
                            );
                            body_stmts = &ctor_f.unwrap().body[1..];
                        }
                        None => {
                            if ctor_f.is_none() {
                                // Forward our own parameters directly.
                                let mut args = Vec::new();
                                for (i, local) in param_locals.iter().enumerate() {
                                    let v = b.produce(
                                        &param_tys[i],
                                        MirOp::Copy(*local),
                                        decl.span,
                                    );
                                    b.consume_temp(v);
                                    args.push(MirCallArg::Value(v));
                                }
                                b.emit(
                                    MirStmtKind::Op(MirOp::SuperCtor { args, forward: true }),
                                    decl.span,
                                );
                            } else {
                                b.emit(
                                    MirStmtKind::Op(MirOp::SuperCtor {
                                        args: Vec::new(),
                                        forward: false,
                                    }),
                                    decl.span,
                                );
                            }
                        }
                    }
                }
            }
        }
        // 2. Field initializers, in declaration order. The `this`
        // load's own reference is released immediately (the leak
        // fix): the object stays alive on the allocation's
        // reference.
        let this_val = b.produce(&this_ty, MirOp::Copy(this_local), decl.span);
        b.consume_temp(this_val);
        b.emit(MirStmtKind::Release(this_val), decl.span);
        for member in &class.members {
            if let MirMember::Field { name, init: Some(init_body), is_static: false, .. } = member {
                let mark = b.temps.len();
                let value_ty = self.bodies[*init_body]
                    .as_ref()
                    .and_then(|body| body.result_ty.clone())
                    .unwrap_or(Type::Never);
                let value = b.produce(&value_ty, MirOp::Splice { body: *init_body }, decl.span);
                b.emit(
                    MirStmtKind::Op(MirOp::StoreNamedField {
                        obj: this_val,
                        name: name.clone(),
                        value,
                    }),
                    decl.span,
                );
                b.consume_temp(value);
                b.release_temps_from(mark, decl.span);
            }
        }
        // 3. Constructor body.
        if ctor_f.is_some() {
            self.block(&mut b, body_stmts)?;
        }
        if !b.dead {
            b.release_scopes_from(0, decl.span);
            b.set_term(MirTermKind::Return(None), decl.span);
        }
        self.bodies[body_id] = Some(b.finish());
        self.classes[class_idx].ctor_init = Some(body_id);
        Ok(())
    }
}

impl<'a> Lowerer<'a> {
    /// The main body: static initializers first, then the top-level
    /// statements in order (mirrors codegen's `generate`).
    fn build_main(&mut self) -> LResult<()> {
        let program = self.program;
        let mut b = BodyB::new("main".to_string(), program.span);
        b.ret_ty = Type::Int32;
        b.boxed = compute_boxed_stmts(&program.body);
        b.fn_scopes = vec![self.program_fns.clone()];
        b.push_scope();
        // Static field initializers, in class declaration order
        // (top-level classes, non-generic only).
        for stmt in &program.body {
            if let StmtKind::ClassDeclaration(decl) = &stmt.kind {
                if !decl.type_params.is_empty() {
                    continue;
                }
                let class_idx = self.class_by_name[decl.name.name.as_str()];
                let class = self.classes[class_idx].clone();
                for member in &class.members {
                    if let MirMember::Field { name, init: Some(init_body), is_static: true, .. } =
                        member
                    {
                        let value_ty = self.bodies[*init_body]
                            .as_ref()
                            .and_then(|body| body.result_ty.clone())
                            .unwrap_or(Type::Never);
                        b.begin_temp_frame();
                        let value =
                            b.produce(&value_ty, MirOp::Splice { body: *init_body }, stmt.span);
                        b.consume_temp(value);
                        b.emit(
                            MirStmtKind::StoreStatic {
                                class: class.name.clone(),
                                type_args: Vec::new(),
                                field: name.clone(),
                                src: value,
                            },
                            stmt.span,
                        );
                        b.end_temp_frame(stmt.span);
                    }
                }
            }
        }
        // Top-level statements.
        for stmt in &program.body {
            if b.dead {
                break;
            }
            match &stmt.kind {
                StmtKind::FunctionDeclaration(f) => {
                    if f.type_params.is_empty() && !f.is_native {
                        if let Some(decl_idx) = self.decl_for_fn(f) {
                            b.emit(MirStmtKind::Op(MirOp::GenFnBody { decl: decl_idx }), stmt.span);
                        }
                    }
                }
                StmtKind::ClassDeclaration(decl) => {
                    if decl.type_params.is_empty() {
                        b.emit(
                            MirStmtKind::Op(MirOp::GenClassBodies {
                                class: decl.name.name.clone(),
                            }),
                            stmt.span,
                        );
                    }
                }
                StmtKind::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        match &declarator.pattern {
                            Pattern::Identifier(ident) => {
                                if let Some(init) = &declarator.init {
                                    b.begin_temp_frame();
                                    let (value, _) = self.expr(&mut b, init)?;
                                    let gty = self
                                        .globals
                                        .iter()
                                        .find(|g| g.name == ident.name)
                                        .map(|g| g.ty.clone())
                                        .unwrap_or(Type::Never);
                                    let value = self.convert(&mut b, value, &gty, declarator.span);
                                    b.consume_temp(value);
                                    b.emit(
                                        MirStmtKind::StoreGlobal {
                                            name: ident.name.clone(),
                                            src: value,
                                        },
                                        declarator.span,
                                    );
                                    if b.dead {
                                        b.close_temp_frame_noemit();
                                    } else {
                                        b.end_temp_frame(declarator.span);
                                    }
                                }
                            }
                            _ => {
                                b.begin_temp_frame();
                                let r = self.gen_var_declarator(&mut b, decl, declarator);
                                if b.dead {
                                    b.close_temp_frame_noemit();
                                } else {
                                    b.end_temp_frame(declarator.span);
                                }
                                r?;
                            }
                        }
                    }
                }
                StmtKind::InterfaceDeclaration(_) | StmtKind::TypeAliasDeclaration(_) => {}
                _ => {
                    self.stmt(&mut b, stmt)?;
                }
            }
        }
        if !b.dead {
            b.set_term(MirTermKind::Return(None), program.span);
        }
        let body = b.finish();
        self.bodies[self.main_placeholder] = Some(body);
        Ok(())
    }
}

/// Lower a checked program to MIR. The entry point of this crate.
pub fn lower_program(
    program: &Program,
    check: &CheckOutput,
) -> Result<MirProgram, Vec<MirError>> {
    let mut program = lower_program_raw(program, check)?;
    // Phase 8: mark task-shared globals/statics, then rewrite every
    // async body into its resumable (split-at-await) form.
    crate::async_lower::mark_shared(&mut program);
    crate::async_lower::transform_program(&mut program).map_err(|e| vec![e])?;
    // Phase 10: retain/release elision over the finished MIR.
    crate::rc_opt::optimize_program(&mut program);
    Ok(program)
}

/// The lowering proper, without the program-wide passes
/// (`async_lower`, `rc_opt`) that `lower_program` applies on top.
/// Exposed for the Phase 11 self-host differential harness, whose
/// Rust-side dump tool prints the raw lowerer output so it can be
/// compared byte-for-byte with the ErisScript port of the lowerer
/// (the passes are ported as their own sub-stages). Harness tooling
/// only; production callers use `lower_program`.
pub fn lower_program_raw(
    program: &Program,
    check: &CheckOutput,
) -> Result<MirProgram, Vec<MirError>> {
    let mut l = Lowerer::new(program, check);
    l.transcribe();
    // Globals: top-level identifier-pattern variables.
    let empty_subst: HashMap<String, Type> = HashMap::new();
    for stmt in &program.body {
        if let StmtKind::VariableDeclaration(decl) = &stmt.kind {
            for declarator in &decl.declarations {
                if let Pattern::Identifier(ident) = &declarator.pattern {
                    let ty = l
                        .declared_var_type(&empty_subst, declarator)
                        .map_err(|e| vec![e])?;
                    l.globals.push(MirGlobal {
                        name: ident.name.clone(),
                        ty,
                        span: declarator.span,
                        shared: false,
                    });
                }
            }
        }
    }
    // Field initializers, then constructor init bodies, per class.
    // Value types have no constructors (Phase 9), so no ctor init
    // body is built for them; their field initializers are spliced
    // into object literals instead.
    for class_idx in 0..l.classes.len() {
        l.build_field_inits(class_idx).map_err(|e| vec![e])?;
        if !l.classes[class_idx].is_value {
            l.build_ctor_init(class_idx).map_err(|e| vec![e])?;
        }
    }
    // Function and method bodies.
    for decl_idx in 0..l.fn_decls.len() {
        let decl = l.fn_decls[decl_idx].clone();
        let Some(body_id) = decl.body else { continue };
        if l.bodies[body_id].is_some() {
            continue;
        }
        let f = l.fn_by_span[&decl.span.start];
        if decl.is_method {
            let class_name = decl.class.clone().unwrap();
            let class = &l.classes[l.class_by_name[class_name.as_str()]];
            let mut tp: Vec<String> = class.type_params.clone();
            for t in &f.type_params {
                if !tp.contains(&t.name) {
                    tp.push(t.name.clone());
                }
            }
            // Phase 9: a value type's methods receive `this` as a
            // pointer to the value's storage (the value itself has
            // no identity to point at).
            let this_ty = if class.is_value {
                let fields = l
                    .value_types
                    .get(&class_name)
                    .cloned()
                    .unwrap_or_default();
                Type::Pointer(Box::new(Type::ValueStruct(class_name.clone(), fields)))
            } else {
                Type::Named(
                    class_name.clone(),
                    class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
                )
            };
            l.build_fn_body(
                body_id,
                FnBodySpec {
                    f,
                    decl: Some(decl_idx),
                    name: decl.name.clone().unwrap_or_default(),
                    prefix: if decl.is_static { BodyPrefix::None } else { BodyPrefix::This },
                    this_ty: Some(this_ty),
                    captures: Vec::new(),
                    class_ctx: Some((
                        class_name,
                        class.type_params.iter().map(|n| Type::TypeVar(n.clone())).collect(),
                    )),
                    type_params: tp,
                    fn_scopes: vec![l.program_fns.clone()],
                    sig_override: None,
                },
            )
            .map_err(|e| vec![e])?;
        } else {
            let tp: Vec<String> = f.type_params.iter().map(|t| t.name.clone()).collect();
            l.build_fn_body(
                body_id,
                FnBodySpec {
                    f,
                    decl: Some(decl_idx),
                    name: decl.name.clone().unwrap_or_default(),
                    prefix: BodyPrefix::None,
                    this_ty: None,
                    captures: Vec::new(),
                    class_ctx: None,
                    type_params: tp,
                    fn_scopes: vec![l.program_fns.clone()],
                    sig_override: None,
                },
            )
            .map_err(|e| vec![e])?;
        }
    }
    l.build_main().map_err(|e| vec![e])?;
    // Assemble.
    let bodies: Vec<MirBody> = l
        .bodies
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            b.unwrap_or_else(|| MirBody {
                span: zero_span(),
                name: format!("<unbuilt {i}>"),
                locals: Vec::new(),
                blocks: Vec::new(),
                prefix: BodyPrefix::None,
                this_local: None,
                capture_count: 0,
                param_count: 0,
                result_ty: None,
                decl: None,
                ret_ty: Type::Void,
                is_async: false,
                block_landing: Vec::new(),
                frame_locals: Vec::new(),
                async_states: Vec::new(),
            })
        })
        .collect();
    let body_by_span: HashMap<usize, BodyId> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (b.span.start, i))
        .collect();
    let program = MirProgram {
        span: program.span,
        bodies,
        body_by_span,
        fn_decls: l.fn_decls,
        fn_decl_by_span: l.decl_by_span,
        classes: l.classes,
        class_by_name: l.class_by_name,
        interfaces: l.interfaces,
        aliases: l.aliases,
        main: l.main_placeholder,
        globals: l.globals,
        shared_statics: Vec::new(),
        c_functions: l.c_functions.clone(),
        value_types: l.value_types.clone(),
    };
    Ok(program)
}
