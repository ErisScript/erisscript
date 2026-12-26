//! Canonical AST dump for the Phase 11 Stage 2 differential harness.
//!
//! Usage: `astdump <file> <display-name>`
//!
//! Parses `<file>` with the Rust parser and prints a canonical
//! S-expression dump of the `Program` AST (every node annotated with
//! its span as `@start:end:line:col`), or, when parsing fails, an
//! `ERRORS <n>` line followed by one line per error in the same
//! format the lexer's `lexdump` example uses (code, span, args,
//! stored message, localized en/ja message and help per the CLI's
//! fallback rules, stored note, and the rich rendering in both
//! languages, all canonically escaped). The ErisScript port's
//! harness driver (`selfhost/astdump_main.ers`) prints the identical
//! format; the harness diffs the two byte-for-byte.
//!
//! This is harness tooling only: it adds no behavior to the parser.

use eris_lexer::diag;
use eris_lexer::Span;
use eris_parser::{
    ArrayElement, ArrowBody, AssignmentOperator, BinaryOperator, CallArgument, CatchClause,
    ClassDecl, ClassMember, Expr, ExprKind, ForEachHead, ForEachKind, ForInit, Function,
    Ident, InterfaceDecl, InterfaceMember, Literal, LogicalOperator, MemberProperty, ObjectKey,
    ObjectProperty, ObjectTypeMember, Param, ParseError, Pattern, PatternElem, PatternProp,
    Program, Stmt, StmtKind, SwitchCase, TypeAlias, TypeExpr, TypeExprKind, UnaryOperator,
    UpdateOperator, VariableDeclaration, VariableKind,
};

/// Canonical escaping: backslash, \n, \r, \t are escaped; other
/// control characters (below U+0020, and U+007F) become `\u{hex}`
/// with lowercase hex and no leading zeros; everything else is
/// emitted raw. (Same rule as the lexer's lexdump example.)
fn esc(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn q(s: &str) -> String {
    format!("\"{}\"", esc(s))
}

fn sp(span: Span) -> String {
    format!("@{}:{}:{}:{}", span.start, span.end, span.line, span.col)
}

fn b(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

fn ident(id: &Ident) -> String {
    format!("(id {} {})", sp(id.span), q(&id.name))
}

fn opt_ident(id: &Option<Ident>) -> String {
    match id {
        Some(id) => ident(id),
        None => "-".to_string(),
    }
}

fn literal(lit: &Literal) -> String {
    match lit {
        Literal::Int(text) => format!("(int {})", q(text)),
        Literal::Float(text) => format!("(float {})", q(text)),
        Literal::String(text) => format!("(string {})", q(text)),
        Literal::Bool(v) => format!("(bool {})", b(*v)),
        Literal::Null => "(null)".to_string(),
    }
}

fn unary_op(op: UnaryOperator) -> &'static str {
    match op {
        UnaryOperator::Negate => "Negate",
        UnaryOperator::Positive => "Positive",
        UnaryOperator::Not => "Not",
        UnaryOperator::BitNot => "BitNot",
        UnaryOperator::TypeOf => "TypeOf",
        UnaryOperator::Void => "Void",
        UnaryOperator::Delete => "Delete",
        UnaryOperator::Await => "Await",
    }
}

fn update_op(op: UpdateOperator) -> &'static str {
    match op {
        UpdateOperator::Increment => "Increment",
        UpdateOperator::Decrement => "Decrement",
    }
}

fn binary_op(op: BinaryOperator) -> &'static str {
    match op {
        BinaryOperator::Add => "Add",
        BinaryOperator::Subtract => "Subtract",
        BinaryOperator::Multiply => "Multiply",
        BinaryOperator::Divide => "Divide",
        BinaryOperator::Remainder => "Remainder",
        BinaryOperator::Exponent => "Exponent",
        BinaryOperator::StrictEqual => "StrictEqual",
        BinaryOperator::StrictNotEqual => "StrictNotEqual",
        BinaryOperator::LessThan => "LessThan",
        BinaryOperator::LessThanOrEqual => "LessThanOrEqual",
        BinaryOperator::GreaterThan => "GreaterThan",
        BinaryOperator::GreaterThanOrEqual => "GreaterThanOrEqual",
        BinaryOperator::BitAnd => "BitAnd",
        BinaryOperator::BitOr => "BitOr",
        BinaryOperator::BitXor => "BitXor",
        BinaryOperator::ShiftLeft => "ShiftLeft",
        BinaryOperator::ShiftRight => "ShiftRight",
        BinaryOperator::UnsignedShiftRight => "UnsignedShiftRight",
        BinaryOperator::InstanceOf => "InstanceOf",
        BinaryOperator::In => "In",
    }
}

