<div align="center">

# ErisScript

**JavaScript の構文のまま、ネイティブへ。**

静的型付け・AOT コンパイル・完全セルフホスト（v1.0.0 リリース / ソースコード版 v1.0.1 / 脱 Rust）

[English](readme_en.md) | 日本語

</div>

## 概要

ErisScript（略称 Eris）は、JavaScript の構文と書き味を保ちつつ、型とランタイムをネイティブ実行向けに設計した静的型付け言語です。LLVM 18 で機械語へ AOT コンパイルし、VM・JIT・JS エンジンは挟みません。

- `any` / `unknown` は存在せず、すべての型がコンパイル時に確定
- 暗黙の型変換・`undefined` を廃止し、`null` は `T?` 型で安全に表現
- C ヘッダを直接 `import` 可能（生ポインタ操作と C 関数呼び出しは `unsafe {}` 内のみ）
- 参照カウント＋循環参照回収による自動メモリ管理
- コンパイラとランタイムコアは **ErisScript 自身で完全セルフホスト**

同一環境（Windows 11）計測で、`fib(38)` は C (`clang -O2`) / Rust (`rustc -O`) を上回る `0.1442s`。`intloop` / `structs` / `hello` も C・Rust と同速クラスで、`sieve` も Node.js の約 2.3 倍速い結果です。全項目コンパイル 0.2s 前後、バイナリサイズ約 226 KB です（詳細は [BENCH_ja.md](BENCH_ja.md)）。

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

## 目次

