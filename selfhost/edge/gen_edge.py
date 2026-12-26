#!/usr/bin/env python3
"""Generate the Stage 1 lexer edge-case corpus (exact bytes).

Run: python3 selfhost/edge/gen_edge.py
Writes .ers files next to this script; the rust-crash/ subdirectory
holds inputs on which the RUST dump tool itself fails before or
inside lexing (kept separate; the harness classifies them).
"""
import os

HERE = os.path.dirname(os.path.abspath(__file__))
CRASH = os.path.join(HERE, "rust-crash")
os.makedirs(CRASH, exist_ok=True)

FILES = {
    # --- templates -------------------------------------------------
    "tpl_nested.ers": "const s = `a${`b${c}d`}e`;\nconst t = `x${`y${`z`}w`}v`;\n",
    "tpl_empty_sub.ers": "const a = `${}`;\nconst b = `${ }`;\nconst c = `${/*c*/}`;\n",
    "tpl_braces.ers": "const a = `${ {a: 1} }`;\nconst b = `${ \"}\" }`;\nconst c = `${ \"`\" }`;\nconst d = `${ a }${ b }`;\n",
    "tpl_unterminated.ers": "const a = `abc",
    "tpl_unterm_sub.ers": "const a = `abc${x",
    "tpl_unterm_nested.ers": "const a = `abc${`def",
    "tpl_text.ers": "const a = `line1\nline2 ${x} tail`;\nconst b = `no subs`;\nconst c = ``;\n",
    # --- numbers ---------------------------------------------------
    "num_corners.ers": "0b102 0o8 0xG 1e 1e+ 1e- 1. .5 0x 0b 0o 1e999 0.5e2 0X1F 0B11 0O17 123abc 1_ 1__2 0x1p4 08 09 0.0 5. .e3 1.e3 1_000 0xFF_FF\n",
    "num_separators.ers": "1_000_000 0xFF_FF 10.55e10 1_0 0b1_0_1 0o7_7\n",
    "num_forms.ers": "0 42 3.14 1e10 1E10 1e+10 1e-10 0.5 .25 5. 0xdeadBEEF 0o777 0b101 9007199254740993 1e308 1e309\n",
    # --- strings & escapes ----------------------------------------
    "esc_all.ers": "\"a\\'b\\\"c\\\\d\\ne\\rf\\tg\\bh\\fi\\vj\\0k\\x41l\\x4\\xZZ\\u0041\\u{41}\\u{}\\u{110000}\\u{D800}\\u{10FFFF}\\q\\a\"\n",
    "esc_truncated.ers": "\"a\\x\" \"b\\u\" \"c\\u{\" \"d\\u{12\" \"e\\x4\"\n",
    "esc_continuation.ers": "\"abc\\\ndef\" 'ghi\\\njkl'\n",
    "str_unterm_dq.ers": "const s = \"abc",
    "str_unterm_sq.ers": "const s = 'abc",
    "str_newline.ers": "const s = \"abc\ndef\";\n",
    "str_quotes.ers": "'a\"b' \"c'd\" '' \"\" '\\'' \"\\\"\"\n",
    # --- comments --------------------------------------------------
    "comment_nested.ers": "/* a /* b */ c */ let x = 1; /* /* */ */ let y = 2;\n",
    "comment_forms.ers": "/**/ /***/ /*! doc */ // line\nlet x; // trailing",
    "comment_unterm.ers": "let x = 1;\n/* abc",
    "comment_unterm_nested.ers": "/* a /* b */ still open",
    # --- whitespace / line endings ---------------------------------
    "empty.ers": "",
    "ws_only.ers": "  \t \n\n  \r\n \u00a0\u2003\n",
    "comment_only.ers": "// nothing else\n",
    "crlf.ers": "let a = 1;\r\n// comment\r\nlet b = \"x\r\ny\";\r\n/* block\r\n*/ let c = `t\r\nu`;\r\n",
    "cr_only.ers": "let a = 1;\rlet b = 2;\r// c\rlet d = 3;",
    "tabs.ers": "\tlet\tx\t=\t1\t;\n",
    # --- unicode ---------------------------------------------------
    "unicode_idents.ers": "let \u5909\u6570 = 1;\nlet caf\u00e9 = 2;\nlet \u03b1\u03b2\u03b3 = 3;\nlet \u043f\u0435\u0440\u0435\u043c\u0435\u043d\u043d\u0430\u044f = 4;\nlet e\u0301 = 5;\n",
    "unicode_strings.ers": "const a = \"\U0001F600\U0001F468\u200d\U0001F469\u200d\U0001F467\";\nconst b = \"\u65e5\u672c\u8a9e\";\nconst c = `\u30c6\u30f3\u30d7\u30ec\u30fc\u30c8${x}\u3002`;\n",
    "bad_chars.ers": "@ # \u20ac \u00a3 \u00a5 \U0001F600 \\ ;\n",
    # --- operators & punctuation -----------------------------------
    "ops_all.ers": "a===b a!==b a==b a!=b a<=b a>=b a&&b a||b a??b a?.b a??=b a+=b a-=b a*=b a/=b a%=b a**=b a<<=b a>>=b a>>>=b a&=b a|=b a^=b a...b x=>y a**b a<<b a>>b a>>>b a++ a-- a+b a-b a*b a/b a%b a<b a>b a=b !a ~a a&b a|b a^b a?b:c a.b a,b; f(x)[y]{z}\n",
    "dots.ers": "1..2 a...b .5.6 1.5.6 x.y .. \n",
    "slash.ers": "a/b a/=b a / / b /re/ /= x\n",
    # --- keywords / identifiers ------------------------------------
    "keywords.ers": "let const var function return if else for while do break continue class interface extends import export default from new delete typeof instanceof in of switch case try catch finally throw async await yield static get set void this super true false null\n",
    "idents.ers": "$foo _bar a$1 _ __ $ x1 _1 $1 a_b_c\n",
    # --- misc -------------------------------------------------------
    "shebang_like.ers": "#! not a comment\nlet x = 1;\n",
    "long_line.ers": "let " + "x" * 500 + " = " + "1" * 500 + ";\n",
    "many_errors.ers": "@ \"unterm\n`tpl\n/* comment\n@ # $\n",
}