fn logical_op(op: LogicalOperator) -> &'static str {
    match op {
        LogicalOperator::And => "And",
        LogicalOperator::Or => "Or",
        LogicalOperator::NullishCoalescing => "NullishCoalescing",
    }
}

fn assign_op(op: AssignmentOperator) -> &'static str {
    match op {
        AssignmentOperator::Assign => "Assign",
        AssignmentOperator::AddAssign => "AddAssign",
        AssignmentOperator::SubtractAssign => "SubtractAssign",
        AssignmentOperator::MultiplyAssign => "MultiplyAssign",
        AssignmentOperator::DivideAssign => "DivideAssign",
        AssignmentOperator::RemainderAssign => "RemainderAssign",
        AssignmentOperator::ExponentAssign => "ExponentAssign",
        AssignmentOperator::BitAndAssign => "BitAndAssign",
        AssignmentOperator::BitOrAssign => "BitOrAssign",
        AssignmentOperator::BitXorAssign => "BitXorAssign",
        AssignmentOperator::ShiftLeftAssign => "ShiftLeftAssign",
        AssignmentOperator::ShiftRightAssign => "ShiftRightAssign",
        AssignmentOperator::UnsignedShiftRightAssign => "UnsignedShiftRightAssign",
        AssignmentOperator::LogicalAndAssign => "LogicalAndAssign",
        AssignmentOperator::LogicalOrAssign => "LogicalOrAssign",
        AssignmentOperator::NullishAssign => "NullishAssign",
    }
}

fn var_kind(kind: VariableKind) -> &'static str {
    match kind {
        VariableKind::Let => "let",
        VariableKind::Const => "const",
    }
}

fn pattern(pat: &Pattern) -> String {
    match pat {
        Pattern::Identifier(id) => format!("(pat-id {})", ident(id)),
        Pattern::Array(elements) => {
            let mut out = "(pat-array".to_string();
            for element in elements {
                out.push(' ');
                out.push_str(&pattern_elem(element));
            }
            out.push(')');
            out
        }
        Pattern::Object(properties) => {
            let mut out = "(pat-object".to_string();
            for property in properties {
                out.push(' ');
                out.push_str(&pattern_prop(property));
            }
            out.push(')');
            out
        }
    }
}

fn pattern_elem(element: &PatternElem) -> String {
    match element {
        PatternElem::Pattern { pattern: inner, default } => {
            format!("(elem {} {})", pattern(inner), opt_expr(default))
        }
        PatternElem::Rest(inner) => format!("(rest {})", pattern(inner)),
        PatternElem::Hole => "hole".to_string(),
    }
}

fn pattern_prop(property: &PatternProp) -> String {
    match property {
        PatternProp::Field { key, key_span, pattern: inner, default } => format!(
            "(prop {} {} {} {})",
            sp(*key_span),
            q(key),
            pattern(inner),
            opt_expr(default)
        ),
        PatternProp::Rest(id) => format!("(prest {})", ident(id)),
    }
}

fn opt_expr(expr: &Option<Expr>) -> String {
    match expr {
        Some(expr) => expr_dump(expr),
        None => "-".to_string(),
    }
}

fn opt_type(ty: &Option<TypeExpr>) -> String {
    match ty {
        Some(ty) => type_dump(ty),
        None => "-".to_string(),
    }
}

fn opt_stmt(stmt: &Option<Box<Stmt>>) -> String {
    match stmt {
        Some(stmt) => stmt_dump(stmt),
        None => "-".to_string(),
    }
}

fn param(param: &Param) -> String {
    format!(
        "(param {} {} {} {} opt={} rest={})",
        sp(param.span),
        pattern(&param.pattern),
        opt_type(&param.ty),
        opt_expr(&param.default),
        b(param.optional),
        b(param.rest)
    )
}

fn params(params: &[Param]) -> String {
    let mut out = "(params".to_string();
    for p in params {
        out.push(' ');
        out.push_str(&param(p));
    }
    out.push(')');
    out
}

fn type_params(params: &[Ident]) -> String {
    let mut out = "(tps".to_string();
    for param in params {
        out.push(' ');
        out.push_str(&ident(param));
    }
    out.push(')');
    out
}

