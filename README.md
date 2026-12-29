<div align="center">

# ErisScript

**JavaScriptの構文のまま、ネイティブへ。**

[English](README.en.md) | 日本語

</div>

## 概要

ErisScript（エリスクリプト、略称 Eris）は、構文と扱い方を JavaScript に統一し、型と内部の振る舞いをネイティブ向けに設計し直した静的型付け言語です。AOT コンパイルで機械語を直接実行し、VM・JIT・JS エンジンは挟みません。既存の JS ライブラリとの互換性は持ちません。その代わり、型は全部コンパイル時に確定し、`any` は存在せず、C のライブラリをヘッダから直接呼べます。

```ts
function square(value: int): int {
  return value * value
}
console.log(square(12))  // 144
```

## 目的

- JavaScript の書きやすさを、ブラウザと JS エンジンの外へ持ち出すこと。デスクトップアプリやツール、ゲームを「JS で書いて、単一のネイティブバイナリで配る」ための言語を目指します
- JS の困るところ（暗黙の型変換、`undefined` と `null` の二重性、動的な型による最適化の阻害）は最初から捨て、速く・予測可能に動くこと
- 最終的にはコンパイラ自身も ErisScript で書く（セルフホスト）こと。言語の完成度を、その事実で証明します

## 言語仕様

| 項目 | ErisScript |
| --- | --- |
| 構文 | JavaScript そのまま（型注記は TS 風の `: 型`）。セミコロンは省略可（区切りは JS の ASI 規則）。他言語の記法は持ち込まない |
| 型 | 静的型付け。`any` / `unknown` は無い。推論で確定し、決めきれなければコンパイルエラー。型は精密名と JS 名の2つの名前を持つ（`number` ＝ `float64`、`int` ＝ `int64`） |
| 数値 | 全整数幅（`int8`〜`int128` / `uint8`〜`uint128`）、`float32/64`、`char32`。整数除算は切り捨て、桁あふれはデバッグ時に検出・リリース時はラップ（Rust 方式） |
| null | `null` のみ（`undefined` は無い）。無い場合は `T?` 型で表す。`?.` / `??` / `??=` は JS の形のまま、`T?` にだけ使える |
| class | フィールド・メソッド・コンストラクタ、`static`、継承、interface（構造的適合）、確定代入検査（未代入フィールドはコンパイルエラー） |
| struct | C レイアウト互換の値型。インライン格納・コピー意味論・参照カウントなし。C 構造体の import もこの形になる |
| ジェネリクス | 関数・クラスの単相化（使う型ごとに実体化） |
| 関数 | クロージャ（共有キャプチャ）、配列の高階メソッド（`map` / `filter` / `reduce` 他、コールバックは型付き） |
| モジュール | `import` / `export`。標準ライブラリは `std:fs` のような `std:` 指定で引く |
| エラー | `throw` / `try-catch` と `T?` のみ（Result 型は置かない）。例外は発生箇所と呼び出しスタックを持つ。コンパイルエラーはソース行＋ `^` 下線＋直し方の提示、言語切替可（`--lang ja`） |
| メモリ管理 | 参照カウント（即時解放）＋循環参照だけ小さな回収機構が自動回収。書く人は何も書かない |
| 並列 | `async` / `await` のまま、ランタイムが複数コアで実行する。タスクを跨ぐ変数だけ自動で競合から守られる |
| C 互換 | C ヘッダを直接 import（libclang で解析）。ポインタ等の生操作は `unsafe {}` の中だけ。ErisScript の関数を C から呼ぶ export も可能 |

標準ライブラリ: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:regex` `std:channel`、型付きの `JSON.parse<T>`、完成した `Math`。

## 例コード

FizzBuzz:

```js
for (let i = 1; i <= 100; i++) {
  if (i % 15 === 0) {
    console.log("FizzBuzz");
  } else if (i % 3 === 0) {
    console.log("Fizz");
  } else if (i % 5 === 0) {
    console.log("Buzz");
  } else {
    console.log(i);
  }
}
```

クラスとジェネリクス:

```js
class Stack<T> {
  items: T[] = [];
  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
}

const s = new Stack<int>();
s.push(10);
s.push(20);
console.log(s.pop() ?? -1);  // 20
console.log(s.pop() ?? -1);  // 10
console.log(s.pop() ?? -1);  // -1（空なら null なので ?? で既定値）
```

配列のコールバックと例外:

```js
const nums = [1, 2, 3, 4];
const doubled = nums.map(x => x * 2);        // [2, 4, 6, 8]
const total = nums.filter(x => x > 1).reduce((a, b) => a + b, 0);  // 9

