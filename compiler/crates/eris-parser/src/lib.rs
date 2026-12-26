//! ErisScript parser (PLAN.md Phase 2).
//!
//! STATUS: Covers the v0.1 recursive-descent subset: variable and function
//! declarations, async/arrow/function expressions, control flow (`if`,
//! classic and `for-in`/`for-of`, `while`, `do-while`), `return`,
//! `break`/`continue`, `throw`, `try`/`catch`/`finally`, blocks, JS operator
//! precedence, literals (including array/object spread and shorthand),
//! template literals, `new`, calls/member/index access, optional chaining,
//! generic call/constructor type arguments, and type annotations (named,
//! generic, array, nullable, union, tuple, object, function, and literal
//! types). Simplified ASI ends a statement at `;`, before `}`/EOF, or
//! before a token preceded by a newline.
//!
//! Phase 6 adds: class declarations (fields, methods, `static`,
//! `extends`/`implements`, generic type parameters), interface
//! declarations, type aliases, `import`/`export` (recorded on
//! `Program::imports`/`exports`; linking is the CLI's job), destructuring
//! patterns in declarations/parameters/catch, `switch`, `super`, tuple
//! index access (`pair.0`), and generic function declarations.
//!
//! Deferred: class expressions (rejected with a clear error), generic
//! methods, namespace imports, labels, generators, getters/setters,
//! tagged templates, regular-expression literals, sequence expressions,
//! and full multi-error recovery.

use eris_lexer::{tokenize, Span, Token, TokenKind};

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
    /// Stable diagnostic code (SPEC §7.5), e.g. "E2001".
    pub code: &'static str,
    /// Named arguments for the catalog template of `code`.
    pub args: Vec<(String, String)>,
    pub help: Option<String>,
    pub note: Option<String>,
}

impl ParseError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        ParseError {
            message: message.into(),
            span,
            code: "E2000",
            args: Vec::new(),
            help: None,
            note: None,
        }
    }

    pub fn coded(code: &'static str, args: Vec<(String, String)>, span: Span) -> Self {
        let message = eris_lexer::diag::message_for(code, &args, "en")
            .unwrap_or_else(|| code.to_string());
        ParseError { message, span, code, args, help: None, note: None }
    }
}

/// Catalog codes for the parser's static `error_here` messages.
fn code_for_message(message: &str) -> &'static str {
    match message {
        "expected an identifier" => "E2004",
        "expected `;` or a newline between statements" => "E2005",
        "expected an expression" => "E2006",
        _ => "E2000",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub body: Vec<Stmt>,
    pub span: Span,
    /// `import` declarations, collected out of the statement stream
    /// (the module linker in the CLI consumes them).
    pub imports: Vec<Import>,
    /// Exported names as (exported name, local name) pairs.
    pub exports: Vec<(String, String)>,
}

/// One `import ... from "source"` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// (imported name, local binding name); the imported name is
    /// `"default"` for a default import.
    pub names: Vec<(String, String)>,
    pub source: String,
    pub span: Span,
}