fn stmts(body: &[Stmt]) -> String {
    let mut out = String::new();
    for stmt in body {
        out.push(' ');
        out.push_str(&stmt_dump(stmt));
    }
    out
}

fn function(func: &Function) -> String {
    format!(
        "(func {} {} {} {} {} async={} native={} (body{}))",
        sp(func.span),
        opt_ident(&func.name),
        type_params(&func.type_params),
        params(&func.params),
        opt_type(&func.return_type),
        b(func.is_async),
        b(func.is_native),
        stmts(&func.body)
    )
}

fn var_decl(decl: &VariableDeclaration) -> String {
    let mut out = format!("(vardecl {} {}", sp(decl.span), var_kind(decl.kind));
    for declarator in &decl.declarations {
        out.push_str(&format!(
            " (decl {} {} {} {})",
            sp(declarator.span),
            pattern(&declarator.pattern),
            opt_type(&declarator.ty),
            opt_expr(&declarator.init)
        ));
    }
    out.push(')');
    out
}

fn stmt_dump(stmt: &Stmt) -> String {
    let body = match &stmt.kind {
        StmtKind::Empty => "empty".to_string(),
        StmtKind::Block(body) => format!("(block{})", stmts(body)),
        StmtKind::Expression(expr) => format!("(expr {})", expr_dump(expr)),
        StmtKind::VariableDeclaration(decl) => format!("(var {})", var_decl(decl)),
        StmtKind::FunctionDeclaration(func) => format!("(funcdecl {})", function(func)),
        StmtKind::Return(value) => format!("(return {})", opt_expr(value)),
        StmtKind::If { condition, consequent, alternate } => format!(
            "(if {} {} {})",
            expr_dump(condition),
            stmt_dump(consequent),
            opt_stmt(alternate)
        ),
        StmtKind::While { condition, body } => {
            format!("(while {} {})", expr_dump(condition), stmt_dump(body))
        }
        StmtKind::DoWhile { body, condition } => {
            format!("(dowhile {} {})", stmt_dump(body), expr_dump(condition))
        }
        StmtKind::For { init, condition, update, body } => {
            let init = match init {
                Some(init) => match &**init {
                    ForInit::VariableDeclaration(decl) => {
                        format!("(init-var {})", var_decl(decl))
                    }
                    ForInit::Expression(expr) => format!("(init-expr {})", expr_dump(expr)),
                },
                None => "-".to_string(),
            };
            format!(
                "(for {} {} {} {})",
                init,
                opt_expr(condition),
                opt_expr(update),
                stmt_dump(body)
            )
        }
        StmtKind::ForEach { kind, head, iterable, body } => {
            let kind = match kind {
                ForEachKind::In => "in",
                ForEachKind::Of => "of",
            };
            let head = match head {
                ForEachHead::Declaration { kind, pattern: pat, ty } => format!(
                    "(head-decl {} {} {})",
                    var_kind(*kind),
                    pattern(pat),
                    opt_type(ty)
                ),
                ForEachHead::Expression(expr) => format!("(head-expr {})", expr_dump(expr)),
            };
            format!("(foreach {} {} {} {})", kind, head, expr_dump(iterable), stmt_dump(body))
        }
        StmtKind::Break(label) => format!("(break {})", opt_ident(label)),
        StmtKind::Continue(label) => format!("(continue {})", opt_ident(label)),
        StmtKind::Throw(value) => format!("(throw {})", expr_dump(value)),
        StmtKind::Try { block, handler, finalizer } => {
            let handler = match handler {
                Some(handler) => catch_dump(handler),
                None => "-".to_string(),
            };
            let finalizer = match finalizer {
                Some(body) => format!("(finally{})", stmts(body)),
                None => "-".to_string(),
            };
            format!("(try (block{}) {} {})", stmts(block), handler, finalizer)
        }
        StmtKind::ClassDeclaration(class) => format!("(class {})", class_dump(class)),
        StmtKind::InterfaceDeclaration(iface) => format!("(iface {})", interface_dump(iface)),
        StmtKind::TypeAliasDeclaration(alias) => format!("(alias {})", alias_dump(alias)),
        StmtKind::Unsafe(body) => format!("(unsafe{})", stmts(body)),
        StmtKind::Switch { discriminant, cases } => {
            let mut out = format!("(switch {}", expr_dump(discriminant));
            for case in cases {
                out.push(' ');
                out.push_str(&case_dump(case));
            }
            out.push(')');
            out
        }
    };
    format!("(stmt {} {})", sp(stmt.span), body)
}