try {
  throw new Error("kaboom");
} catch (e) {
  console.log(e.message);  // kaboom
  console.log(e.stack);    // at ... (ファイル:行) の列
}
```

値型（struct）と並列（async）:

```js
struct Vec3 { x: float64; y: float64; z: float64; }

async function totalOf(n: int): int {
  let sum = 0;
  for (let i = 0; i < n; i++) { sum += i; }
  return sum;
}

const parts = await Promise.all([totalOf(100000), totalOf(200000)]);
console.log(parts[0] + parts[1]);
```

C ライブラリの import（SDL）:

```js
import { SDL_Init, SDL_CreateWindow, SDL_DestroyWindow, SDL_Quit, SDL_INIT_VIDEO } from "c:SDL.h";

unsafe {
  SDL_Init(SDL_INIT_VIDEO);
  const win = SDL_CreateWindow("hello", 100, 100, 640, 480, 0);
  // ...
  SDL_DestroyWindow(win);
  SDL_Quit();
}
```

## ベンチマーク

他言語（Rust / C / Node.js）との実行速度・コンパイル時間の実測は [BENCH.md](BENCH.md) にあります（現在は Phase 10.5 時点の計測値。`v1.0.0` セルフホスト版での再計測待ち）。

## セルフホスティング・脱 Rust（v1.0.0）

ErisScript コンパイラとランタイムコアは **完全にセルフホスト化済み** です（`v1.0.0` で Rust 製ブートストラップ `compiler/` を削除し、CI・リリースとも純 ErisScript でビルドします）。

- **ブートストラップ種**: GitHub Releases の `v0.1.1` バイナリ（以降の全リリースは ErisScript 自身でコンパイル）
- **Windows 対応**: `stage1` → `stage2` → `stage3` セルフホスト通過済み。Inno Setup インストーラ `erisscript-windows-x64-setup.exe` を配布（管理者権限不要、`%LOCALAPPDATA%\ErisScript`）
- **Linux 検証**: `stage1_nr == stage2_nr` ビット完全一致（`sha256: 76773dbf6b695d957a8fef62c48b7578c21fa24e4bf30b5a0a0a0987f6ad59e6`、`5.7M`）、Rust シンボル混入 `0`、回帰テスト `tests/cases/*.ers` **80 / 80** 完全一致
- **最適化・キャッシュ**: `-O0`〜`-O3`（`--debug` / `--release`）、`-O0` の `LLVMCodeGenLevelNone` 高速化、内容ハッシュ式ビルド `.obj` キャッシュ（`ERIS_NO_CACHE=1` で無効化、`ERIS_BUILD_CACHE` で保存先変更）
  - Windows 11 セルフホスト実測（`selfhost/cli_main.ers`, `-O0`）: 初回 `180.4s` → `128.6s`（cold）→ **`400ms`（cache hit, 451x）**
- **診断・計測**: クロスプラットフォームのクラッシュ診断（`ERIS_NO_CRASH_HANDLER=1` で無効化）、`ERIS_TIMINGS=1`、`ERIS_VERIFY_IR=1`

```bash
# 1. セルフホスト版ランタイムのビルド（cc -O2 -Wall、警告 0）
./selfhost/runtime/build.sh

# 2. コンパイラ本体のビルド（例: Linux / LLVM-18）
eris build selfhost/cli_main.ers --link LLVM-18 --release -o /tmp/eris_stage1
/tmp/eris_stage1 build selfhost/cli_main.ers --link LLVM-18 --release -o /tmp/eris_stage2
sha256sum /tmp/eris_stage1 /tmp/eris_stage2
```

Windows（PowerShell）:
```powershell
# eris_rt_self.lib のビルド
.\selfhost\runtime\build_win.ps1

# セルフコンパイル（例: LLVM-18 + Windows SDK UCRT）
$llvmDir = "A:\Tools\llvm-18\Library"
$ucrt = (Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1).FullName + "\ucrt"
$env:PATH = "$llvmDir\bin;$env:PATH"
$env:ERIS_C_INCLUDE = "$PWD\selfhost;$llvmDir\include;$ucrt"
$env:ERIS_RUNTIME = "$PWD\selfhost\runtime\build\eris_rt_self.lib"
eris build selfhost/cli_main.ers --release -L "$llvmDir\lib" --link LLVM-C -o .\eris_next.exe
```
