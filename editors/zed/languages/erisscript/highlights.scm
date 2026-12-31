; ErisScript highlight queries for Zed (built on the TypeScript tree-sitter grammar)
(comment) @comment
(string) @string
(template_string) @string
(number) @number

[
  "const"
  "let"
  "function"
  "async"
  "await"
  "return"
  "if"
  "else"
  "for"
  "while"
  "do"
  "switch"
  "case"
  "default"
  "break"
  "continue"
  "try"
  "catch"
  "finally"
  "throw"
  "class"
  "interface"
  "type"
  "extends"
  "implements"
  "new"
  (this)
  (super)
  "static"
  "import"
  "export"
  "from"
  "declare"
] @keyword

((identifier) @keyword
  (#any-of? @keyword "struct" "unsafe" "atomic"))

((identifier) @type.builtin
  (#any-of? @type.builtin
    "int" "int8" "int16" "int32" "int64"
    "uint8" "uint16" "uint32" "uint64"
    "float" "float32" "float64" "number"
    "bool" "string" "char" "char32"
    "void" "ptr" "cstr"))

[
  (true)
  (false)
  (null)
] @constant.builtin

(function_declaration name: (identifier) @function)
(class_declaration name: (type_identifier) @type)
(interface_declaration name: (type_identifier) @type)
(type_alias_declaration name: (type_identifier) @type)
(method_definition name: (property_identifier) @function.method)
(call_expression function: (identifier) @function)
(call_expression function: (member_expression property: (property_identifier) @function.method))