fn catch_dump(clause: &CatchClause) -> String {
    let param = match &clause.param {
        Some(pat) => pattern(pat),
        None => "-".to_string(),
    };
    format!("(catch {} {} (body{}))", sp(clause.span), param, stmts(&clause.body))
}

fn case_dump(case: &SwitchCase) -> String {
    format!("(case {} {}{})", sp(case.span), opt_expr(&case.test), stmts(&case.body))
}

fn class_dump(class: &ClassDecl) -> String {
    let mut members = "(members".to_string();
    for member in &class.members {
        members.push(' ');
        members.push_str(&class_member(member));
    }
    members.push(')');
    let mut impls = "(impls".to_string();
    for ty in &class.implements {
        impls.push(' ');
        impls.push_str(&type_dump(ty));
    }
    impls.push(')');
    format!(
        "(classdecl {} {} {} {} {} {} value={})",
        sp(class.span),
        ident(&class.name),
        type_params(&class.type_params),
        opt_type(&class.extends),
        impls,
        members,
        b(class.is_value)
    )
}

fn class_member(member: &ClassMember) -> String {
    match member {
        ClassMember::Field { name, ty, init, optional, is_static, span } => format!(
            "(field {} {} {} {} opt={} static={})",
            sp(*span),
            ident(name),
            opt_type(ty),
            opt_expr(init),
            b(*optional),
            b(*is_static)
        ),
        ClassMember::Method { function: func, is_static } => {
            format!("(method {} static={})", function(func), b(*is_static))
        }
    }
}

fn interface_dump(iface: &InterfaceDecl) -> String {
    let mut extends = "(extends".to_string();
    for ty in &iface.extends {
        extends.push(' ');
        extends.push_str(&type_dump(ty));
    }
    extends.push(')');
    let mut members = "(members".to_string();
    for member in &iface.members {
        members.push(' ');
        members.push_str(&interface_member(member));
    }
    members.push(')');
    format!(
        "(interface {} {} {} {} {})",
        sp(iface.span),
        ident(&iface.name),
        type_params(&iface.type_params),
        extends,
        members
    )
}

fn interface_member(member: &InterfaceMember) -> String {
    match member {
        InterfaceMember::Field { name, ty, optional, span } => format!(
            "(ifield {} {} {} opt={})",
            sp(*span),
            q(name),
            type_dump(ty),
            b(*optional)
        ),
        InterfaceMember::Method { name, params: ps, return_type, span } => format!(
            "(imethod {} {} {} {})",
            sp(*span),
            ident(name),
            params(ps),
            opt_type(return_type)
        ),
    }
}

fn alias_dump(alias: &TypeAlias) -> String {
    format!(
        "(aliasdecl {} {} {} {})",
        sp(alias.span),
        ident(&alias.name),
        type_params(&alias.type_params),
        type_dump(&alias.target)
    )
}

fn call_arg(arg: &CallArgument) -> String {
    match arg {
        CallArgument::Expression(expr) => format!("(arg {})", expr_dump(expr)),
        CallArgument::Spread(expr) => format!("(argspread {})", expr_dump(expr)),
    }
}

fn call_args(args: &[CallArgument]) -> String {
    let mut out = "(args".to_string();
    for arg in args {
        out.push(' ');
        out.push_str(&call_arg(arg));
    }
    out.push(')');
    out
}

fn type_args(args: &[TypeExpr]) -> String {
    let mut out = "(targs".to_string();
    for arg in args {
        out.push(' ');
        out.push_str(&type_dump(arg));
    }
    out.push(')');
    out
}

fn object_key(key: &ObjectKey) -> String {
    match key {
        ObjectKey::Identifier(name, span) => format!("(key-id {} {})", sp(*span), q(name)),
        ObjectKey::String(value, span) => format!("(key-string {} {})", sp(*span), q(value)),
        ObjectKey::Number(value, span) => format!("(key-number {} {})", sp(*span), q(value)),
        ObjectKey::Computed(expr) => format!("(key-computed {})", expr_dump(expr)),
    }
}