- [インストール](#インストール)
- [クイックスタートと CLI](#クイックスタートと-cli)
- [言語仕様](#言語仕様)
- [値型 (`struct`) の使い方](#値型-struct-の使い方)
- [C ライブラリの呼び出し方（C 相互運用）](#c-ライブラリの呼び出し方c-相互運用)
- [並列処理 (`async` / `await`) とジェネリクス](#並列処理-async--await-とジェネリクス)
- [プロジェクト管理とビルド](#プロジェクト管理とビルド)
- [ドキュメント一覧](#ドキュメント一覧)
- [ロードマップ](#ロードマップ)

## インストール

[GitHub Releases](https://github.com/sofia-gros/erisscript/releases/tag/v1.0.0) から各 OS 向けパッケージを取得できます。

- **Windows (x64)**: `erisscript-windows-x64-setup.exe` を実行（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストールしユーザー `PATH` を自動設定）
- **Linux (x64)** / **macOS (arm64, x64)**: 配布アーカイブを展開し、`./install.sh` を実行
- **Android (Termux)**: `arm64` / `x64` / `x86` 向けランタイム＋`std` バンドルを配布

## クイックスタートと CLI

```bash
eris --version
eris check hello.ers                   # 型チェックのみ実行
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release arg1 arg2 # ビルドしてそのまま実行
```

### 主なサブコマンド

| コマンド | 説明 |
| --- | --- |
| `eris check <file.ers>` | モジュール解決と静的型チェックのみ実行 |
| `eris build [<file.ers>] [-o <out>]` | ネイティブバイナリへコンパイル（ファイル省略時はカレントディレクトリの `eris.toml` を参照） |
| `eris run <file.ers> [args...]` | 一時バイナリへビルドして実行し、終了後に自動削除 |
| `eris pkg resolve [<dir>]` | `eris.toml` の依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache <status\|prune\|clear>` | 共有ストア・ビルドキャッシュの確認／整理／削除 |
| `eris --version` (`-V`) | バージョンを表示 |

### 主なフラグ・環境変数

| フラグ / 環境変数 | 説明 |
| --- | --- |
| `--debug` / `--release` | ビルドモード切替（debug は整数オーバーフローを検出・`-O0`、release はラップ・`-O3`） |
| `-O0` / `-O1` / `-O2` / `-O3` | 最適化レベルのみを上書き（オーバーフロー挙動は変更しない） |
| `--link <lib>` / `-L <dir>` | 外部 C ライブラリとライブラリ検索パスを指定 |
| `--emit-ir`（または `--ir`）/ `--dump-mir` | LLVM IR / MIR を標準出力へダンプ |
| `ERIS_C_INCLUDE` | `c:` ヘッダインポート時の追加インクルードディレクトリを指定 |
| `ERIS_NO_CACHE=1` | ビルドキャッシュを無効化 |
| `ERIS_BUILD_CACHE` | ビルドキャッシュの保存先ディレクトリを変更 |
| `ERIS_HOME` | ErisScript ホームディレクトリ（既定 `~/.eris`）を変更 |
| `ERIS_RUNTIME` | リンクするランタイムライブラリ（`liberis_rt_self.a` / `eris_rt_self.lib`）を明示指定 |
| `ERIS_TIMINGS=1` | コンパイル各フェーズの所要時間を表示 |
| `ERIS_VERIFY_IR=1` | LLVM IR 検証を有効化 |
| `ERIS_LANG=ja`（または `--lang ja`） | 診断メッセージの言語設定 |

> ビルドモード・リンカ・パッケージ管理の詳細は [docs/build-and-packages_ja.md](docs/build-and-packages_ja.md) を参照してください。

## 言語仕様

| 項目 | ErisScript |
| --- | --- |
| 構文 | JavaScript そのまま（型注記は `: 型`）。セミコロン省略可（ASI 準拠） |
| 型 | 静的型付け。`any` / `unknown` なし。`number` = `float64`、`int` = `int64` |
| 数値 | `int8`〜`int128` / `uint8`〜`uint128`、`float32` / `float64`、`char32`。オーバーフローは debug で検出・release でラップ |
| null | `null` のみ（`undefined` なし）。`T?` 型と `?.` / `??` / `??=` に対応 |
| class | フィールド・メソッド・`static`・継承・interface（構造的適合）・確定代入検査 |
| struct | C レイアウト互換の値型（インライン格納・コピー意味論・参照カウントなし） |
| ジェネリクス | 関数・クラスの単相化 |
| 関数 | クロージャ、型付き高階配列メソッド（`map` / `filter` / `reduce` 他） |
| モジュール | `import` / `export`。標準ライブラリは `std:fs` のように `std:` 指定 |
| エラー | `throw` / `try-catch` と `T?`。ソース行＋`^` 下線＋修正ヒントを表示 |
| メモリ管理 | 参照カウント（即時解放）＋循環参照回収 |
| 並列 | `async` / `await` を複数コアで実行 |
| C 互換 | C ヘッダを直接 `import`。生ポインタ操作と C 呼び出しは `unsafe {}` 内のみ |

標準ライブラリ: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:c` `std:encoding` `std:regex`（詳細は [std/README_ja.md](std/README_ja.md)）。

## 値型 (`struct`) の使い方

`struct` は **C 言語互換のメモリレイアウトを持つ値型** です。クラス（ヒープ割り当て＋参照カウント）とは異なり、値はインラインで格納され、代入時にはコピーされます。参照カウントのオーバーヘッドがないため、数値計算や C 相互運用に適しています。

### 1. 定義・初期化・メソッド・`static`

- 構築はオブジェクトリテラル `{ field: value, ... }` で行います（`new` は不要）
- フィールドにデフォルト値を指定でき、初期化時に省略できます
- メソッド内の `this` は格納先を指すため、`this.x = ...` でインプレース更新できます

```ts
struct Vec3 {
  x: float64;
  y: float64;
  z: float64;

  lengthSquared(): float64 {
    return this.x * this.x + this.y * this.y + this.z * this.z;
  }

  add(o: Vec3): Vec3 {
    return { x: this.x + o.x, y: this.y + o.y, z: this.z + o.z };
  }

  scale(f: float64): void {
    this.x = this.x * f;
    this.y = this.y * f;
    this.z = this.z * f;
  }

  static zero(): Vec3 {
    return { x: 0, y: 0, z: 0 };
  }
}

struct Rect {
  origin: Vec3;        // struct のネスト可能
  width: int32;
  height: int32 = 10;  // デフォルト値
}

const a: Vec3 = { x: 1, y: 2, z: 3 };
const b: Vec3 = { x: 10, y: 20, z: 30 };
const c = a.add(b);
console.log(c.lengthSquared()); // 1750

const r: Rect = { origin: Vec3.zero(), width: 4 };
console.log(r.height); // 10
```

### 2. コピー意味論

変数代入は **値コピー** になります。コピー元を変更してもコピー先には影響しません。

```ts
let d: Vec3 = { x: 1, y: 1, z: 1 };
const e = d;
d.scale(5);
console.log(d.x); // 5
console.log(e.x); // 1（影響を受けない）
```

### 3. 配列 (`struct[]`) と Nullable (`struct?`)

- `Vec3[]` のような配列にもインライン格納され、C レイアウトサイズを要素ストライドとして扱います
- `Vec3?` はタグ付き Nullable として扱えます

```ts
const arr: Vec3[] = [{ x: 1, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }];
arr[0].scale(3);
console.log(arr[0].x); // 3

const none: Vec3? = null;
console.log(none?.x);  // null
```

`unsafe {}` 内では `&v` で `struct` のアドレス（ポインタ）を取得し、`pv.x` のように読み書きすることも可能です。

## C ライブラリの呼び出し方（C 相互運用）

ErisScript コンパイラは `c:` 指定子で C ヘッダをプリプロセス（`cc -E -P`）して `typedef`・値型 `struct`・`extern` 関数プロトタイプを抽出し、バインディングを自動生成します。

### 1. 標準 C ライブラリ (`libc`) を呼ぶ

C 関数の呼び出しや生ポインタ操作はすべて `unsafe {}` ブロック内に書く必要があります。

```ts
import { strlen, strcmp } from "c:string.h";
import { getpid } from "c:unistd.h";
import { printf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc"));       // 11
  console.log(strcmp("abc", "abd") < 0);    // true
  console.log(getpid() > 0);                // true
  // 可変長引数関数も C の既定プロモーション規則で利用可能
  printf("n=%d s=%s f=%.1f\n", 42, "eris", 2.5);
}
```

### 2. 生ポインタ・メモリ確保・値戻り `struct`

`ptr<T>` によるポインタ演算・添字・間接参照（`*p`）や、C の値型 `struct` 戻り値（例: `div_t`）、ローカル `struct` のアドレス取得（`&v`）に対応しています。

```ts
import { malloc, free, div } from "c:stdlib.h";

struct Vec2 { x: int32; y: int32; }

unsafe {
  const buf = malloc(16);
  const p: ptr<int32> = buf;
  p[0] = 111;
  p[1] = 222;
  const q = p + 1;
  console.log(*q); // 222
  *q = 5;
  console.log(p[1]); // 5
  free(buf);

  const d = div(17, 5);
  console.log(d.quot); // 3
  console.log(d.rem);  // 2

  const v: Vec2 = { x: 3, y: 4 };
  const pv = &v;
  pv.y = 40;
  console.log(v.y); // 40
}
```

### 3. 文字列のライフタイムと `std:c`

- **一時変換（呼び出し中のみ有効）**: ErisScript の `string` を `cstr` 引数へ直接渡すと、コンパイラがその呼び出し中だけ有効な NUL 終端コピーを作成し、復帰時に解放します。C 側がそのポインタを保持してはいけません。
- **所有権付き変換（呼び出しをまたぐ場合）**: C 側が文字列を保持する場合は `std:c` の `toCString()` を使い、不要になったら `.free()` を 1 回だけ呼び出します。

```ts
import { toCString, fromCString, cstrLength } from "std:c";

const cs = toCString("owned c string");
console.log(cstrLength(cs.ptr));
unsafe {
  console.log(fromCString(cs.ptr));
}
cs.free();
console.log(cs.ptr === null); // true
```

### 4. 外部 C ライブラリをリンクする（例: SDL2）

ヘッダが標準パス外にある場合は環境変数 `ERIS_C_INCLUDE` を指定し、リンクするライブラリは `--link <lib>`（検索パスは `-L <dir>`）で明示します。

```ts
import { SDL_Init, SDL_CreateWindow, SDL_DestroyWindow, SDL_Quit, SDL_INIT_VIDEO } from "c:SDL.h";

unsafe {
  if (SDL_Init(SDL_INIT_VIDEO) !== 0) {
    throw new Error("SDL_Init failed");
  }
  const win = SDL_CreateWindow("eris sdl demo", 100, 100, 320, 240, 0);
  if (win === null) {
    throw new Error("SDL_CreateWindow failed");
  }
  SDL_DestroyWindow(win);
  SDL_Quit();
}
```

```bash
eris run examples/sdl_window.ers --link SDL2
# ディスプレイのない環境（ヘッドレス）の場合
SDL_VIDEODRIVER=dummy eris run examples/sdl_window.ers --link SDL2
```

### 5. ErisScript 関数を C から呼ぶ（サンプル）

`examples/export/` に、ErisScript の `export function` を C から呼び出すサンプル（`mathlib.ers` / `main.c`）を同梱しています。スカラー型はそのまま渡り、`string` 引数は `const char*`、戻り値 `string` は `free()` で解放する `malloc` 済み `char*` として境界を越えます。

## 並列処理 (`async` / `await`) とジェネリクス

### クラスとジェネリクス

```ts
class Stack<T> {
  items: T[] = [];
  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
}

const s = new Stack<int>();
s.push(10);
s.push(20);
console.log(s.pop() ?? -1); // 20
console.log(s.pop() ?? -1); // 10
console.log(s.pop() ?? -1); // -1
```

### 並列処理 (`async` / `await`)

```ts
async function totalOf(n: int): int {
  let sum = 0;
  for (let i = 0; i < n; i++) { sum += i; }
  return sum;
}

const parts = await Promise.all([totalOf(100000), totalOf(200000)]);
console.log(parts[0] + parts[1]);
```

## プロジェクト管理とビルド

プロジェクトディレクトリに `eris.toml` を置くと、`eris pkg resolve` で依存関係を `~/.eris/store/<name>/<version>/` に取得し、`eris build`（引数なし）でエントリポイントをビルドできます。

```toml
[package]
name = "app-a"
version = "0.1.0"
main = "src/main.ers"

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
```

実動デモは `examples/pkg-demo/` にあります。

## ドキュメント一覧

| ドキュメント | 内容 |
| --- | --- |
| [BENCH_ja.md](BENCH_ja.md) / [BENCH.md](BENCH.md) | 他言語（C / Rust / Node.js / Python）とのベンチマーク比較と計測条件 |
| [std/README_ja.md](std/README_ja.md) / [std/README.md](std/README.md) | 標準ライブラリ（`std:*`）・組み込みグローバル・内部ネイティブバインディング仕様 |
| [docs/build-and-packages_ja.md](docs/build-and-packages_ja.md) / [docs/build-and-packages.md](docs/build-and-packages.md) | ビルドモード・リンカ・クロスコンパイル・パッケージ管理・キャッシュ |
| `examples/` | `libc_demo.ers` / `sdl_window.ers` / `export/` / `pkg-demo/` などの実行例 |

## ロードマップ

- **Phase 1: WebAssembly 対応** — ブラウザ向け wasm 出力とブラウザ API ベースのランタイム（WASI 対象外）
- **Phase 2: JSX 構文対応** — 仮想 DOM なしのチェーン式ビルダー展開（手書きチェーン構文と同一の AST に変換し、ブラウザ UI / `wgpu-native` GUI の両方で利用）