BYTE_FILES = {
    # BOM at the very start, and a BOM between tokens (U+FEFF).
    "bom.ers": b"\xef\xbb\xbflet x = 1;\n",
    "bom_mid.ers": b"let \xef\xbb\xbfx = 1;\n",
    # Raw NUL bytes: in a comment, inside a string literal, between tokens.
    "nul_bytes.ers": b"// a\x00b\nlet s = \"x\x00y\";\nlet\x00z = 1;\n",
}

CRASH_FILES = {
    # Unknown escape of a multi-byte char: the Rust lexer panics
    # (byte index not a char boundary, eris-lexer/src/lib.rs
    # lex_escape fallback). The port cannot reproduce a panic; the
    # harness classifies these as RUST-CRASH.
    "rc_escape_eacute.ers": "\"\\\u00e9\"\n".encode("utf-8"),
    "rc_escape_emoji.ers": "\"\\\U0001F600\"\n".encode("utf-8"),
    # Invalid UTF-8: the Rust dump tool's read_to_string panics
    # before lexing (the lexer contract input is a `string`).
    "rc_invalid_utf8.ers": b"// \xff\xfe\nlet x = 1;\n",
}


def main() -> None:
    for name, text in FILES.items():
        with open(os.path.join(HERE, name), "wb") as f:
            f.write(text.encode("utf-8"))
    for name, data in BYTE_FILES.items():
        with open(os.path.join(HERE, name), "wb") as f:
            f.write(data)
    for name, data in CRASH_FILES.items():
        with open(os.path.join(CRASH, name), "wb") as f:
            f.write(data)
    total = len(FILES) + len(BYTE_FILES) + len(CRASH_FILES)
    print(f"wrote {total} edge files ({len(CRASH_FILES)} rust-crash)")


if __name__ == "__main__":
    main()