fn expr_dump(expr: &Expr) -> String {
    let body = match &expr.kind {
        ExprKind::Literal(lit) => format!("(lit {})", literal(lit)),
        ExprKind::Identifier(id) => format!("(ident {})", ident(id)),
        ExprKind::This => "this".to_string(),
        ExprKind::Super => "super".to_string(),
        ExprKind::Array(elements) => {
            let mut out = "(array".to_string();
            for element in elements {
                out.push(' ');
                out.push_str(&match element {
                    ArrayElement::Expression(inner) => {
                        format!("(el {})", expr_dump(inner))
                    }
                    ArrayElement::Spread(inner) => {
                        format!("(spread {})", expr_dump(inner))
                    }
                });
            }
            out.push(')');
            out
        }
        ExprKind::Object(properties) => {
            let mut out = "(object".to_string();
            for property in properties {
                out.push(' ');
                out.push_str(&match property {
                    ObjectProperty::KeyValue { key, value } => {
                        format!("(kv {} {})", object_key(key), expr_dump(value))
                    }
                    ObjectProperty::Shorthand(id) => format!("(shorthand {})", ident(id)),
                    ObjectProperty::Spread(inner) => {
                        format!("(spread {})", expr_dump(inner))
                    }
                    ObjectProperty::Method { key, function: func } => {
                        format!("(method {} {})", object_key(key), function(func))
                    }
                });
            }
            out.push(')');
            out
        }
        ExprKind::Function(func) => format!("(funcexpr {})", function(func)),
        ExprKind::ArrowFunction { params: ps, return_type, body, is_async } => {
            let body = match body {
                ArrowBody::Expression(inner) => format!("(body-expr {})", expr_dump(inner)),
                ArrowBody::Block(stmts_body) => format!("(body-block{})", stmts(stmts_body)),
            };
            format!("(arrow {} {} async={} {})", params(ps), opt_type(return_type), b(*is_async), body)
        }
        ExprKind::Template { parts, expressions } => {
            let mut parts_out = "(parts".to_string();
            for part in parts {
                parts_out.push(' ');
                parts_out.push_str(&q(part));
            }
            parts_out.push(')');
            let mut exprs_out = "(exprs".to_string();
            for inner in expressions {
                exprs_out.push(' ');
                exprs_out.push_str(&expr_dump(inner));
            }
            exprs_out.push(')');
            format!("(template {} {})", parts_out, exprs_out)
        }
        ExprKind::Unary { operator, argument } => {
            format!("(unary {} {})", unary_op(*operator), expr_dump(argument))
        }
        ExprKind::AddressOf(inner) => format!("(addrof {})", expr_dump(inner)),
        ExprKind::Deref(inner) => format!("(deref {})", expr_dump(inner)),
        ExprKind::Update { operator, argument, prefix } => format!(
            "(update {} {} prefix={})",
            update_op(*operator),
            expr_dump(argument),
            b(*prefix)
        ),
        ExprKind::Binary { operator, left, right } => format!(
            "(binary {} {} {})",
            binary_op(*operator),
            expr_dump(left),
            expr_dump(right)
        ),
        ExprKind::Logical { operator, left, right } => format!(
            "(logical {} {} {})",
            logical_op(*operator),
            expr_dump(left),
            expr_dump(right)
        ),
        ExprKind::Assignment { operator, target, value } => format!(
            "(assign {} {} {})",
            assign_op(*operator),
            expr_dump(target),
            expr_dump(value)
        ),
        ExprKind::Conditional { condition, consequent, alternate } => format!(
            "(cond {} {} {})",
            expr_dump(condition),
            expr_dump(consequent),
            expr_dump(alternate)
        ),
        ExprKind::Call { callee, type_args: targs, arguments, optional } => format!(
            "(call {} {} {} opt={})",
            expr_dump(callee),
            type_args(targs),
            call_args(arguments),
            b(*optional)
        ),
        ExprKind::Member { object, property, optional } => {
            let property = match property {
                MemberProperty::Identifier(id) => format!("(prop-id {})", ident(id)),
                MemberProperty::Computed(inner) => {
                    format!("(prop-computed {})", expr_dump(inner))
                }
            };
            format!("(member {} {} opt={})", expr_dump(object), property, b(*optional))
        }
        ExprKind::New { callee, type_args: targs, arguments } => {
            let arguments = match arguments {
                Some(args) => call_args(args),
                None => "noargs".to_string(),
            };
            format!("(new {} {} {})", expr_dump(callee), type_args(targs), arguments)
        }
    };
    format!("(expr {} {})", sp(expr.span), body)
}