/// A binding pattern (declarations, parameters, catch parameters).
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Identifier(Ident),
    Array(Vec<PatternElem>),
    Object(Vec<PatternProp>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatternElem {
    Pattern { pattern: Box<Pattern>, default: Option<Expr> },
    Rest(Box<Pattern>),
    /// An elision (`[a, , b]`): skips one position.
    Hole,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatternProp {
    Field {
        key: String,
        key_span: Span,
        pattern: Box<Pattern>,
        default: Option<Expr>,
    },
    Rest(Ident),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Empty,
    Block(Vec<Stmt>),
    Expression(Expr),
    VariableDeclaration(VariableDeclaration),
    FunctionDeclaration(Function),
    Return(Option<Expr>),
    If {
        condition: Expr,
        consequent: Box<Stmt>,
        alternate: Option<Box<Stmt>>,
    },
    While {
        condition: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        condition: Expr,
    },
    For {
        init: Option<Box<ForInit>>,
        condition: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    ForEach {
        kind: ForEachKind,
        head: ForEachHead,
        iterable: Expr,
        body: Box<Stmt>,
    },
    Break(Option<Ident>),
    Continue(Option<Ident>),
    Throw(Expr),
    Try {
        block: Vec<Stmt>,
        handler: Option<CatchClause>,
        finalizer: Option<Vec<Stmt>>,
    },
    ClassDeclaration(ClassDecl),
    InterfaceDeclaration(InterfaceDecl),
    TypeAliasDeclaration(TypeAlias),
    /// `unsafe { ... }` (Phase 9, SPEC §6): the only region where
    /// raw pointers, C calls and C-string conversions may appear.
    /// The checker enforces the boundary; the parser only shapes it.
    Unsafe(Vec<Stmt>),
    Switch {
        discriminant: Expr,
        cases: Vec<SwitchCase>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    /// `None` is the `default` clause.
    pub test: Option<Expr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassDecl {
    pub name: Ident,
    pub type_params: Vec<Ident>,
    pub extends: Option<TypeExpr>,
    pub implements: Vec<TypeExpr>,
    pub members: Vec<ClassMember>,
    pub span: Span,
    /// A `struct` (Phase 9): a C-layout value type — stored
    /// inline, copied on assignment, no reference counting, no
    /// inheritance. Doubles as the representation of imported C
    /// structs.
    pub is_value: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    Field {
        name: Ident,
        ty: Option<TypeExpr>,
        init: Option<Expr>,
        optional: bool,
        is_static: bool,
        span: Span,
    },
    Method {
        function: Function,
        is_static: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceDecl {
    pub name: Ident,
    pub type_params: Vec<Ident>,
    pub extends: Vec<TypeExpr>,
    pub members: Vec<InterfaceMember>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InterfaceMember {
    Field {
        name: String,
        ty: TypeExpr,
        optional: bool,
        span: Span,
    },
    Method {
        name: Ident,
        params: Vec<Param>,
        return_type: Option<TypeExpr>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeAlias {
    pub name: Ident,
    pub type_params: Vec<Ident>,
    pub target: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForInit {
    VariableDeclaration(VariableDeclaration),
    Expression(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForEachHead {
    Declaration {
        kind: VariableKind,
        pattern: Pattern,
        ty: Option<TypeExpr>,
    },
    Expression(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForEachKind {
    In,
    Of,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    pub param: Option<Pattern>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableKind {
    Let,
    Const,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariableDeclaration {
    pub kind: VariableKind,
    pub declarations: Vec<VariableDeclarator>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariableDeclarator {
    pub pattern: Pattern,
    pub ty: Option<TypeExpr>,
    pub init: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: Option<Ident>,
    /// Generic type parameters (function declarations only in
    /// Phase 6; generic methods and arrows are rejected).
    pub type_params: Vec<Ident>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub body: Vec<Stmt>,
    pub is_async: bool,
    /// A `declare function name(...): T;` declaration (no body): a
    /// native binding. Only meaningful inside bundled std modules —
    /// the checker rejects native declarations anywhere else, and
    /// codegen binds them to runtime symbols by name.
    pub is_native: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub pattern: Pattern,
    pub ty: Option<TypeExpr>,
    pub default: Option<Expr>,
    pub optional: bool,
    pub rest: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Literal(Literal),
    Identifier(Ident),
    This,
    Super,
    Array(Vec<ArrayElement>),
    Object(Vec<ObjectProperty>),
    Function(Box<Function>),
    ArrowFunction {
        params: Vec<Param>,
        return_type: Option<TypeExpr>,
        body: ArrowBody,
        is_async: bool,
    },
    Template {
        parts: Vec<String>,
        expressions: Vec<Expr>,
    },
    Unary {
        operator: UnaryOperator,
        argument: Box<Expr>,
    },
    /// `&place` (Phase 9): the address of an lvalue as a `ptr<T>`.
    /// Only legal inside `unsafe {}` (checker-enforced).
    AddressOf(Box<Expr>),
    /// `*ptr` (Phase 9): dereference a `ptr<T>`. Only legal inside
    /// `unsafe {}` (checker-enforced).
    Deref(Box<Expr>),
    Update {
        operator: UpdateOperator,
        argument: Box<Expr>,
        prefix: bool,
    },
    Binary {
        operator: BinaryOperator,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        operator: LogicalOperator,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Assignment {
        operator: AssignmentOperator,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        consequent: Box<Expr>,
        alternate: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        type_args: Vec<TypeExpr>,
        arguments: Vec<CallArgument>,
        optional: bool,
    },
    Member {
        object: Box<Expr>,
        property: MemberProperty,
        optional: bool,
    },
    New {
        callee: Box<Expr>,
        type_args: Vec<TypeExpr>,
        arguments: Option<Vec<CallArgument>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArrayElement {
    Expression(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ObjectProperty {
    KeyValue {
        key: ObjectKey,
        value: Expr,
    },
    Shorthand(Ident),
    Spread(Expr),
    Method {
        key: ObjectKey,
        function: Function,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ObjectKey {
    Identifier(String, Span),
    String(String, Span),
    Number(String, Span),
    Computed(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberProperty {
    Identifier(Ident),
    Computed(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallArgument {
    Expression(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArrowBody {
    Expression(Box<Expr>),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(String),
    Float(String),
    String(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Negate,
    Positive,
    Not,
    BitNot,
    TypeOf,
    Void,
    Delete,
    Await,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOperator {
    Increment,
    Decrement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Exponent,
    StrictEqual,
    StrictNotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    UnsignedShiftRight,
    InstanceOf,
    In,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOperator {
    And,
    Or,
    NullishCoalescing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentOperator {
    Assign,
    AddAssign,
    SubtractAssign,
    MultiplyAssign,
    DivideAssign,
    RemainderAssign,
    ExponentAssign,
    BitAndAssign,
    BitOrAssign,
    BitXorAssign,
    ShiftLeftAssign,
    ShiftRightAssign,
    UnsignedShiftRightAssign,
    LogicalAndAssign,
    LogicalOrAssign,
    NullishAssign,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeExpr {
    pub kind: TypeExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExprKind {
    Named {
        name: String,
        args: Vec<TypeExpr>,
    },
    /// A literal type: `"text"`, `true`, `42`.
    Literal(Literal),
    Array(Box<TypeExpr>),
    Nullable(Box<TypeExpr>),
    Union(Vec<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    Object(Vec<ObjectTypeMember>),
    Function {
        params: Vec<FunctionTypeParam>,
        return_type: Box<TypeExpr>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectTypeMember {
    pub name: String,
    pub optional: bool,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionTypeParam {
    pub name: Option<Ident>,
    pub ty: TypeExpr,
}

type PResult<T> = Result<T, ParseError>;

/// The top-level name a statement declares, if any (used to record
/// `export` entries).
fn declared_name(stmt: &Stmt) -> Option<String> {
    declared_names(stmt).into_iter().next()
}

/// All top-level names a statement binds (a destructuring declaration
/// binds several).
fn declared_names(stmt: &Stmt) -> Vec<String> {
    fn pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
        match pattern {
            Pattern::Identifier(ident) => out.push(ident.name.clone()),
            Pattern::Array(elements) => {
                for element in elements {
                    match element {
                        PatternElem::Pattern { pattern, .. } => pattern_names(pattern, out),
                        PatternElem::Rest(inner) => pattern_names(inner, out),
                        PatternElem::Hole => {}
                    }
                }
            }
            Pattern::Object(properties) => {
                for property in properties {
                    match property {
                        PatternProp::Field { pattern, .. } => pattern_names(pattern, out),
                        PatternProp::Rest(ident) => out.push(ident.name.clone()),
                    }
                }
            }
        }
    }
    match &stmt.kind {
        StmtKind::FunctionDeclaration(function) => function
            .name
            .as_ref()
            .map(|ident| vec![ident.name.clone()])
            .unwrap_or_default(),
        StmtKind::ClassDeclaration(class) => vec![class.name.name.clone()],
        StmtKind::InterfaceDeclaration(interface) => vec![interface.name.name.clone()],
        StmtKind::TypeAliasDeclaration(alias) => vec![alias.name.name.clone()],
        StmtKind::VariableDeclaration(declaration) => {
            let mut out = Vec::new();
            for declarator in &declaration.declarations {
                pattern_names(&declarator.pattern, &mut out);
            }
            out
        }
        _ => Vec::new(),
    }
}

#[derive(Clone)]
struct Checkpoint {
    pos: usize,
    tokens: Vec<Token>,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    imports: Vec<Import>,
    exports: Vec<(String, String)>,
}

pub fn parse(source: &str) -> Result<Program, Vec<ParseError>> {
    let (tokens, lex_errors) = tokenize(source);
    if !lex_errors.is_empty() {
        return Err(lex_errors
            .into_iter()
            .map(|error| ParseError {
                message: error.message,
                span: error.span,
                code: error.code,
                args: error.args,
                help: error.help,
                note: error.note,
            })
            .collect());
    }

    let mut parser = Parser { tokens, pos: 0, imports: Vec::new(), exports: Vec::new() };
    parser.parse_program().map_err(|error| vec![error])
}

impl Parser {
    fn parse_program(&mut self) -> PResult<Program> {
        let start = self.current_span();
        let mut body = Vec::new();
        while !self.at(&TokenKind::Eof) {
            body.push(self.parse_statement()?);
        }
        let end = self.previous_span().unwrap_or(start);
        Ok(Program {
            body,
            span: span_join(start, end),
            imports: std::mem::take(&mut self.imports),
            exports: std::mem::take(&mut self.exports),
        })
    }

    fn parse_block_statements(&mut self) -> PResult<(Vec<Stmt>, Span)> {
        let open = self.expect(&TokenKind::LBrace, "`{`")?;
        let mut body = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            if self.at(&TokenKind::Eof) {
                return Err(self.error_here("unterminated block; expected `}`"));
            }
            body.push(self.parse_statement()?);
        }
        let close = self.bump().span;
        Ok((body, span_join(open.span, close)))
    }

    fn parse_statement(&mut self) -> PResult<Stmt> {
        let start = self.current_span();
        // `declare function name(...): T;` — a native binding
        // declaration (no body). Only std modules may use it; the
        // checker enforces that.
        if self.at_ident("declare") && self.peek_kind_is(1, &TokenKind::Function) {
            let function = self.parse_native_function()?;
            let span = function.span;
            return Ok(Stmt { kind: StmtKind::FunctionDeclaration(function), span });
        }
        // `unsafe { ... }` (Phase 9): a block statement whose body
        // may use raw pointers and C calls. `unsafe` stays an
        // ordinary identifier everywhere else.
        if self.at_ident("unsafe") && self.peek_kind_is(1, &TokenKind::LBrace) {
            self.bump();
            let (body, span) = self.parse_block_statements()?;
            return Ok(Stmt { kind: StmtKind::Unsafe(body), span });
        }
        // `struct Name { ... }` (Phase 9, renamed from `value class`
        // 2026-12-26 by the user's decision): a C-layout value type.
        // `struct` is contextual — it is a declaration only when
        // followed by a name and `{`; everywhere else it stays an
        // ordinary identifier.
        if self.at_ident("struct")
            && matches!(self.peek_kind(1), Some(TokenKind::Ident(_)))
            && self.peek_kind_is(2, &TokenKind::LBrace)
        {
            self.bump();
            return self.parse_class_declaration(true);
        }
        match self.current_kind().clone() {
            TokenKind::Semicolon => {
                self.bump();
                Ok(self.stmt(StmtKind::Empty, start))
            }
            TokenKind::LBrace => {
                let (body, span) = self.parse_block_statements()?;
                Ok(Stmt { kind: StmtKind::Block(body), span })
            }
            TokenKind::Var => Err(ParseError::coded("E2003", Vec::new(), start)),
            TokenKind::Let | TokenKind::Const => {
                let declaration = self.parse_variable_declaration()?;
                let span = declaration.span;
                self.consume_statement_end()?;
                Ok(Stmt { kind: StmtKind::VariableDeclaration(declaration), span })
            }
            TokenKind::Function => {
                let function = self.parse_function(false, true, true)?;
                let span = function.span;
                Ok(Stmt { kind: StmtKind::FunctionDeclaration(function), span })
            }
            TokenKind::Async if self.peek_is_function() => {
                let function = self.parse_function(true, true, true)?;
                let span = function.span;
                Ok(Stmt { kind: StmtKind::FunctionDeclaration(function), span })
            }
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::Do => self.parse_do_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Break => self.parse_jump(true),
            TokenKind::Continue => self.parse_jump(false),
            TokenKind::Throw => {
                self.bump();
                let value = self.parse_expression()?;
                self.consume_statement_end()?;
                let span = span_join(start, value.span);
                Ok(Stmt { kind: StmtKind::Throw(value), span })
            }
            TokenKind::Try => self.parse_try(),
            TokenKind::Class => self.parse_class_declaration(false),
            TokenKind::Interface => self.parse_interface_declaration(),
            TokenKind::Import => self.parse_import(),
            TokenKind::Export => self.parse_export(),
            TokenKind::Type if self.type_alias_ahead() => self.parse_type_alias(),
            TokenKind::Switch => self.parse_switch(),
            _ => {
                let expression = self.parse_expression()?;
                let span = expression.span;
                // `this.field: Type = ...` — a field declaration at
                // the assignment site. Fields live in the class body;
                // say so directly instead of a generic `;` error.
                if self.at(&TokenKind::Colon) {
                    if let ExprKind::Member {
                        object,
                        property: MemberProperty::Identifier(field),
                        ..
                    } = &expression.kind
                    {
                        if matches!(object.kind, ExprKind::This) {
                            return Err(ParseError {
                                code: "E2000", args: Vec::new(), help: None, note: None,
                                message: format!(
                                    "a field cannot be declared at the assignment site: \
                                     declare `{}` in the class body (with its type \
                                     annotation) and assign it here with `this.{} = ...`",
                                    field.name, field.name
                                ),
                                span: self.current_span(),
                            });
                        }
                    }
                }
                self.consume_statement_end()?;
                Ok(Stmt { kind: StmtKind::Expression(expression), span })
            }
        }
    }

    fn parse_if(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::If, "`if`")?.span;
        self.expect(&TokenKind::LParen, "`(` after `if`")?;
        let condition = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "`)` after if condition")?;
        let consequent = self.parse_statement()?;
        let alternate = if self.eat(&TokenKind::Else) {
            Some(Box::new(self.parse_statement()?))
        } else {
            None
        };
        let end = alternate.as_ref().map(|stmt| stmt.span).unwrap_or(consequent.span);
        Ok(Stmt {
            kind: StmtKind::If { condition, consequent: Box::new(consequent), alternate },
            span: span_join(start, end),
        })
    }

    fn parse_while(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::While, "`while`")?.span;
        self.expect(&TokenKind::LParen, "`(` after `while`")?;
        let condition = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "`)` after while condition")?;
        let body = self.parse_statement()?;
        let span = span_join(start, body.span);
        Ok(Stmt { kind: StmtKind::While { condition, body: Box::new(body) }, span })
    }

    fn parse_do_while(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Do, "`do`")?.span;
        let body = self.parse_statement()?;
        self.expect(&TokenKind::While, "`while` after do body")?;
        self.expect(&TokenKind::LParen, "`(` after `while`")?;
        let condition = self.parse_expression()?;
        let close = self.expect(&TokenKind::RParen, "`)` after do-while condition")?.span;
        // JavaScript permits the semicolon after a do-while to be omitted.
        self.eat(&TokenKind::Semicolon);
        Ok(Stmt {
            kind: StmtKind::DoWhile { body: Box::new(body), condition },
            span: span_join(start, close),
        })
    }

    fn parse_return(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Return, "`return`")?.span;
        let value = if self.at(&TokenKind::Semicolon)
            || self.at(&TokenKind::RBrace)
            || self.at(&TokenKind::Eof)
            || self.current().newline_before
        {
            None
        } else {
            Some(self.parse_expression()?)
        };
        let end = value.as_ref().map(|expr| expr.span).unwrap_or(start);
        self.consume_statement_end()?;
        Ok(Stmt { kind: StmtKind::Return(value), span: span_join(start, end) })
    }

    fn parse_jump(&mut self, is_break: bool) -> PResult<Stmt> {
        let start = self.bump().span;
        let label = if matches!(self.current_kind(), TokenKind::Ident(_)) && !self.current().newline_before {
            Some(self.parse_ident()?)
        } else {
            None
        };
        let end = label.as_ref().map(|ident| ident.span).unwrap_or(start);
        self.consume_statement_end()?;
        let kind = if is_break { StmtKind::Break(label) } else { StmtKind::Continue(label) };
        Ok(Stmt { kind, span: span_join(start, end) })
    }

    fn parse_try(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Try, "`try`")?.span;
        let (block, _) = self.parse_block_statements()?;
        let mut handler = None;
        let mut end = block.last().map(|stmt| stmt.span).unwrap_or(start);

        if self.eat(&TokenKind::Catch) {
            let catch_start = self.previous_span().unwrap_or(start);
            let param = if self.eat(&TokenKind::LParen) {
                let pattern = self.parse_pattern()?;
                self.expect(&TokenKind::RParen, "`)` after catch parameter")?;
                Some(pattern)
            } else {
                None
            };
            let (body, body_span) = self.parse_block_statements()?;
            end = body_span;
            handler = Some(CatchClause { param, body, span: span_join(catch_start, body_span) });
        }

        let mut finalizer = None;
        if self.eat(&TokenKind::Finally) {
            let (body, body_span) = self.parse_block_statements()?;
            end = body_span;
            finalizer = Some(body);
        }

        if handler.is_none() && finalizer.is_none() {
            return Err(self.error_here("`try` requires a `catch` or `finally` block"));
        }
        Ok(Stmt { kind: StmtKind::Try { block, handler, finalizer }, span: span_join(start, end) })
    }

    fn parse_class_declaration(&mut self, is_value: bool) -> PResult<Stmt> {
        // For `struct` declarations the keyword was already consumed
        // by the caller; the body grammar is the class body grammar.
        let start = if is_value {
            self.current_span()
        } else {
            self.expect(&TokenKind::Class, "`class`")?.span
        };
        let name = self.parse_binding_ident()?;
        let type_params = if self.at(&TokenKind::Lt) { self.parse_type_params()? } else { Vec::new() };
        let mut extends = None;
        let mut implements = Vec::new();
        if self.eat(&TokenKind::Extends) {
            extends = Some(self.parse_type()?);
        }
        if self.eat_ident("implements") {
            loop {
                implements.push(self.parse_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::LBrace, "`{` before class body")?;
        let mut members = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            if self.at(&TokenKind::Eof) {
                return Err(self.error_here("unterminated class body; expected `}`"));
            }
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            members.push(self.parse_class_member()?);
        }
        let end = self.bump().span;
        let span = span_join(start, end);
        Ok(Stmt {
            kind: StmtKind::ClassDeclaration(ClassDecl {
                name,
                type_params,
                extends,
                implements,
                members,
                span,
                is_value,
            }),
            span,
        })
    }

    fn parse_class_member(&mut self) -> PResult<ClassMember> {
        let start = self.current_span();
        let mut is_static = false;
        if self.at(&TokenKind::Static) && !self.peek_kind_is(1, &TokenKind::LParen) {
            self.bump();
            is_static = true;
        }
        let mut is_async = false;
        if self.at(&TokenKind::Async)
            && matches!(self.peek_kind(1), Some(TokenKind::Ident(_)))
        {
            // `async name(...)` — the Async token precedes the member name.
            self.bump();
            is_async = true;
        }
        let member_name = self.parse_member_ident()?;
        if self.at(&TokenKind::Lt) {
            return Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: "generic methods are not supported in Phase 6; make the enclosing class generic instead".to_string(),
                span: self.current_span(),
            });
        }
        if self.at(&TokenKind::LParen) || is_async {
            let params = self.parse_params()?;
            let return_type = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let (body, body_span) = self.parse_block_statements()?;
            let function = Function {
                name: Some(member_name.clone()),
                type_params: Vec::new(),
                params,
                return_type,
                body,
                is_async,
                is_native: false,
                span: span_join(start, body_span),
            };
            return Ok(ClassMember::Method { function, is_static });
        }
        // Field: `name?: type = init;` or `name: type;` or `name = init;`
        let optional = self.eat(&TokenKind::Question);
        let ty = if self.eat(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assignment(false)?)
        } else {
            None
        };
        self.eat(&TokenKind::Semicolon);
        Ok(ClassMember::Field {
            name: member_name,
            ty,
            init,
            optional,
            is_static,
            span: start,
        })
    }

    fn parse_interface_declaration(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Interface, "`interface`")?.span;
        let name = self.parse_binding_ident()?;
        let type_params = if self.at(&TokenKind::Lt) { self.parse_type_params()? } else { Vec::new() };
        let mut extends = Vec::new();
        if self.eat(&TokenKind::Extends) {
            loop {
                extends.push(self.parse_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::LBrace, "`{` before interface body")?;
        let mut members = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            if self.at(&TokenKind::Eof) {
                return Err(self.error_here("unterminated interface body; expected `}`"));
            }
            // Members are separated by `;`, `,` or newlines (TS
            // accepts all three; SPEC §3 writes them with commas).
            if self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Comma) {
                continue;
            }
            let member_start = self.current_span();
            let member_name = self.parse_member_ident()?;
            if self.at(&TokenKind::LParen) {
                let params = self.parse_params()?;
                let return_type = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.eat(&TokenKind::Semicolon);
                self.eat(&TokenKind::Comma);
                members.push(InterfaceMember::Method {
                    name: member_name,
                    params,
                    return_type,
                    span: member_start,
                });
            } else {
                let optional = self.eat(&TokenKind::Question);
                self.expect(&TokenKind::Colon, "`:` in interface field")?;
                let ty = self.parse_type()?;
                self.eat(&TokenKind::Semicolon);
                self.eat(&TokenKind::Comma);
                members.push(InterfaceMember::Field {
                    name: member_name.name,
                    ty,
                    optional,
                    span: member_start,
                });
            }
        }
        let end = self.bump().span;
        let span = span_join(start, end);
        Ok(Stmt {
            kind: StmtKind::InterfaceDeclaration(InterfaceDecl {
                name,
                type_params,
                extends,
                members,
                span,
            }),
            span,
        })
    }

    fn parse_type_alias(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Type, "`type`")?.span;
        let name = self.parse_binding_ident()?;
        let type_params = if self.at(&TokenKind::Lt) { self.parse_type_params()? } else { Vec::new() };
        self.expect(&TokenKind::Assign, "`=` in type alias")?;
        let target = self.parse_type()?;
        self.consume_statement_end()?;
        let span = span_join(start, target.span);
        Ok(Stmt {
            kind: StmtKind::TypeAliasDeclaration(TypeAlias { name, type_params, target, span }),
            span,
        })
    }

    fn parse_import(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Import, "`import`")?.span;
        let mut names: Vec<(String, String)> = Vec::new();
        let source = if let TokenKind::StringLit(value) = self.current_kind().clone() {
            self.bump();
            value
        } else {
            if self.eat(&TokenKind::Star) {
                return Err(ParseError {
                    code: "E2000", args: Vec::new(), help: None, note: None,
                    message: "namespace imports (`import * as ns`) are not supported; import named bindings".to_string(),
                    span: self.current_span(),
                });
            }
            if matches!(self.current_kind(), TokenKind::Ident(_)) {
                let local = self.parse_ident()?;
                names.push(("default".to_string(), local.name));
                self.eat(&TokenKind::Comma);
            }
            if self.eat(&TokenKind::LBrace) {
                while !self.at(&TokenKind::RBrace) {
                    let imported = self.parse_ident()?;
                    let local = if self.eat_ident("as") {
                        self.parse_ident()?.name
                    } else {
                        imported.name.clone()
                    };
                    names.push((imported.name, local));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace, "`}` after import list")?;
            }
            if !self.eat(&TokenKind::From) {
                return Err(self.error_here("expected `from` in import declaration"));
            }
            match self.current_kind().clone() {
                TokenKind::StringLit(value) => {
                    self.bump();
                    value
                }
                _ => return Err(self.error_here("expected a module path string in import")),
            }
        };
        self.consume_statement_end()?;
        let span = span_join(start, self.previous_span().unwrap_or(start));
        self.imports.push(Import { names, source, span });
        Ok(Stmt { kind: StmtKind::Empty, span })
    }

    fn parse_export(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Export, "`export`")?.span;
        if self.eat(&TokenKind::Default) {
            // `export default function/class ...` or `export default expr;`
            if self.at(&TokenKind::Function)
                || (self.at(&TokenKind::Async) && self.peek_is_function())
                || self.at(&TokenKind::Class)
            {
                let stmt = self.parse_statement()?;
                if let Some(name) = declared_name(&stmt) {
                    self.exports.push(("default".to_string(), name));
                }
                return Ok(stmt);
            }
            let value = self.parse_expression()?;
            self.consume_statement_end()?;
            let local = "__eris_default".to_string();
            self.exports.push(("default".to_string(), local.clone()));
            let span = span_join(start, value.span);
            return Ok(Stmt {
                kind: StmtKind::VariableDeclaration(VariableDeclaration {
                    kind: VariableKind::Const,
                    declarations: vec![VariableDeclarator {
                        pattern: Pattern::Identifier(Ident { name: local, span: start }),
                        ty: None,
                        init: Some(value),
                        span,
                    }],
                    span,
                }),
                span,
            });
        }
        if self.eat(&TokenKind::LBrace) {
            while !self.at(&TokenKind::RBrace) {
                let local = self.parse_ident()?;
                let exported = if self.eat_ident("as") {
                    self.parse_ident()?.name
                } else {
                    local.name.clone()
                };
                self.exports.push((exported, local.name));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "`}` after export list")?;
            self.consume_statement_end()?;
            let span = span_join(start, self.previous_span().unwrap_or(start));
            return Ok(Stmt { kind: StmtKind::Empty, span });
        }
        let stmt = self.parse_statement()?;
        for name in declared_names(&stmt) {
            self.exports.push((name.clone(), name));
        }
        Ok(stmt)
    }

    fn parse_switch(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::Switch, "`switch`")?.span;
        self.expect(&TokenKind::LParen, "`(` after `switch`")?;
        let discriminant = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "`)` after switch discriminant")?;
        self.expect(&TokenKind::LBrace, "`{` before switch body")?;
        let mut cases = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            if self.at(&TokenKind::Eof) {
                return Err(self.error_here("unterminated switch body; expected `}`"));
            }
            let case_start = self.current_span();
            let test = if self.eat(&TokenKind::Case) {
                let expr = self.parse_expression()?;
                self.expect(&TokenKind::Colon, "`:` after case expression")?;
                Some(expr)
            } else if self.eat(&TokenKind::Default) {
                self.expect(&TokenKind::Colon, "`:` after `default`")?;
                None
            } else {
                return Err(self.error_here("expected `case` or `default` in switch body"));
            };
            let mut body = Vec::new();
            while !matches!(
                self.current_kind(),
                TokenKind::Case | TokenKind::Default | TokenKind::RBrace | TokenKind::Eof
            ) {
                body.push(self.parse_statement()?);
            }
            let case_end = body.last().map(|stmt| stmt.span).unwrap_or(case_start);
            cases.push(SwitchCase { test, body, span: span_join(case_start, case_end) });
        }
        let end = self.bump().span;
        Ok(Stmt {
            kind: StmtKind::Switch { discriminant, cases },
            span: span_join(start, end),
        })
    }

    fn parse_for(&mut self) -> PResult<Stmt> {
        let start = self.expect(&TokenKind::For, "`for`")?.span;
        self.expect(&TokenKind::LParen, "`(` after `for`")?;

        // Empty initializer: classic for.
        if self.eat(&TokenKind::Semicolon) {
            let condition = if self.at(&TokenKind::Semicolon) {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.expect(&TokenKind::Semicolon, "`;` after for condition")?;
            let update = if self.at(&TokenKind::RParen) {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.expect(&TokenKind::RParen, "`)` after for clauses")?;
            let body = self.parse_statement()?;
            let span = span_join(start, body.span);
            return Ok(Stmt {
                kind: StmtKind::For { init: None, condition, update, body: Box::new(body) },
                span,
            });
        }

        if matches!(self.current_kind(), TokenKind::Let | TokenKind::Const) {
            let kind = self.parse_variable_kind()?;
            let pattern_start = self.current_span();
            let pattern = self.parse_pattern()?;
            let ty = if self.eat(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };

            if let Some(each_kind) = self.for_each_kind() {
                self.bump();
                let iterable = self.parse_expression()?;
                self.expect(&TokenKind::RParen, "`)` after for head")?;
                let body = self.parse_statement()?;
                let span = span_join(start, body.span);
                return Ok(Stmt {
                    kind: StmtKind::ForEach {
                        kind: each_kind,
                        head: ForEachHead::Declaration { kind, pattern, ty },
                        iterable,
                        body: Box::new(body),
                    },
                    span,
                });
            }

            let init = if self.eat(&TokenKind::Assign) {
                Some(self.parse_assignment(true)?)
            } else {
                None
            };
            let first_span = span_join(pattern_start, init.as_ref().map(|expr| expr.span).unwrap_or(pattern_start));
            let mut declarations = vec![VariableDeclarator { pattern, ty, init, span: first_span }];
            while self.eat(&TokenKind::Comma) {
                declarations.push(self.parse_variable_declarator()?);
            }
            let declaration = VariableDeclaration {
                kind,
                declarations,
                span: span_join(start, first_span),
            };
            self.expect(&TokenKind::Semicolon, "`;` after for initializer")?;
            return self.finish_classic_for(start, Some(ForInit::VariableDeclaration(declaration)));
        }

        if matches!(self.current_kind(), TokenKind::Var) {
            return Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: "`var` is not supported in ErisScript; use `let` or `const`".to_string(),
                span: self.current_span(),
            });
        }

        let initial = self.parse_assignment(true)?;
        if let Some(each_kind) = self.for_each_kind() {
            self.bump();
            let iterable = self.parse_expression()?;
            self.expect(&TokenKind::RParen, "`)` after for head")?;
            let body = self.parse_statement()?;
            let span = span_join(start, body.span);
            return Ok(Stmt {
                kind: StmtKind::ForEach {
                    kind: each_kind,
                    head: ForEachHead::Expression(initial),
                    iterable,
                    body: Box::new(body),
                },
                span,
            });
        }

        self.expect(&TokenKind::Semicolon, "`;` after for initializer")?;
        self.finish_classic_for(start, Some(ForInit::Expression(initial)))
    }

    fn finish_classic_for(&mut self, start: Span, init: Option<ForInit>) -> PResult<Stmt> {
        let condition = if self.at(&TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(&TokenKind::Semicolon, "`;` after for condition")?;
        let update = if self.at(&TokenKind::RParen) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(&TokenKind::RParen, "`)` after for clauses")?;
        let body = self.parse_statement()?;
        let span = span_join(start, body.span);
        Ok(Stmt {
            kind: StmtKind::For { init: init.map(Box::new), condition, update, body: Box::new(body) },
            span,
        })
    }

    fn for_each_kind(&self) -> Option<ForEachKind> {
        match self.current_kind() {
            TokenKind::Of => Some(ForEachKind::Of),
            TokenKind::In => Some(ForEachKind::In),
            _ => None,
        }
    }

    fn parse_variable_declaration(&mut self) -> PResult<VariableDeclaration> {
        let start = self.current_span();
        let kind = self.parse_variable_kind()?;
        let mut declarations = Vec::new();
        loop {
            declarations.push(self.parse_variable_declarator()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = declarations.last().map(|decl| decl.span).unwrap_or(start);
        Ok(VariableDeclaration { kind, declarations, span: span_join(start, end) })
    }

    fn parse_variable_declarator(&mut self) -> PResult<VariableDeclarator> {
        let start = self.current_span();
        let pattern = self.parse_pattern()?;
        let ty = if self.eat(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assignment(false)?)
        } else {
            None
        };
        let end = init
            .as_ref()
            .map(|expr| expr.span)
            .or_else(|| ty.as_ref().map(|ty| ty.span))
            .unwrap_or(start);
        Ok(VariableDeclarator { pattern, ty, init, span: span_join(start, end) })
    }

    /// Parse a binding pattern: an identifier, an array pattern or an
    /// object pattern (with defaults and rest elements).
    fn parse_pattern(&mut self) -> PResult<Pattern> {
        match self.current_kind() {
            TokenKind::LBracket => {
                self.bump();
                let mut elements = Vec::new();
                while !self.at(&TokenKind::RBracket) {
                    if self.eat(&TokenKind::Comma) {
                        elements.push(PatternElem::Hole);
                        continue;
                    }
                    if self.eat(&TokenKind::Spread) {
                        let inner = self.parse_pattern()?;
                        elements.push(PatternElem::Rest(Box::new(inner)));
                    } else {
                        let pattern = self.parse_pattern()?;
                        let default = if self.eat(&TokenKind::Assign) {
                            Some(self.parse_assignment(false)?)
                        } else {
                            None
                        };
                        elements.push(PatternElem::Pattern { pattern: Box::new(pattern), default });
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "`]` after array pattern")?;
                Ok(Pattern::Array(elements))
            }
            TokenKind::LBrace => {
                self.bump();
                let mut properties = Vec::new();
                while !self.at(&TokenKind::RBrace) {
                    if self.eat(&TokenKind::Spread) {
                        let name = self.parse_binding_ident()?;
                        properties.push(PatternProp::Rest(name));
                    } else {
                        let (key, key_span) = match self.current_kind().clone() {
                            TokenKind::Ident(name) => {
                                let span = self.current_span();
                                self.bump();
                                (name, span)
                            }
                            TokenKind::StringLit(value) => {
                                let span = self.current_span();
                                self.bump();
                                (value, span)
                            }
                            _ => return Err(self.error_here("expected a property name in object pattern")),
                        };
                        let pattern = if self.eat(&TokenKind::Colon) {
                            self.parse_pattern()?
                        } else {
                            Pattern::Identifier(Ident { name: key.clone(), span: key_span })
                        };
                        let default = if self.eat(&TokenKind::Assign) {
                            Some(self.parse_assignment(false)?)
                        } else {
                            None
                        };
                        properties.push(PatternProp::Field {
                            key,
                            key_span,
                            pattern: Box::new(pattern),
                            default,
                        });
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace, "`}` after object pattern")?;
                Ok(Pattern::Object(properties))
            }
            _ => Ok(Pattern::Identifier(self.parse_binding_ident()?)),
        }
    }

    fn parse_variable_kind(&mut self) -> PResult<VariableKind> {
        match self.bump().kind {
            TokenKind::Let => Ok(VariableKind::Let),
            TokenKind::Const => Ok(VariableKind::Const),
            TokenKind::Var => Err(ParseError::coded(
                "E2003",
                Vec::new(),
                self.previous_span().unwrap_or(self.current_span()),
            )),
            _ => Err(self.error_here("expected `let` or `const`")),
        }
    }

    fn parse_function(
        &mut self,
        is_async: bool,
        require_name: bool,
        is_declaration: bool,
    ) -> PResult<Function> {
        let start = if is_async {
            let async_token = self.expect(&TokenKind::Async, "`async`")?;
            self.expect(&TokenKind::Function, "`function` after `async`")?;
            async_token.span
        } else {
            self.expect(&TokenKind::Function, "`function`")?.span
        };

        if self.at(&TokenKind::Star) {
            return Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: "generator functions are not part of the ErisScript v0.1 parser subset yet"
                    .to_string(),
                span: self.current_span(),
            });
        }

        let name = if matches!(self.current_kind(), TokenKind::Ident(_)) {
            Some(self.parse_ident()?)
        } else if require_name {
            return Err(self.error_here("function declaration requires a name"));
        } else {
            None
        };

        let type_params = if self.at(&TokenKind::Lt) {
            if !is_declaration {
                return Err(ParseError {
                    code: "E2000", args: Vec::new(), help: None, note: None,
                    message: "generic function expressions are not supported; declare a named generic function".to_string(),
                    span: self.current_span(),
                });
            }
            self.parse_type_params()?
        } else {
            Vec::new()
        };
        let params = self.parse_params()?;
        let return_type = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let (body, body_span) = self.parse_block_statements()?;
        Ok(Function {
            name,
            type_params,
            params,
            return_type,
            body,
            is_async,
            is_native: false,
            span: span_join(start, body_span),
        })
    }

    /// `declare function name(...): T;` — the caller has verified the
    /// leading `declare` identifier and the `function` keyword. The
    /// signature is parsed exactly like a normal declaration's, but
    /// the body is replaced by a semicolon.
    fn parse_native_function(&mut self) -> PResult<Function> {
        let start = self.current_span();
        self.bump(); // `declare`
        self.expect(&TokenKind::Function, "`function` after `declare`")?;
        let name = if matches!(self.current_kind(), TokenKind::Ident(_)) {
            Some(self.parse_ident()?)
        } else {
            return Err(self.error_here("native function declaration requires a name"));
        };
        let type_params = if self.at(&TokenKind::Lt) {
            self.parse_type_params()?
        } else {
            Vec::new()
        };
        let params = self.parse_params()?;
        let return_type = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.consume_statement_end()?;
        let span = span_join(start, self.previous_span().unwrap_or(start));
        Ok(Function {
            name,
            type_params,
            params,
            return_type,
            body: Vec::new(),
            is_async: false,
            is_native: true,
            span,
        })
    }

    /// `<T, U>` after a declaration name.
    fn parse_type_params(&mut self) -> PResult<Vec<Ident>> {
        self.expect(&TokenKind::Lt, "`<` before type parameters")?;
        let mut params = Vec::new();
        loop {
            params.push(self.parse_binding_ident()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_gt()?;
        Ok(params)
    }

    fn parse_params(&mut self) -> PResult<Vec<Param>> {
        self.expect(&TokenKind::LParen, "`(` before parameters")?;
        let mut params = Vec::new();
        if self.eat(&TokenKind::RParen) {
            return Ok(params);
        }
        loop {
            let start = self.current_span();
            let rest = self.eat(&TokenKind::Spread);
            let pattern = self.parse_pattern()?;
            let optional = self.eat(&TokenKind::Question);
            let ty = if self.eat(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };
            let default = if self.eat(&TokenKind::Assign) {
                Some(self.parse_assignment(false)?)
            } else {
                None
            };
            let end = default
                .as_ref()
                .map(|expr| expr.span)
                .or_else(|| ty.as_ref().map(|ty| ty.span))
                .unwrap_or(start);
            params.push(Param { pattern, ty, default, optional, rest, span: span_join(start, end) });
            if self.eat(&TokenKind::Comma) {
                if self.eat(&TokenKind::RParen) {
                    break;
                }
                continue;
            }
            self.expect(&TokenKind::RParen, "`)` after parameters")?;
            break;
        }
        Ok(params)
    }

    fn parse_expression(&mut self) -> PResult<Expr> {
        self.parse_assignment(false)
    }

    fn parse_assignment(&mut self, no_in: bool) -> PResult<Expr> {
        if let Some(arrow) = self.try_parse_arrow()? {
            return Ok(arrow);
        }

        let left = self.parse_conditional(no_in)?;
        if let Some(operator) = self.assignment_operator_ahead() {
            self.consume_assignment_operator(operator);
            let value = self.parse_assignment(no_in)?;
            let span = span_join(left.span, value.span);
            return Ok(Expr {
                kind: ExprKind::Assignment { operator, target: Box::new(left), value: Box::new(value) },
                span,
            });
        }
        Ok(left)
    }

    fn assignment_operator_ahead(&self) -> Option<AssignmentOperator> {
        // The Phase 1 lexer emits shift-assignment as two tokens (`<<` + `=`,
        // `>>` + `=`, `>>>` + `=`), so recognize those pairs here.
        match self.current_kind() {
            TokenKind::ShiftLeft if self.peek_kind_is(1, &TokenKind::Assign) => {
                Some(AssignmentOperator::ShiftLeftAssign)
            }
            TokenKind::ShiftRight if self.peek_kind_is(1, &TokenKind::Assign) => {
                Some(AssignmentOperator::ShiftRightAssign)
            }
            TokenKind::UShiftRight if self.peek_kind_is(1, &TokenKind::Assign) => {
                Some(AssignmentOperator::UnsignedShiftRightAssign)
            }
            TokenKind::Assign => Some(AssignmentOperator::Assign),
            TokenKind::PlusAssign => Some(AssignmentOperator::AddAssign),
            TokenKind::MinusAssign => Some(AssignmentOperator::SubtractAssign),
            TokenKind::StarAssign => Some(AssignmentOperator::MultiplyAssign),
            TokenKind::SlashAssign => Some(AssignmentOperator::DivideAssign),
            TokenKind::PercentAssign => Some(AssignmentOperator::RemainderAssign),
            TokenKind::StarStarAssign => Some(AssignmentOperator::ExponentAssign),
            TokenKind::AmpAssign => Some(AssignmentOperator::BitAndAssign),
            TokenKind::PipeAssign => Some(AssignmentOperator::BitOrAssign),
            TokenKind::CaretAssign => Some(AssignmentOperator::BitXorAssign),
            TokenKind::NullishAssign => Some(AssignmentOperator::NullishAssign),
            _ => None,
        }
    }

    fn consume_assignment_operator(&mut self, operator: AssignmentOperator) {
        match operator {
            AssignmentOperator::ShiftLeftAssign
            | AssignmentOperator::ShiftRightAssign
            | AssignmentOperator::UnsignedShiftRightAssign => {
                self.bump();
                self.bump();
            }
            _ => {
                self.bump();
            }
        }
    }

    fn parse_conditional(&mut self, no_in: bool) -> PResult<Expr> {
        let condition = self.parse_binary(0, no_in)?;
        if !self.eat(&TokenKind::Question) {
            return Ok(condition);
        }
        let consequent = self.parse_assignment(false)?;
        self.expect(&TokenKind::Colon, "`:` in conditional expression")?;
        let alternate = self.parse_assignment(no_in)?;
        let span = span_join(condition.span, alternate.span);
        Ok(Expr {
            kind: ExprKind::Conditional {
                condition: Box::new(condition),
                consequent: Box::new(consequent),
                alternate: Box::new(alternate),
            },
            span,
        })
    }

    fn parse_binary(&mut self, min_precedence: u8, no_in: bool) -> PResult<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            if matches!(self.current_kind(), TokenKind::EqEq) {
                return Err(ParseError::coded("E2001", Vec::new(), self.current_span()));
            }
            if matches!(self.current_kind(), TokenKind::NotEq) {
                return Err(ParseError::coded("E2002", Vec::new(), self.current_span()));
            }
            // A shift token immediately followed by `=` is the two-token
            // spelling of a compound assignment (`<<=`, `>>=`, `>>>=`), not
            // a binary shift whose right operand starts with `=`. Leave it
            // for parse_assignment to consume.
            if matches!(
                self.current_kind(),
                TokenKind::ShiftLeft | TokenKind::ShiftRight | TokenKind::UShiftRight
            ) && self.peek_kind_is(1, &TokenKind::Assign)
            {
                break;
            }
            let Some((operator, precedence)) = self.binary_operator(no_in) else {
                break;
            };
            if precedence < min_precedence {
                break;
            }
            self.bump();
            // `**` is right-associative; all other supported binary operators
            // in this loop are left-associative.
            let next_min = if operator == BinaryOrLogical::Binary(BinaryOperator::Exponent) {
                precedence
            } else {
                precedence + 1
            };
            let right = self.parse_binary(next_min, no_in)?;
            let span = span_join(left.span, right.span);
            left = match operator {
                BinaryOrLogical::Binary(operator) => Expr {
                    kind: ExprKind::Binary { operator, left: Box::new(left), right: Box::new(right) },
                    span,
                },
                BinaryOrLogical::Logical(operator) => Expr {
                    kind: ExprKind::Logical { operator, left: Box::new(left), right: Box::new(right) },
                    span,
                },
            };
        }
        Ok(left)
    }

    fn binary_operator(&self, no_in: bool) -> Option<(BinaryOrLogical, u8)> {
        let result = match self.current_kind() {
            TokenKind::Nullish => (BinaryOrLogical::Logical(LogicalOperator::NullishCoalescing), 4),
            TokenKind::OrOr => (BinaryOrLogical::Logical(LogicalOperator::Or), 5),
            TokenKind::AndAnd => (BinaryOrLogical::Logical(LogicalOperator::And), 6),
            TokenKind::Pipe => (BinaryOrLogical::Binary(BinaryOperator::BitOr), 7),
            TokenKind::Caret => (BinaryOrLogical::Binary(BinaryOperator::BitXor), 8),
            TokenKind::Amp => (BinaryOrLogical::Binary(BinaryOperator::BitAnd), 9),
            TokenKind::StrictEq => (BinaryOrLogical::Binary(BinaryOperator::StrictEqual), 10),
            TokenKind::StrictNotEq => {
                (BinaryOrLogical::Binary(BinaryOperator::StrictNotEqual), 10)
            }
            TokenKind::Lt => (BinaryOrLogical::Binary(BinaryOperator::LessThan), 11),
            TokenKind::LtEq => (BinaryOrLogical::Binary(BinaryOperator::LessThanOrEqual), 11),
            TokenKind::Gt => (BinaryOrLogical::Binary(BinaryOperator::GreaterThan), 11),
            TokenKind::GtEq => (BinaryOrLogical::Binary(BinaryOperator::GreaterThanOrEqual), 11),
            TokenKind::Instanceof => (BinaryOrLogical::Binary(BinaryOperator::InstanceOf), 11),
            TokenKind::In if !no_in => (BinaryOrLogical::Binary(BinaryOperator::In), 11),
            TokenKind::ShiftLeft => (BinaryOrLogical::Binary(BinaryOperator::ShiftLeft), 12),
            TokenKind::ShiftRight => (BinaryOrLogical::Binary(BinaryOperator::ShiftRight), 12),
            TokenKind::UShiftRight => {
                (BinaryOrLogical::Binary(BinaryOperator::UnsignedShiftRight), 12)
            }
            TokenKind::Plus => (BinaryOrLogical::Binary(BinaryOperator::Add), 13),
            TokenKind::Minus => (BinaryOrLogical::Binary(BinaryOperator::Subtract), 13),
            TokenKind::Star => (BinaryOrLogical::Binary(BinaryOperator::Multiply), 14),
            TokenKind::Slash => (BinaryOrLogical::Binary(BinaryOperator::Divide), 14),
            TokenKind::Percent => (BinaryOrLogical::Binary(BinaryOperator::Remainder), 14),
            TokenKind::StarStar => (BinaryOrLogical::Binary(BinaryOperator::Exponent), 15),
            _ => return None,
        };
        Some(result)
    }

    fn parse_unary(&mut self) -> PResult<Expr> {
        let start = self.current_span();
        let operator = match self.current_kind() {
            TokenKind::PlusPlus => Some((true, UpdateOperator::Increment)),
            TokenKind::MinusMinus => Some((true, UpdateOperator::Decrement)),
            _ => None,
        };
        if let Some((_, update)) = operator {
            self.bump();
            let argument = self.parse_unary()?;
            let span = span_join(start, argument.span);
            return Ok(Expr {
                kind: ExprKind::Update { operator: update, argument: Box::new(argument), prefix: true },
                span,
            });
        }

        // Prefix `&` / `*` (Phase 9): address-of and dereference.
        // They parse everywhere; the checker confines them to
        // `unsafe {}` blocks.
        if self.at(&TokenKind::Amp) {
            self.bump();
            let argument = self.parse_unary()?;
            let span = span_join(start, argument.span);
            return Ok(Expr { kind: ExprKind::AddressOf(Box::new(argument)), span });
        }
        if self.at(&TokenKind::Star) {
            self.bump();
            let argument = self.parse_unary()?;
            let span = span_join(start, argument.span);
            return Ok(Expr { kind: ExprKind::Deref(Box::new(argument)), span });
        }

        let unary = match self.current_kind() {
            TokenKind::Minus => Some(UnaryOperator::Negate),
            TokenKind::Plus => Some(UnaryOperator::Positive),
            TokenKind::Bang => Some(UnaryOperator::Not),
            TokenKind::Tilde => Some(UnaryOperator::BitNot),
            TokenKind::Typeof => Some(UnaryOperator::TypeOf),
            TokenKind::Await => Some(UnaryOperator::Await),
            TokenKind::Ident(name) if name == "void" => Some(UnaryOperator::Void),
            TokenKind::Ident(name) if name == "delete" => Some(UnaryOperator::Delete),
            _ => None,
        };
        if let Some(operator) = unary {
            self.bump();
            let argument = self.parse_unary()?;
            let span = span_join(start, argument.span);
            return Ok(Expr {
                kind: ExprKind::Unary { operator, argument: Box::new(argument) },
                span,
            });
        }

        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let mut expr = if self.at(&TokenKind::New) {
            self.parse_new()?
        } else {
            self.parse_primary()?
        };
        expr = self.parse_suffixes(expr, true)?;

        let update = match self.current_kind() {
            TokenKind::PlusPlus if !self.current().newline_before => Some(UpdateOperator::Increment),
            TokenKind::MinusMinus if !self.current().newline_before => Some(UpdateOperator::Decrement),
            _ => None,
        };
        if let Some(operator) = update {
            let end = self.bump().span;
            let span = span_join(expr.span, end);
            expr = Expr {
                kind: ExprKind::Update { operator, argument: Box::new(expr), prefix: false },
                span,
            };
        }
        Ok(expr)
    }

    fn parse_new(&mut self) -> PResult<Expr> {
        let start = self.expect(&TokenKind::New, "`new`")?.span;
        let (callee, mut type_args) = if self.at(&TokenKind::New) {
            let nested = self.parse_new()?;
            (nested, Vec::new())
        } else {
            let primary = self.parse_primary()?;
            self.parse_member_target(primary)?
        };
        let arguments = if self.at(&TokenKind::LParen) {
            Some(self.parse_arguments()?)
        } else {
            None
        };
        let end = self.previous_span().unwrap_or(start);
        let _ = &mut type_args;
        Ok(Expr {
            kind: ExprKind::New { callee: Box::new(callee), type_args, arguments },
            span: span_join(start, end),
        })
    }

    /// Parses member/index suffixes for a `new` callee (no calls). A generic
    /// argument list directly before the constructor invocation is captured.
    fn parse_member_target(&mut self, mut expr: Expr) -> PResult<(Expr, Vec<TypeExpr>)> {
        loop {
            if self.eat(&TokenKind::Dot) {
                if let Some(index) = self.try_parse_tuple_index()? {
                    let span = span_join(expr.span, index.span);
                    expr = Expr {
                        kind: ExprKind::Member {
                            object: Box::new(expr),
                            property: MemberProperty::Computed(Box::new(index)),
                            optional: false,
                        },
                        span,
                    };
                    continue;
                }
                let property = self.parse_member_ident()?;
                let span = span_join(expr.span, property.span);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        property: MemberProperty::Identifier(property),
                        optional: false,
                    },
                    span,
                };
                continue;
            }
            if self.eat(&TokenKind::LBracket) {
                let index = self.parse_expression()?;
                let close = self.expect(&TokenKind::RBracket, "`]` after index")?.span;
                let span = span_join(expr.span, close);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        property: MemberProperty::Computed(Box::new(index)),
                        optional: false,
                    },
                    span,
                };
                continue;
            }
            if self.at(&TokenKind::Lt) {
                let checkpoint = self.checkpoint();
                match self.parse_type_args() {
                    Ok(args) => return Ok((expr, args)),
                    Err(_) => {
                        self.restore(checkpoint);
                        return Ok((expr, Vec::new()));
                    }
                }
            }
            return Ok((expr, Vec::new()));
        }
    }

    /// After a `.`, an integer literal is a tuple index (`pair.0`).
    fn try_parse_tuple_index(&mut self) -> PResult<Option<Expr>> {
        if let TokenKind::IntLit(text) = self.current_kind().clone() {
            let token = self.bump();
            return Ok(Some(Expr {
                kind: ExprKind::Literal(Literal::Int(text)),
                span: token.span,
            }));
        }
        Ok(None)
    }

    fn parse_suffixes(&mut self, mut expr: Expr, allow_calls: bool) -> PResult<Expr> {
        loop {
            if self.eat(&TokenKind::Dot) {
                if let Some(index) = self.try_parse_tuple_index()? {
                    let span = span_join(expr.span, index.span);
                    expr = Expr {
                        kind: ExprKind::Member {
                            object: Box::new(expr),
                            property: MemberProperty::Computed(Box::new(index)),
                            optional: false,
                        },
                        span,
                    };
                    continue;
                }
                let property = self.parse_member_ident()?;
                let span = span_join(expr.span, property.span);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        property: MemberProperty::Identifier(property),
                        optional: false,
                    },
                    span,
                };
                continue;
            }

            if self.at(&TokenKind::OptionalChain) {
                self.bump();
                if allow_calls && self.at(&TokenKind::LParen) {
                    let (arguments, end) = self.parse_arguments_with_end()?;
                    let span = span_join(expr.span, end);
                    expr = Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(expr),
                            type_args: Vec::new(),
                            arguments,
                            optional: true,
                        },
                        span,
                    };
                    continue;
                }
                if self.eat(&TokenKind::LBracket) {
                    let index = self.parse_expression()?;
                    let close = self.expect(&TokenKind::RBracket, "`]` after optional index")?.span;
                    let span = span_join(expr.span, close);
                    expr = Expr {
                        kind: ExprKind::Member {
                            object: Box::new(expr),
                            property: MemberProperty::Computed(Box::new(index)),
                            optional: true,
                        },
                        span,
                    };
                    continue;
                }
                let property = self.parse_member_ident()?;
                let span = span_join(expr.span, property.span);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        property: MemberProperty::Identifier(property),
                        optional: true,
                    },
                    span,
                };
                continue;
            }

            if self.eat(&TokenKind::LBracket) {
                let index = self.parse_expression()?;
                let close = self.expect(&TokenKind::RBracket, "`]` after index")?.span;
                let span = span_join(expr.span, close);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        property: MemberProperty::Computed(Box::new(index)),
                        optional: false,
                    },
                    span,
                };
                continue;
            }

            if allow_calls && self.at(&TokenKind::LParen) {
                let (arguments, end) = self.parse_arguments_with_end()?;
                let span = span_join(expr.span, end);
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        type_args: Vec::new(),
                        arguments,
                        optional: false,
                    },
                    span,
                };
                continue;
            }

            if allow_calls && self.at(&TokenKind::Lt) {
                // Possible generic call, e.g. `JSON.parse<User>(text)`. This
                // is speculative because `<` is also comparison.
                let checkpoint = self.checkpoint();
                match self.parse_type_args() {
                    Ok(type_args) if self.at(&TokenKind::LParen) => {
                        let (arguments, end) = self.parse_arguments_with_end()?;
                        let span = span_join(expr.span, end);
                        expr = Expr {
                            kind: ExprKind::Call {
                                callee: Box::new(expr),
                                type_args,
                                arguments,
                                optional: false,
                            },
                            span,
                        };
                        continue;
                    }
                    _ => {
                        self.restore(checkpoint);
                    }
                }
            }

            break;
        }
        Ok(expr)
    }

    fn parse_arguments(&mut self) -> PResult<Vec<CallArgument>> {
        Ok(self.parse_arguments_with_end()?.0)
    }

    fn parse_arguments_with_end(&mut self) -> PResult<(Vec<CallArgument>, Span)> {
        self.expect(&TokenKind::LParen, "`(` before arguments")?;
        let mut arguments = Vec::new();
        if let Some(close) = self.eat_span(&TokenKind::RParen) {
            return Ok((arguments, close));
        }
        loop {
            if self.eat(&TokenKind::Spread) {
                let value = self.parse_assignment(false)?;
                arguments.push(CallArgument::Spread(value));
            } else {
                arguments.push(CallArgument::Expression(self.parse_assignment(false)?));
            }
            if self.eat(&TokenKind::Comma) {
                if let Some(close) = self.eat_span(&TokenKind::RParen) {
                    return Ok((arguments, close));
                }
                continue;
            }
            let close = self.expect(&TokenKind::RParen, "`)` after arguments")?.span;
            return Ok((arguments, close));
        }
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        let token = self.current().clone();
        let start = token.span;
        match token.kind {
            TokenKind::IntLit(value) => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::Int(value)), start))
            }
            TokenKind::FloatLit(value) => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::Float(value)), start))
            }
            TokenKind::StringLit(value) => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::String(value)), start))
            }
            TokenKind::True => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::Bool(true)), start))
            }
            TokenKind::False => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::Bool(false)), start))
            }
            TokenKind::Null => {
                self.bump();
                Ok(self.expr(ExprKind::Literal(Literal::Null), start))
            }
            TokenKind::This => {
                self.bump();
                Ok(self.expr(ExprKind::This, start))
            }
            TokenKind::Ident(_) => {
                let ident = self.parse_ident()?;
                let span = ident.span;
                Ok(Expr { kind: ExprKind::Identifier(ident), span })
            }
            TokenKind::Async if self.peek_is_function() => {
                let function = self.parse_function(true, false, false)?;
                let span = function.span;
                Ok(Expr { kind: ExprKind::Function(Box::new(function)), span })
            }
            TokenKind::Async => {
                // An async arrow was normally recognized by parse_assignment;
                // this fallback covers parenthesized/member contexts.
                if let Some(arrow) = self.try_parse_arrow()? {
                    Ok(arrow)
                } else {
                    self.bump();
                    Ok(self.expr(
                        ExprKind::Identifier(Ident { name: "async".to_string(), span: start }),
                        start,
                    ))
                }
            }
            TokenKind::Function => {
                let function = self.parse_function(false, false, false)?;
                let span = function.span;
                Ok(Expr { kind: ExprKind::Function(Box::new(function)), span })
            }
            TokenKind::LParen => {
                self.bump();
                let expression = self.parse_expression()?;
                self.expect(&TokenKind::RParen, "`)` after parenthesized expression")?;
                Ok(expression)
            }
            TokenKind::LBracket => self.parse_array_literal(),
            TokenKind::LBrace => self.parse_object_literal(),
            TokenKind::TemplateTail(text) => {
                self.bump();
                Ok(self.expr(
                    ExprKind::Template { parts: vec![text], expressions: Vec::new() },
                    start,
                ))
            }
            TokenKind::TemplateHead(_) => self.parse_template_literal(),
            TokenKind::Class => Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: "class expressions are not supported; declare a named class".to_string(),
                span: start,
            }),
            TokenKind::Super => {
                self.bump();
                Ok(self.expr(ExprKind::Super, start))
            }
            _ => Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: format!("expected an expression, found {}", describe_kind(self.current_kind())),
                span: start,
            }),
        }
    }

    fn parse_template_literal(&mut self) -> PResult<Expr> {
        let first = self.bump();
        let TokenKind::TemplateHead(text) = first.kind else {
            return Err(self.error_here("expected a template literal"));
        };
        let start = first.span;
        let mut parts = vec![text];
        let mut expressions = Vec::new();
        loop {
            self.expect(&TokenKind::TemplateSubStart, "`${` in template literal")?;
            expressions.push(self.parse_assignment(false)?);
            self.expect(&TokenKind::TemplateSubEnd, "`}` after template substitution")?;
            let chunk = self.bump();
            match chunk.kind {
                TokenKind::TemplateMiddle(text) => {
                    parts.push(text);
                }
                TokenKind::TemplateTail(text) => {
                    parts.push(text);
                    let span = span_join(start, chunk.span);
                    return Ok(Expr { kind: ExprKind::Template { parts, expressions }, span });
                }
                _ => {
                    return Err(ParseError {
                        code: "E2000", args: Vec::new(), help: None, note: None,
                        message: "unterminated template literal".to_string(),
                        span: chunk.span,
                    })
                }
            }
        }
    }

    fn parse_array_literal(&mut self) -> PResult<Expr> {
        let start = self.expect(&TokenKind::LBracket, "`[`")?.span;
        let mut elements = Vec::new();
        if let Some(close) = self.eat_span(&TokenKind::RBracket) {
            return Ok(Expr { kind: ExprKind::Array(elements), span: span_join(start, close) });
        }
        loop {
            if self.at(&TokenKind::Comma) {
                return Err(ParseError {
                    code: "E2000", args: Vec::new(), help: None, note: None,
                    message: "array holes are not supported in ErisScript; use a `T?` element type for absent values".to_string(),
                    span: self.current_span(),
                });
            }
            if self.eat(&TokenKind::Spread) {
                elements.push(ArrayElement::Spread(self.parse_assignment(false)?));
            } else {
                elements.push(ArrayElement::Expression(self.parse_assignment(false)?));
            }
            if self.eat(&TokenKind::Comma) {
                if let Some(close) = self.eat_span(&TokenKind::RBracket) {
                    return Ok(Expr { kind: ExprKind::Array(elements), span: span_join(start, close) });
                }
                continue;
            }
            let close = self.expect(&TokenKind::RBracket, "`]` after array literal")?.span;
            return Ok(Expr { kind: ExprKind::Array(elements), span: span_join(start, close) });
        }
    }

    fn parse_object_literal(&mut self) -> PResult<Expr> {
        let start = self.expect(&TokenKind::LBrace, "`{`")?.span;
        let mut properties = Vec::new();
        if let Some(close) = self.eat_span(&TokenKind::RBrace) {
            return Ok(Expr { kind: ExprKind::Object(properties), span: span_join(start, close) });
        }

        loop {
            if self.eat(&TokenKind::Spread) {
                let value = self.parse_assignment(false)?;
                properties.push(ObjectProperty::Spread(value));
            } else if self.at(&TokenKind::Async)
                && self.object_method_ahead(1)
            {
                self.bump(); // async
                let (key, _) = self.parse_object_key()?;
                let function = self.parse_method_function(key.clone(), true)?;
                properties.push(ObjectProperty::Method { key, function });
            } else {
                let (key, shorthand) = self.parse_object_key()?;
                if self.at(&TokenKind::LParen) {
                    let function = self.parse_method_function(key.clone(), false)?;
                    properties.push(ObjectProperty::Method { key, function });
                } else if self.eat(&TokenKind::Colon) {
                    let value = self.parse_assignment(false)?;
                    properties.push(ObjectProperty::KeyValue { key, value });
                } else if let Some(ident) = shorthand {
                    if self.at(&TokenKind::Assign) {
                        return Err(ParseError {
                            code: "E2000", args: Vec::new(), help: None, note: None,
                            message: "object shorthand defaults are only available with destructuring, which lands in Phase 6".to_string(),
                            span: self.current_span(),
                        });
                    }
                    properties.push(ObjectProperty::Shorthand(ident));
                } else {
                    return Err(self.error_here("expected `:` or `(` after object key"));
                }
            }

            if self.eat(&TokenKind::Comma) {
                if let Some(close) = self.eat_span(&TokenKind::RBrace) {
                    return Ok(Expr {
                        kind: ExprKind::Object(properties),
                        span: span_join(start, close),
                    });
                }
                continue;
            }
            let close = self.expect(&TokenKind::RBrace, "`}` after object literal")?.span;
            return Ok(Expr { kind: ExprKind::Object(properties), span: span_join(start, close) });
        }
    }

    fn object_method_ahead(&self, offset: usize) -> bool {
        // async <identifier|string|number> `(`
        let Some(key_token) = self.tokens.get(self.pos + offset) else {
            return false;
        };
        if !matches!(
            key_token.kind,
            TokenKind::Ident(_) | TokenKind::StringLit(_) | TokenKind::IntLit(_) | TokenKind::FloatLit(_)
        ) {
            return false;
        }
        self.peek_kind_is(offset + 1, &TokenKind::LParen)
    }

    fn parse_object_key(&mut self) -> PResult<(ObjectKey, Option<Ident>)> {
        let token = self.current().clone();
        match token.kind {
            TokenKind::LBracket => {
                self.bump();
                let expression = self.parse_expression()?;
                self.expect(&TokenKind::RBracket, "`]` after computed object key")?;
                Ok((ObjectKey::Computed(Box::new(expression)), None))
            }
            TokenKind::StringLit(value) => {
                self.bump();
                Ok((ObjectKey::String(value, token.span), None))
            }
            TokenKind::IntLit(value) | TokenKind::FloatLit(value) => {
                self.bump();
                Ok((ObjectKey::Number(value, token.span), None))
            }
            _ => {
                let Some(name) = token_property_name(&token.kind) else {
                    return Err(self.error_here("expected an object key"));
                };
                self.bump();
                let ident = Ident { name: name.clone(), span: token.span };
                Ok((ObjectKey::Identifier(name, token.span), Some(ident)))
            }
        }
    }

    fn parse_method_function(&mut self, key: ObjectKey, is_async: bool) -> PResult<Function> {
        let start = self.current_span();
        let name = match &key {
            ObjectKey::Identifier(name, span) => Some(Ident { name: name.clone(), span: *span }),
            _ => None,
        };
        let params = self.parse_params()?;
        let return_type = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let (body, body_span) = self.parse_block_statements()?;
        Ok(Function {
            name,
            type_params: Vec::new(),
            params,
            return_type,
            body,
            is_async,
            is_native: false,
            span: span_join(start, body_span),
        })
    }

    fn try_parse_arrow(&mut self) -> PResult<Option<Expr>> {
        let start = self.current_span();

        // `async => ...`: here `async` is the sole parameter name.
        if self.at(&TokenKind::Async) && self.peek_kind_is(1, &TokenKind::Arrow) {
            let name = Ident { name: "async".to_string(), span: start };
            self.bump();
            self.bump();
            return self.finish_arrow(vec![param_from_ident(name)], None, false, start).map(Some);
        }

        // Async single-parameter arrow: `async x => ...`.
        if self.at(&TokenKind::Async)
            && matches!(self.peek_kind(1), Some(TokenKind::Ident(_)))
            && self.peek_kind_is(2, &TokenKind::Arrow)
        {
            self.bump();
            let name = self.parse_ident()?;
            self.bump(); // =>
            return self.finish_arrow(vec![param_from_ident(name)], None, true, start).map(Some);
        }

        // Async parenthesized arrow: `async (...) => ...`.
        if self.at(&TokenKind::Async) && self.peek_kind_is(1, &TokenKind::LParen) {
            let checkpoint = self.checkpoint();
            self.bump();
            match self.try_parse_parenthesized_arrow(true, start) {
                Ok(Some(expr)) => return Ok(Some(expr)),
                Ok(None) => self.restore(checkpoint),
                Err(_) => self.restore(checkpoint),
            }
            return Ok(None);
        }

        // Single identifier: `x => ...`.
        if matches!(self.current_kind(), TokenKind::Ident(_)) && self.peek_kind_is(1, &TokenKind::Arrow) {
            let name = self.parse_ident()?;
            self.bump(); // =>
            return self.finish_arrow(vec![param_from_ident(name)], None, false, start).map(Some);
        }

        // Parenthesized parameters require backtracking because the same
        // opening token also starts a parenthesized expression.
        if self.at(&TokenKind::LParen) {
            let checkpoint = self.checkpoint();
            match self.try_parse_parenthesized_arrow(false, start) {
                Ok(Some(expr)) => return Ok(Some(expr)),
                Ok(None) => {
                    self.restore(checkpoint);
                    return Ok(None);
                }
                Err(_) => {
                    self.restore(checkpoint);
                    return Ok(None);
                }
            }
        }

        Ok(None)
    }

    fn try_parse_parenthesized_arrow(
        &mut self,
        is_async: bool,
        start: Span,
    ) -> PResult<Option<Expr>> {
        let params = self.parse_params()?;
        let return_type = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        if !self.eat(&TokenKind::Arrow) {
            return Ok(None);
        }
        self.finish_arrow(params, return_type, is_async, start).map(Some)
    }

    fn finish_arrow(
        &mut self,
        params: Vec<Param>,
        return_type: Option<TypeExpr>,
        is_async: bool,
        start: Span,
    ) -> PResult<Expr> {
        if self.at(&TokenKind::LBrace) {
            let (body, body_span) = self.parse_block_statements()?;
            return Ok(Expr {
                kind: ExprKind::ArrowFunction {
                    params,
                    return_type,
                    body: ArrowBody::Block(body),
                    is_async,
                },
                span: span_join(start, body_span),
            });
        }
        let expression = self.parse_assignment(false)?;
        let span = span_join(start, expression.span);
        Ok(Expr {
            kind: ExprKind::ArrowFunction {
                params,
                return_type,
                body: ArrowBody::Expression(Box::new(expression)),
                is_async,
            },
            span,
        })
    }

    fn parse_type(&mut self) -> PResult<TypeExpr> {
        // A leading `|` is allowed in union types (the style TS uses
        // for multi-line unions in aliases).
        self.eat(&TokenKind::Pipe);
        let first = self.parse_type_postfix()?;
        if !self.at(&TokenKind::Pipe) {
            return Ok(first);
        }
        let mut types = vec![first];
        while self.eat(&TokenKind::Pipe) {
            types.push(self.parse_type_postfix()?);
        }
        let span = span_join(types[0].span, types.last().unwrap().span);
        Ok(TypeExpr { kind: TypeExprKind::Union(types), span })
    }

    fn parse_type_postfix(&mut self) -> PResult<TypeExpr> {
        let mut ty = self.parse_type_primary()?;
        loop {
            if self.at(&TokenKind::LBracket) && self.peek_kind_is(1, &TokenKind::RBracket) {
                self.bump();
                let close = self.bump().span;
                let old_span = ty.span;
                ty = TypeExpr {
                    kind: TypeExprKind::Array(Box::new(ty)),
                    span: span_join(old_span, close),
                };
                continue;
            }
            if self.eat(&TokenKind::Question) {
                let end = self.previous_span().unwrap_or(ty.span);
                let old_span = ty.span;
                ty = TypeExpr {
                    kind: TypeExprKind::Nullable(Box::new(ty)),
                    span: span_join(old_span, end),
                };
                continue;
            }
            break;
        }
        Ok(ty)
    }

    fn parse_type_primary(&mut self) -> PResult<TypeExpr> {
        let token = self.current().clone();
        let start = token.span;
        match token.kind {
            TokenKind::StringLit(value) => {
                self.bump();
                Ok(TypeExpr {
                    kind: TypeExprKind::Literal(Literal::String(value)),
                    span: start,
                })
            }
            TokenKind::True | TokenKind::False => {
                let value = matches!(token.kind, TokenKind::True);
                self.bump();
                Ok(TypeExpr {
                    kind: TypeExprKind::Literal(Literal::Bool(value)),
                    span: start,
                })
            }
            TokenKind::IntLit(value) => {
                self.bump();
                Ok(TypeExpr {
                    kind: TypeExprKind::Literal(Literal::Int(value)),
                    span: start,
                })
            }
            TokenKind::LBracket => {
                self.bump();
                let mut types = Vec::new();
                if !self.at(&TokenKind::RBracket) {
                    loop {
                        types.push(self.parse_type()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        if self.at(&TokenKind::RBracket) {
                            break;
                        }
                    }
                }
                let close = self.expect(&TokenKind::RBracket, "`]` after tuple type")?.span;
                Ok(TypeExpr { kind: TypeExprKind::Tuple(types), span: span_join(start, close) })
            }
            TokenKind::LBrace => self.parse_object_type(),
            TokenKind::LParen => self.parse_parenthesized_or_function_type(),
            TokenKind::Ident(_) | TokenKind::Type => {
                let mut name = if matches!(token.kind, TokenKind::Ident(_)) {
                    self.parse_ident()?.name
                } else {
                    self.bump();
                    "type".to_string()
                };
                // Permit qualified names such as `std.Foo` in annotations.
                while self.eat(&TokenKind::Dot) {
                    let segment = self.parse_ident()?;
                    name.push('.');
                    name.push_str(&segment.name);
                }
                let args = if self.at(&TokenKind::Lt) {
                    self.parse_type_args()?
                } else {
                    Vec::new()
                };
                let end = self.previous_span().unwrap_or(start);
                Ok(TypeExpr {
                    kind: TypeExprKind::Named { name, args },
                    span: span_join(start, end),
                })
            }
            _ => Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: format!("expected a type, found {}", describe_kind(self.current_kind())),
                span: start,
            }),
        }
    }

    fn parse_object_type(&mut self) -> PResult<TypeExpr> {
        let start = self.expect(&TokenKind::LBrace, "`{`")?.span;
        let mut members = Vec::new();
        if let Some(close) = self.eat_span(&TokenKind::RBrace) {
            return Ok(TypeExpr { kind: TypeExprKind::Object(members), span: span_join(start, close) });
        }
        loop {
            let member_start = self.current_span();
            let name_token = self.current().clone();
            let name = match name_token.kind {
                TokenKind::StringLit(value) => {
                    self.bump();
                    value
                }
                _ => {
                    let Some(name) = token_property_name(&name_token.kind) else {
                        return Err(self.error_here("expected an object type member name"));
                    };
                    self.bump();
                    name
                }
            };
            let optional = self.eat(&TokenKind::Question);
            self.expect(&TokenKind::Colon, "`:` after object type member")?;
            let ty = self.parse_type()?;
            let span = span_join(member_start, ty.span);
            members.push(ObjectTypeMember { name, optional, ty, span });

            if self.eat(&TokenKind::Comma) || self.eat(&TokenKind::Semicolon) {
                if let Some(close) = self.eat_span(&TokenKind::RBrace) {
                    return Ok(TypeExpr {
                        kind: TypeExprKind::Object(members),
                        span: span_join(start, close),
                    });
                }
                continue;
            }
            if self.current().newline_before && !self.at(&TokenKind::RBrace) {
                continue;
            }
            let close = self.expect(&TokenKind::RBrace, "`}` after object type")?.span;
            return Ok(TypeExpr {
                kind: TypeExprKind::Object(members),
                span: span_join(start, close),
            });
        }
    }

    fn parse_parenthesized_or_function_type(&mut self) -> PResult<TypeExpr> {
        let checkpoint = self.checkpoint();
        let start = self.current_span();
        let parsed = (|| -> PResult<TypeExpr> {
            self.expect(&TokenKind::LParen, "`(`")?;
            let mut params: Vec<FunctionTypeParam> = Vec::new();
            if !self.at(&TokenKind::RParen) {
                loop {
                    // A parameter is either `name: Type` or a bare `Type`.
                    let param = if matches!(self.current_kind(), TokenKind::Ident(_))
                        && self.peek_kind_is(1, &TokenKind::Colon)
                    {
                        let name = self.parse_ident()?;
                        self.bump(); // :
                        let ty = self.parse_type()?;
                        FunctionTypeParam { name: Some(name), ty }
                    } else {
                        let ty = self.parse_type()?;
                        FunctionTypeParam { name: None, ty }
                    };
                    params.push(param);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect(&TokenKind::RParen, "`)` in type")?;
            if self.eat(&TokenKind::Arrow) {
                let return_type = self.parse_type()?;
                let span = span_join(start, return_type.span);
                return Ok(TypeExpr {
                    kind: TypeExprKind::Function { params, return_type: Box::new(return_type) },
                    span,
                });
            }
            if params.len() == 1 && params[0].name.is_none() {
                let only = params.into_iter().next().unwrap().ty;
                return Ok(TypeExpr { kind: only.kind, span: span_join(start, only.span) });
            }
            Err(self.error_here("parenthesized type must contain one type or be a function type"))
        })();

        match parsed {
            Ok(ty) => Ok(ty),
            Err(error) => {
                // Restore before reporting so callers do not observe a partially
                // consumed token stream if they add recovery later.
                self.restore(checkpoint);
                Err(error)
            }
        }
    }

    fn parse_type_args(&mut self) -> PResult<Vec<TypeExpr>> {
        self.expect(&TokenKind::Lt, "`<` before type arguments")?;
        let mut args = Vec::new();
        loop {
            args.push(self.parse_type()?);
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.expect_gt()?;
            return Ok(args);
        }
    }

    /// Expects a generic-closing `>`. The lexer combines adjacent closers
    /// into shift tokens (`>>`, `>>>`) and may combine a closer with `=`
    /// (`>=`), so split those tokens as needed.
    fn expect_gt(&mut self) -> PResult<Token> {
        let token = self.current().clone();
        match token.kind {
            TokenKind::Gt => Ok(self.bump()),
            TokenKind::ShiftRight => {
                self.split_current(TokenKind::Gt, TokenKind::Gt, token.span);
                Ok(self.bump())
            }
            TokenKind::UShiftRight => {
                self.split_current(
                    TokenKind::Gt,
                    TokenKind::ShiftRight,
                    token.span,
                );
                Ok(self.bump())
            }
            TokenKind::GtEq => {
                self.split_current(TokenKind::Gt, TokenKind::Assign, token.span);
                Ok(self.bump())
            }
            _ => Err(self.error_here("expected `>` after type arguments")),
        }
    }

    fn split_current(&mut self, first: TokenKind, rest: TokenKind, span: Span) {
        let newline_before = self.tokens[self.pos].newline_before;
        self.tokens[self.pos].kind = first;
        self.tokens.insert(
            self.pos + 1,
            Token { kind: rest, span, newline_before: false },
        );
        let _ = newline_before;
    }

    fn consume_statement_end(&mut self) -> PResult<()> {
        if self.eat(&TokenKind::Semicolon) {
            return Ok(());
        }
        if self.at(&TokenKind::Eof) || self.at(&TokenKind::RBrace) || self.current().newline_before {
            return Ok(());
        }
        Err(self.error_here("expected `;` or a newline between statements"))
    }

    fn parse_ident(&mut self) -> PResult<Ident> {
        let token = self.bump();
        match token.kind {
            TokenKind::Ident(name) => Ok(Ident { name, span: token.span }),
            _ => Err(ParseError::coded("E2004", Vec::new(), token.span)),
        }
    }

    fn parse_binding_ident(&mut self) -> PResult<Ident> {
        let token = self.current().clone();
        let name = match &token.kind {
            TokenKind::Ident(name) => Some(name.clone()),
            TokenKind::Async => Some("async".to_string()),
            TokenKind::Of => Some("of".to_string()),
            TokenKind::Type => Some("type".to_string()),
            TokenKind::From => Some("from".to_string()),
            TokenKind::Static => Some("static".to_string()),
            _ => None,
        };
        match name {
            Some(name) => {
                self.bump();
                Ok(Ident { name, span: token.span })
            }
            None => Err(self.error_here("expected an identifier")),
        }
    }

    /// Is the current token the plain identifier `name` (used for
    /// contextual keywords such as `implements` and `as`)?
    fn at_ident(&self, name: &str) -> bool {
        matches!(self.current_kind(), TokenKind::Ident(word) if word == name)
    }

    fn eat_ident(&mut self, name: &str) -> bool {
        if self.at_ident(name) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn parse_member_ident(&mut self) -> PResult<Ident> {
        let token = self.current().clone();
        let Some(name) = token_property_name(&token.kind) else {
            return Err(self.error_here("expected a property name after `.`"));
        };
        self.bump();
        Ok(Ident { name, span: token.span })
    }

    fn type_alias_ahead(&self) -> bool {
        // `type Name = ...`, `type Name<T> = ...`, or `type Name { ... }`.
        // A bare identifier expression named `type` remains possible when the
        // next token cannot begin an alias declaration.
        matches!(self.peek_kind(1), Some(TokenKind::Ident(_)))
    }

    fn peek_is_function(&self) -> bool {
        self.peek_kind_is(1, &TokenKind::Function)
    }

    fn checkpoint(&self) -> Checkpoint {
        Checkpoint { pos: self.pos, tokens: self.tokens.clone() }
    }

    fn restore(&mut self, checkpoint: Checkpoint) {
        self.pos = checkpoint.pos;
        self.tokens = checkpoint.tokens;
    }

    fn stmt(&self, kind: StmtKind, start: Span) -> Stmt {
        let end = self.previous_span().unwrap_or(start);
        Stmt { kind, span: span_join(start, end) }
    }

    fn expr(&self, kind: ExprKind, span: Span) -> Expr {
        Expr { kind, span }
    }

    fn error_here(&self, message: &str) -> ParseError {
        let mut error = ParseError::new(message, self.current_span());
        error.code = code_for_message(message);
        error
    }

    fn current(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| self.tokens.last().expect("token stream has EOF"))
    }

    fn current_kind(&self) -> &TokenKind {
        &self.current().kind
    }

    fn current_span(&self) -> Span {
        self.current().span
    }

    fn previous_span(&self) -> Option<Span> {
        if self.pos == 0 {
            None
        } else {
            self.tokens.get(self.pos - 1).map(|token| token.span)
        }
    }

    fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        token
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.current_kind() == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_span(&mut self, kind: &TokenKind) -> Option<Span> {
        if self.at(kind) {
            Some(self.bump().span)
        } else {
            None
        }
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> PResult<Token> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            Err(ParseError {
                code: "E2000", args: Vec::new(), help: None, note: None,
                message: format!(
                    "expected {what}, found {}",
                    describe_kind(self.current_kind())
                ),
                span: self.current_span(),
            })
        }
    }

    fn peek_kind(&self, offset: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + offset).map(|token| &token.kind)
    }

    fn peek_kind_is(&self, offset: usize, kind: &TokenKind) -> bool {
        self.peek_kind(offset) == Some(kind)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryOrLogical {
    Binary(BinaryOperator),
    Logical(LogicalOperator),
}

fn param_from_ident(name: Ident) -> Param {
    let span = name.span;
    Param {
        pattern: Pattern::Identifier(name),
        ty: None,
        default: None,
        optional: false,
        rest: false,
        span,
    }
}

fn span_join(start: Span, end: Span) -> Span {
    Span { start: start.start, end: end.end, line: start.line, col: start.col }
}

fn token_property_name(kind: &TokenKind) -> Option<String> {
    let name = match kind {
        TokenKind::Ident(name) => return Some(name.clone()),
        TokenKind::Let => "let",
        TokenKind::Const => "const",
        TokenKind::Var => "var",
        TokenKind::Function => "function",
        TokenKind::Return => "return",
        TokenKind::If => "if",
        TokenKind::Else => "else",
        TokenKind::For => "for",
        TokenKind::While => "while",
        TokenKind::Do => "do",
        TokenKind::Break => "break",
        TokenKind::Continue => "continue",
        TokenKind::Class => "class",
        TokenKind::Interface => "interface",
        TokenKind::Extends => "extends",
        TokenKind::Import => "import",
        TokenKind::Export => "export",
        TokenKind::From => "from",
        TokenKind::Async => "async",
        TokenKind::Await => "await",
        TokenKind::Try => "try",
        TokenKind::Catch => "catch",
        TokenKind::Finally => "finally",
        TokenKind::Throw => "throw",
        TokenKind::New => "new",
        TokenKind::This => "this",
        TokenKind::Super => "super",
        TokenKind::Switch => "switch",
        TokenKind::Case => "case",
        TokenKind::Default => "default",
        TokenKind::Type => "type",
        TokenKind::Of => "of",
        TokenKind::In => "in",
        TokenKind::Instanceof => "instanceof",
        TokenKind::Typeof => "typeof",
        TokenKind::Static => "static",
        TokenKind::True => "true",
        TokenKind::False => "false",
        TokenKind::Null => "null",
        _ => return None,
    };
    Some(name.to_string())
}

fn describe_kind(kind: &TokenKind) -> String {
    match kind {
        TokenKind::Ident(name) => format!("identifier `{name}`"),
        TokenKind::IntLit(value) => format!("integer literal `{value}`"),
        TokenKind::FloatLit(value) => format!("float literal `{value}`"),
        TokenKind::StringLit(_) => "a string literal".to_string(),
        TokenKind::Eof => "end of input".to_string(),
        _ => format!("`{kind:?}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(source: &str) -> Program {
        parse(source).unwrap_or_else(|errors| panic!("parse failed for {source:?}: {errors:?}"))
    }

    fn parse_err(source: &str) -> Vec<ParseError> {
        parse(source).expect_err("parse unexpectedly succeeded")
    }

    fn first_init(source: &str) -> Expr {
        let program = parse_ok(source);
        let StmtKind::VariableDeclaration(declaration) = &program.body[0].kind else {
            panic!("first statement is not a variable declaration: {:?}", program.body[0]);
        };
        declaration.declarations[0]
            .init
            .clone()
            .expect("declaration has no initializer")
    }

    fn first_type(source: &str) -> TypeExpr {
        let program = parse_ok(source);
        let StmtKind::VariableDeclaration(declaration) = &program.body[0].kind else {
            panic!("first statement is not a variable declaration: {:?}", program.body[0]);
        };
        declaration.declarations[0].ty.clone().expect("declaration has no type")
    }

    #[test]
    fn field_declaration_at_assignment_site_guides_to_class_body() {
        // `this.ccc: int = 6` inside a constructor is a declaration in
        // the wrong place; the error must point at the class body and
        // at the plain assignment form.
        let errors = parse_err(
            "class Xx { ccc: int; constructor() { this.ccc: int = 6; } }",
        );
        assert!(
            errors.iter().any(|e| e
                .message
                .contains("a field cannot be declared at the assignment site")),
            "unexpected errors: {errors:?}"
        );
        assert!(
            errors.iter().any(|e| e.message.contains("this.ccc = ...")),
            "unexpected errors: {errors:?}"
        );
        // The plain assignment form parses fine.
        parse_ok("class Xx { ccc: int; constructor() { this.ccc = 6; } }");
    }

    #[test]
    fn interface_members_accept_commas_and_semicolons() {
        // SPEC §3 writes interface members comma-separated; TS also
        // allows semicolons and newlines.
        parse_ok("interface User { name: string, score: int }");
        parse_ok("interface User { name: string; score: int; }");
        parse_ok("interface Shape { area(): int, name: string }");
        parse_ok("interface User {\n  name: string\n  score: int\n}");
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let expr = first_init("const value = 1 + 2 * 3;");
        let ExprKind::Binary { operator, left, right } = expr.kind else {
            panic!("expected a binary expression, got {:?}", expr.kind);
        };
        assert_eq!(operator, BinaryOperator::Add);
        assert!(matches!(left.kind, ExprKind::Literal(Literal::Int(ref value)) if value == "1"));
        assert!(matches!(
            right.kind,
            ExprKind::Binary { operator: BinaryOperator::Multiply, .. }
        ));
    }

    #[test]
    fn exponent_is_right_associative() {
        let expr = first_init("const value = 2 ** 3 ** 2;");
        let ExprKind::Binary { operator, right, .. } = expr.kind else {
            panic!("expected a binary expression");
        };
        assert_eq!(operator, BinaryOperator::Exponent);
        assert!(matches!(
            right.kind,
            ExprKind::Binary { operator: BinaryOperator::Exponent, .. }
        ));
    }

    #[test]
    fn typed_arrow_function() {
        let expr = first_init("const add = (a: int, b: int): int => a + b;");
        let ExprKind::ArrowFunction { params, return_type, body, is_async } = expr.kind else {
            panic!("expected an arrow function, got {:?}", expr.kind);
        };
        assert!(!is_async);
        assert_eq!(params.len(), 2);
        assert!(matches!(params[0].ty.as_ref().unwrap().kind, TypeExprKind::Named { ref name, .. } if name == "int"));
        assert!(return_type.is_some());
        assert!(matches!(body, ArrowBody::Expression(_)));
    }

    #[test]
    fn single_and_async_arrows() {
        let single = first_init("const inc = x => x + 1;");
        assert!(matches!(single.kind, ExprKind::ArrowFunction { is_async: false, .. }));

        let async_arrow = first_init("const load = async (id: int) => await fetchThing(id);");
        let ExprKind::ArrowFunction { is_async, body, .. } = async_arrow.kind else {
            panic!("expected an async arrow function");
        };
        assert!(is_async);
        let ArrowBody::Expression(body) = body else { panic!("expected expression body") };
        assert!(matches!(
            body.kind,
            ExprKind::Unary { operator: UnaryOperator::Await, .. }
        ));
    }

    #[test]
    fn template_literal_parts_and_expressions() {
        let expr = first_init("const text = `hi ${name}: ${count + 1}`;");
        let ExprKind::Template { parts, expressions } = expr.kind else {
            panic!("expected a template literal, got {:?}", expr.kind);
        };
        assert_eq!(parts, vec!["hi ".to_string(), ": ".to_string(), String::new()]);
        assert_eq!(expressions.len(), 2);
        assert!(matches!(expressions[0].kind, ExprKind::Identifier(_)));
        assert!(matches!(expressions[1].kind, ExprKind::Binary { .. }));
    }

    #[test]
    fn generic_type_with_nested_closing_tokens() {
        let ty = first_type("let lookup: Map<string, Array<Array<int>>> = makeLookup();");
        let TypeExprKind::Named { name, args } = ty.kind else {
            panic!("expected a named type, got {:?}", ty.kind);
        };
        assert_eq!(name, "Map");
        assert_eq!(args.len(), 2);
        assert!(matches!(args[1].kind, TypeExprKind::Named { ref name, .. } if name == "Array"));
    }

    #[test]
    fn nullable_union_and_array_types() {
        let ty = first_type("let value: string? | int[] | [string, bool] = null;");
        let TypeExprKind::Union(types) = ty.kind else {
            panic!("expected a union type, got {:?}", ty.kind);
        };
        assert_eq!(types.len(), 3);
        assert!(matches!(types[0].kind, TypeExprKind::Nullable(_)));
        assert!(matches!(types[1].kind, TypeExprKind::Array(_)));
        assert!(matches!(types[2].kind, TypeExprKind::Tuple(ref items) if items.len() == 2));
    }

    #[test]
    fn for_of_with_asi() {
        let program = parse_ok(
            "let total = 0\nfor (const n of nums) {\n  total += n\n}\nconsole.log(total)",
        );
        assert_eq!(program.body.len(), 3);
        assert!(matches!(program.body[1].kind, StmtKind::ForEach { kind: ForEachKind::Of, .. }));
        assert!(matches!(program.body[2].kind, StmtKind::Expression(_)));
    }

    #[test]
    fn classic_for_while_and_do_while() {
        let program = parse_ok(
            "for (let i = 0; i < 3; i++) { tick(i); } while (ready) { poll(); } do { step(); } while (running);",
        );
        assert_eq!(program.body.len(), 3);
        assert!(matches!(program.body[0].kind, StmtKind::For { .. }));
        assert!(matches!(program.body[1].kind, StmtKind::While { .. }));
        assert!(matches!(program.body[2].kind, StmtKind::DoWhile { .. }));
    }

    #[test]
    fn try_catch_finally() {
        let program = parse_ok(
            "try { risky(); } catch (error) { console.log(error); } finally { cleanup(); }",
        );
        let StmtKind::Try { handler, finalizer, .. } = &program.body[0].kind else {
            panic!("expected a try statement");
        };
        let Some(Pattern::Identifier(param)) = &handler.as_ref().unwrap().param else {
            panic!("expected an identifier catch parameter");
        };
        assert_eq!(param.name, "error");
        assert!(finalizer.is_some());
    }

    #[test]
    fn asi_separates_statements_without_semicolons() {
        let program = parse_ok("let a = 1\nlet b = 2\nfunction f(): int { return a + b }\nf()");
        assert_eq!(program.body.len(), 4);
        assert!(matches!(program.body[2].kind, StmtKind::FunctionDeclaration(_)));
    }

    #[test]
    fn var_is_rejected_with_guidance() {
        let errors = parse_err("var count = 0;");
        assert!(errors[0].message.contains("use `let` or `const`"), "{errors:?}");
    }

    #[test]
    fn loose_equality_is_rejected_with_guidance() {
        let errors = parse_err("const same = a == b;");
        assert!(errors[0].message.contains("use `===`"), "{errors:?}");

        let errors = parse_err("const different = a != b;");
        assert!(errors[0].message.contains("use `!==`"), "{errors:?}");
    }

    #[test]
    fn class_interface_and_alias_declarations_parse() {
        let program = parse_ok(
            "interface Shape { area(): float; name: string }
             class Circle implements Shape {
               radius: float = 0;
               constructor(r: float) { this.radius = r; }
               area(): float { return 3.25 * this.radius; }
               name: string = \"circle\";
               static origin(): Circle { return new Circle(0); }
             }
             type Point = { x: float, y: float };",
        );
        assert_eq!(program.body.len(), 3);
        assert!(matches!(program.body[0].kind, StmtKind::InterfaceDeclaration(_)));
        let StmtKind::ClassDeclaration(class) = &program.body[1].kind else {
            panic!("expected a class declaration");
        };
        assert_eq!(class.name.name, "Circle");
        assert_eq!(class.implements.len(), 1);
        assert_eq!(class.members.len(), 5);
        assert!(matches!(program.body[2].kind, StmtKind::TypeAliasDeclaration(_)));
    }

    #[test]
    fn inheritance_generics_and_super_parse() {
        let program = parse_ok(
            "class Stack<T> { items: T[] = []; push(v: T): void { this.items.push(v); } }
             class Animal { name: string = \"\"; constructor(n: string) { this.name = n; } }
             class Dog extends Animal { constructor(n: string) { super(n); } }",
        );
        let StmtKind::ClassDeclaration(stack) = &program.body[0].kind else {
            panic!("expected a class declaration");
        };
        assert_eq!(stack.type_params.len(), 1);
        let StmtKind::ClassDeclaration(dog) = &program.body[2].kind else {
            panic!("expected a class declaration");
        };
        assert!(dog.extends.is_some());
    }

    #[test]
    fn destructuring_switch_and_modules_parse() {
        let program = parse_ok(
            "import { helper, other as alias } from \"./util.ers\";
             import fallback from \"./fallback.ers\";
             export const [a, , b = 2, ...rest] = values;
             const { x, y: renamed, z = 3 } = point;
             function pick({ id }: Item, [first]: int[]): int { return id + first; }
             switch (a) { case 1: one(); break; case 2: two(); default: other(); }",
        );
        assert_eq!(program.imports.len(), 2);
        assert_eq!(program.imports[0].names.len(), 2);
        assert_eq!(program.imports[1].names[0].0, "default");
        assert_eq!(program.exports.len(), 3); // a, b, rest
        assert!(matches!(program.body[5].kind, StmtKind::Switch { .. }));
        // Class expressions stay rejected with a clear message.
        let errors = parse_err("const maker = class {};");
        assert!(errors[0].message.contains("class expressions"), "{errors:?}");
    }

    #[test]
    fn objects_arrays_spread_and_shorthand() {
        let expr = first_init("const user = { name, score: 100, ...extra, greet() { return this.name; } };");
        let ExprKind::Object(properties) = expr.kind else { panic!("expected object literal") };
        assert_eq!(properties.len(), 4);
        assert!(matches!(properties[0], ObjectProperty::Shorthand(_)));
        assert!(matches!(properties[2], ObjectProperty::Spread(_)));
        assert!(matches!(properties[3], ObjectProperty::Method { .. }));

        let expr = first_init("const list = [1, ...rest, 4];");
        assert!(matches!(expr.kind, ExprKind::Array(ref items) if items.len() == 3));
    }

    #[test]
    fn generic_call_new_and_optional_chain() {
        let expr = first_init("const user = JSON.parse<User>(text);");
        let ExprKind::Call { type_args, .. } = expr.kind else {
            panic!("expected a generic call, got {:?}", expr.kind);
        };
        assert_eq!(type_args.len(), 1);

        let expr = first_init("const scores = new Map<string, int>();");
        let ExprKind::New { type_args, arguments, .. } = expr.kind else {
            panic!("expected a generic new expression, got {:?}", expr.kind);
        };
        assert_eq!(type_args.len(), 2);
        assert_eq!(arguments.unwrap().len(), 0);

        let expr = first_init("const city = user?.address?.city ?? \"unknown\";");
        assert!(matches!(
            expr.kind,
            ExprKind::Logical { operator: LogicalOperator::NullishCoalescing, .. }
        ));
    }

    #[test]
    fn async_function_and_function_expression() {
        let program = parse_ok(
            "async function load(): Promise<int> { return await read(); } const save = function (value: int): void { store(value); };",
        );
        assert_eq!(program.body.len(), 2);
        let StmtKind::FunctionDeclaration(function) = &program.body[0].kind else {
            panic!("expected a function declaration");
        };
        assert!(function.is_async);
        let init = first_init("const save = function (value: int): void { store(value); };");
        assert!(matches!(init.kind, ExprKind::Function(_)));
    }

    #[test]
    fn assignment_operators_and_conditionals() {
        let expr = first_init("let value = ready ? 1 : 2;");
        assert!(matches!(expr.kind, ExprKind::Conditional { .. }));

        let program = parse_ok("let count = 0; count ??= 3; count += 2; count <<= 1;");
        assert!(matches!(
            program.body[1].kind,
            StmtKind::Expression(Expr { kind: ExprKind::Assignment { operator: AssignmentOperator::NullishAssign, .. }, .. })
        ));
        assert!(matches!(
            program.body[3].kind,
            StmtKind::Expression(Expr { kind: ExprKind::Assignment { operator: AssignmentOperator::ShiftLeftAssign, .. }, .. })
        ));
    }

    #[test]
    fn lex_errors_are_reported_as_parse_errors() {
        let errors = parse_err("const text = 'unterminated;");
        assert!(errors.iter().any(|error| error.message.contains("unterminated")));
    }
}
