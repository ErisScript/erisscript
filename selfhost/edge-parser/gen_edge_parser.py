#!/usr/bin/env python3
"""Generate the Phase 11 Stage 2 parser edge corpus byte-exactly.

Each file targets a parser corner: precedence, destructuring,
generics, classes, async, modules, error paths (one error per file
— the parser stops at the first parse error), ASI, and the
contextual-keyword rules. Run: python3 gen_edge_parser.py
"""
import os

HERE = os.path.dirname(os.path.abspath(__file__))

FILES = {
    "prec_chain.ers": "const v = a + b * c ** d - e / f % g;\nconst w = a << b >> c >>> d;\nconst x = a & b | c ^ d;\nconst y = a < b === c >= d !== e;\nconst z = a ?? b || c && d;\nconst u = a instanceof B && k in m;\n",
    "prec_unary.ers": "const a = - -x;\nconst b = !!y;\nconst c = typeof z;\nconst d = void 0;\nconst e = delete o.p;\nconst f = ~g + +h - -i;\nconst j = await load();\n",
    "update_forms.ers": "let i = 0;\ni++;\n++i;\ni--;\n--i;\nconst j = i++ + ++i;\n",
    "update_newline.ers": "let a = 1;\nlet b = 2;\na\n++b;\nconsole.log(a + b);\n",
    "assign_all.ers": "let x = 0;\nx += 1;\nx -= 2;\nx *= 3;\nx /= 4;\nx %= 5;\nx **= 6;\nx &= 7;\nx |= 8;\nx ^= 9;\nx <<= 10;\nx >>= 11;\nx >>>= 12;\nx ??= 13;\nx = y = z;\n",
    "assign_bad.ers": "let x = 0;\nx &&= 1;\n",
    "cond_nested.ers": "const v = a ? b : c ? d : e;\nconst w = a ? b ? c : d : e;\nlet x = 0;\nx = ready ? 1 : 2;\n",
    "arrows.ers": "const a = x => x + 1;\nconst b = (x: int): int => x * 2;\nconst c = () => 42;\nconst d = (x: int, y: int) => { return x + y; };\nconst e = async x => await g(x);\nconst f = async (x: int) => await g(x);\nconst h = async => 1;\nconst i = x => y => x + y;\nconst j = (a: int = 3, ...rest: int[]) => a;\n",
    "arrow_paren_ambiguity.ers": "const a = (x + y) * z;\nconst b = (x);\nconst c = ((x));\nconst d = (x, y);\nconst e = (x: int) => x;\nconst f = async (x);\nconst g = async(x);\n",
    "destructure.ers": "const [a, , b = 2, ...rest] = values;\nconst { x, y: renamed, z = 3, ...others } = point;\nconst [[n1, n2], { deep: [d1, { d2 }] }] = nested;\nlet [first = makeDefault()] = maybe;\n",
    "destructure_params.ers": "function pick({ id }: Item, [first]: int[]): int { return id + first; }\nfunction swap([a, b]: [int, int]): [int, int] { return [b, a]; }\ntry { risky(); } catch ({ message }) { console.log(message); }\nconst apply = ({ x = 1, y = 2 }: Point) => x + y;\n",
    "generics_calls.ers": "const u = JSON.parse<User>(text);\nconst m = new Map<string, Array<Array<int>>>();\nconst v = identity<int>(42);\nconst w = outer<string, int>(a, b);\nconst lt = a < b;\nconst gt = a > b;\nconst cmp = a < b > c;\nconst call = f<int>(1)(2);\n",
    "generics_decls.ers": "function identity<T>(value: T): T { return value; }\nclass Stack<T> { items: T[] = []; push(v: T): void { this.items.push(v); } }\ntype Pair<A, B> = [A, B];\nfunction zip<A, B>(a: A[], b: B[]): Pair<A, B>[] { return []; }\n",
    "types_all.ers": "let a: string? | int[] | [string, bool] = null;\nlet b: Map<string, Array<int>> = make();\nlet c: (x: int, y: string) => bool = f;\nlet d: (int) = 3;\nlet e: { x: float, y?: string; z: int } = make();\nlet f: \"lit\" | \"other\" | 42 | true = \"lit\";\ntype U = | A | B;\nlet g: std.Foo = make();\nlet h: int[][] = [];\nlet i: string?? = null;\nlet j: [int, string][] = [];\n",
    "types_bad_paren.ers": "let x: (int, string) = null;\n",
    "types_bad_empty.ers": "let x: = 3;\n",
    "class_all.ers": "class Animal { name: string = \"\"; static count: int = 0; constructor(n: string) { this.name = n; } speak(): string { return this.name; } static create(): Animal { return new Animal(\"x\"); } }\nclass Dog extends Animal implements Pet, Named { breed?: string; constructor(n: string) { super(n); } async fetch(): Promise<string> { return await load(); } }\nstruct Vec3 { x: float; y: float; }\n",
    "class_bad_generic_method.ers": "class Box { get<T>(): T { return this.v; } }\n",
    "class_bad_field_site.ers": "class Xx { ccc: int; constructor() { this.ccc: int = 6; } }\n",
    "interface_all.ers": "interface Shape { area(): float, name: string }\ninterface Named { name: string; }\ninterface Combo extends Shape, Named { extra?: int, run(): void; }\ninterface Empty {}\n",
    "async_all.ers": "async function load(): Promise<int> { return await read(); }\nconst save = async function (v: int): Promise<void> { await store(v); };\nconst run = async () => { await load(); };\nclass Svc { async fetch(id: int): Promise<string> { return await get(id); } }\nconst obj = { async load() { return await inner(); }, sync() { return 1; } };\n",
    "modules_all.ers": "import def from \"./a.ers\";\nimport { one, two as dos } from \"./b.ers\";\nimport def2, { three } from \"./c.ers\";\nimport \"./side.ers\";\nexport const x = 1;\nexport function f(): void {}\nexport { x as ex, f };\nexport default function main(): void {}\nexport class K {}\n",
    "modules_bad_namespace.ers": "import * as ns from \"./a.ers\";\n",
    "export_default_expr.ers": "export default 42;\n",
    "switch_all.ers": "switch (v) { case 1: one(); break; case 2: two(); default: other(); }\nswitch (w) { default: d(); case 1: a(); case 2: }\nswitch (x) {}\n",
    "for_all.ers": "for (let i = 0; i < 3; i++) { tick(i); }\nfor (const n of nums) { use(n); }\nfor (const k in obj) { use(k); }\nfor (x of ys) { use(x); }\nfor (let a = 0, b = 10; a < b; a++, b--) { step(); }\nfor (;;) { break; }\nfor (let v: int in src) { use(v); }\nfor (init(); cond(); upd()) { body(); }\n",
    "templates_nested.ers": "const s = `a ${`b ${x} c`} d`;\nconst t = `obj ${ { k: 1 }.k } end`;\nconst u = `plain`;\nconst v = `${a}${b}`;\n",
    "new_all.ers": "const a = new Foo();\nconst b = new Foo(1, 2);\nconst c = new a.b.C();\nconst d = new Foo<int>(3);\nconst e = new new Foo()();\nconst f = new Foo().bar;\nconst g = new Foo;\n",
    "optional_chains.ers": "const a = user?.address?.city ?? \"unknown\";\nconst b = arr?.[0];\nconst c = fn?.(1, 2);\nconst d = pair.0 + pair.1;\nconst e = deep?.a?.b?.c;\n",
    "objects_all.ers": "const o = { name, score: 100, ...extra, greet() { return this.name; }, async load() { return 1; }, [computed]: 2, \"str key\": 3, 42: 4, 1.5: 5 };\nconst empty = {};\nconst nested = { a: { b: { c: 1 } } };\n",
    "objects_bad_shorthand_default.ers": "const o = { x = 1 };\n",
    "stmts_misc.ers": ";\n{ let inner = 1; }\ndo { step(); } while (running)\nwhile (ready) poll();\nif (a) b(); else if (c) d(); else e();\nfor (;;) { break outer; }\nunsafe { const p = &x; const v = *p; }\ndeclare function nativeThing(x: int): int;\nthrow new Error(\"boom\");\n",
    "asi_cases.ers": "let a = 1\nlet b = 2\nfunction f(): int { return a + b }\nconst v = f()\nconsole.log(v)\nfunction g(): int {\n  return\n  42;\n}\nfor (;;) {\n  break\n  outer;\n}\n",
    "literals_all.ers": "const a = 0x1F;\nconst b = 0b101;\nconst c = 0o17;\nconst d = 1_000_000;\nconst e = 1.5e-3;\nconst f = .5;\nconst g = \"esc\\n\\t\\\"\\\\\\u{41}\";\nconst h = 'single';\nconst i = true;\nconst j = null;\n",
    "comments_in_code.ers": "const /* mid */ x = 1; // trail\n/* multi\n   line */\nfunction f(): int { /* in body */ return x; }\n",
    "deep_nest.ers": "const v = f(g(h(i(j(k(1))))));\nconst w = a.b.c.d.e.f(1).g[2].h;\nconst x = (((((1 + 2) * 3) - 4) / 5) % 6);\nconst y = { a: { b: { c: { d: [1, [2, [3, [4]]]] } } } };\n",
    "struct_contextual.ers": "let struct = 1;\nconst v = struct + 1;\nstruct Foo { a: int }\nconst f = new Foo(1);\n",
    "contextual_idents.ers": "let of = 1;\nlet type = 2;\nlet from = 3;\nlet async = 4;\nlet static = 5;\nconst total = of + type + from + async + static;\nfunction declare(): int { return 1; }\n",
    "in_operator.ers": "const has = \"x\" in obj;\nfor (const k in obj) { use(k); }\nconst v = a in b ? 1 : 2;\n",
    "shift_forms.ers": "let x = a << b;\nx <<= 2;\nlet y = a >> b;\ny >>= 2;\nlet z = a >>> b;\nz >>>= 2;\nconst w = a < b << c;\n",
    "err_var.ers": "var count = 0;\n",
    "err_eqeq.ers": "const same = a == b;\n",
    "err_noteq.ers": "const different = a != b;\n",
    "err_classexpr.ers": "const maker = class {};\n",
    "err_unterminated_block.ers": "function f(): void {\n  tick();\n",
    "err_missing_paren.ers": "if (ready { go(); }\n",
    "err_let_noname.ers": "let = 3;\n",
    "err_array_hole.ers": "const xs = [1, , 2];\n",
    "err_generator.ers": "function* gen() { yield 1; }\n",
    "err_generic_funcexpr.ers": "const f = function <T>(x: T): T { return x; };\n",
    "err_try_nocatch.ers": "try { risky(); }\n",
    "err_switch_body.ers": "switch (v) { foo(); }\n",
    "err_asi_sameline.ers": "let a = 1 let b = 2;\n",
    "err_expected_expr.ers": "const x = ;\n",
    "err_bad_stmt_start.ers": "const x = 1;\n}\n",
    "empty_file.ers": "",
    "only_comment.ers": "// nothing here\n/* and\n   nothing */\n",
    "crlf_stmts.ers": "let a = 1\r\nlet b = 2\r\nconsole.log(a + b)\r\n",
}

def main() -> None:
    for name, text in FILES.items():
        with open(os.path.join(HERE, name), "wb") as fh:
            fh.write(text.encode("utf-8"))
    print(f"wrote {len(FILES)} files")

if __name__ == "__main__":
    main()