fn type_dump(ty: &TypeExpr) -> String {
    let body = match &ty.kind {
        TypeExprKind::Named { name, args } => {
            let mut out = format!("(named {}", q(name));
            for arg in args {
                out.push(' ');
                out.push_str(&type_dump(arg));
            }
            out.push(')');
            out
        }
        TypeExprKind::Literal(lit) => format!("(tlit {})", literal(lit)),
        TypeExprKind::Array(inner) => format!("(tarray {})", type_dump(inner)),
        TypeExprKind::Nullable(inner) => format!("(tnullable {})", type_dump(inner)),
        TypeExprKind::Union(types) => {
            let mut out = "(tunion".to_string();
            for inner in types {
                out.push(' ');
                out.push_str(&type_dump(inner));
            }
            out.push(')');
            out
        }
        TypeExprKind::Tuple(types) => {
            let mut out = "(ttuple".to_string();
            for inner in types {
                out.push(' ');
                out.push_str(&type_dump(inner));
            }
            out.push(')');
            out
        }
        TypeExprKind::Object(members) => {
            let mut out = "(tobject".to_string();
            for member in members {
                out.push(' ');
                out.push_str(&object_type_member(member));
            }
            out.push(')');
            out
        }
        TypeExprKind::Function { params, return_type } => {
            let mut ps = "(tparams".to_string();
            for param in params {
                ps.push(' ');
                ps.push_str(&format!(
                    "(tparam {} {})",
                    opt_ident(&param.name),
                    type_dump(&param.ty)
                ));
            }
            ps.push(')');
            format!("(tfunc {} {})", ps, type_dump(return_type))
        }
    };
    format!("(type {} {})", sp(ty.span), body)
}

fn object_type_member(member: &ObjectTypeMember) -> String {
    format!(
        "(tmember {} {} opt={} {})",
        sp(member.span),
        q(&member.name),
        b(member.optional),
        type_dump(&member.ty)
    )
}

fn program_dump(program: &Program) -> String {
    let mut imports = "(imports".to_string();
    for import in &program.imports {
        imports.push_str(&format!(" (import {} {}", sp(import.span), q(&import.source)));
        for (imported, local) in &import.names {
            imports.push_str(&format!(" (pair {} {})", q(imported), q(local)));
        }
        imports.push(')');
    }
    imports.push(')');
    let mut exports = "(exports".to_string();
    for (exported, local) in &program.exports {
        exports.push_str(&format!(" (pair {} {})", q(exported), q(local)));
    }
    exports.push(')');
    format!("(program {} {} {}{})", sp(program.span), imports, exports, stmts(&program.body))
}

/// The CLI's localization rule (eris-cli `localized`): catalog
/// message for `lang`, else the stored message; catalog help for
/// `lang`, else the stored help.
fn localized(err: &ParseError, lang: &str) -> (String, Option<String>) {
    let message = diag::message_for(err.code, &err.args, lang)
        .unwrap_or_else(|| err.message.clone());
    let help = diag::help_for(err.code, &err.args, lang)
        .map(|h| h.to_string())
        .or_else(|| err.help.clone());
    (message, help)
}

fn error_line(err: &ParseError, display: &str, source: &str) -> String {
    let args: Vec<String> = err
        .args
        .iter()
        .map(|(k, v)| format!("{}={}", k, esc(v)))
        .collect();
    let (msg_en, help_en) = localized(err, "en");
    let (msg_ja, help_ja) = localized(err, "ja");
    let rich_en = diag::render_rich(
        display,
        source,
        err.span,
        err.code,
        &msg_en,
        help_en.as_deref(),
        err.note.as_deref(),
    );
    let rich_ja = diag::render_rich(
        display,
        source,
        err.span,
        err.code,
        &msg_ja,
        help_ja.as_deref(),
        err.note.as_deref(),
    );
    format!(
        "E {} {} {} {} {} args=[{}] msg={} msgja={} help={} helpja={} note={} rich={} richja={}",
        err.code,
        err.span.start,
        err.span.end,
        err.span.line,
        err.span.col,
        args.join(","),
        esc(&err.message),
        esc(&msg_ja),
        help_en.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        help_ja.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        err.note.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        esc(&rich_en),
        esc(&rich_ja),
    )
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() != 3 {
        eprintln!("usage: astdump <file> <display-name>");
        std::process::exit(2);
    }
    let source = std::fs::read_to_string(&argv[1]).expect("cannot read input file");
    let display = &argv[2];
    match eris_parser::parse(&source) {
        Ok(program) => {
            println!("AST");
            println!("{}", program_dump(&program));
        }
        Err(errors) => {
            println!("ERRORS {}", errors.len());
            for error in &errors {
                println!("{}", error_line(error, display, &source));
            }
        }
    }
}
