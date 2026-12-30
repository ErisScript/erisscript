<div align="center">

<img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />

# ErisScript

**JavaScript の構文のまま、ネイティブへ。**

静的型付け・AOT コンパイル・完全セルフホスト（v1.3.0 / All-in-One パッケージ / 完全脱 Rust）

[English](readme_en.md) | 日本語

</div>

## 概要

ErisScript（略称 Eris）は、JavaScript の構文と書き味を保ちつつ、型とランタイムをネイティブ実行向けに設計した静的型付け言語です。LLVM 18 で機械語へ AOT コンパイルし、VM・JIT・JS エンジンは挟みません。

- `any` / `unknown` は存在せず、すべての型がコンパイル時に確定
- 暗黙の型変換・`undefined` を廃止し、`null` は `T?` 型で安全に表現
- C ヘッダを直接 `import` 可能（生ポインタ操作と C 関数呼び出しは `unsafe {}` 内のみ）
- **WebAssembly 出力（`--target wasm32`）・Rust 風 `.wasm` モジュールインポート（`std:wasm`）に対応**
- **仮想 DOM なしの JSX 構文**（`std:ui` + `wgpu-native` / ブラウザ UI 向けのチェーンメソッドへ直接展開）
- **公式パッケージレジストリ**（[`ErisScript/eris-registry`](https://erisscript.github.io/#registry)）・`eris install` / `eris search` / `eris update` / `eris.toml` `[build]` 設定に対応
- 参照カウント＋適応的循環参照回収による自動メモリ管理（Linux メモリリーク修正済み）
- コンパイラとランタイムコアは **ErisScript 自身＋最小 C11 ランタイムで完全セルフホスト**（Rust 依存・残存ファイル完全削除）

### v1.3.0 / v1.3.1 マイクロベンチマーク再監査（Linux x64）

| ベンチマーク | ErisScript 中央値 ± sd | Rust (`rustc -O`) | C (`clang-18 -O2`) | Rust 比（備考） |
| --- | ---: | ---: | ---: | --- |
| `fib(38)`（実行時引数） | `0.0087 ± 0.0004s` | `0.1745s` | `0.1721s` | **20.04×**（1段自己再帰インライン＋CSE による漸化式変換） |
| `fib(40)`（実行時引数） | `0.0159 ± 0.0018s` | `0.4390s` | `0.4403s` | **27.66×**（$O(1.618^n) \to O(1.466^n)$） |
| `sieve`（`10 × 10⁷`） | `0.5088 ± 0.0242s` | `0.5133s` | `0.6223s` | **1.01×**（誤差範囲・Rust と同等） |
| `intloop`（`10⁸`） | `0.5559 ± 0.0099s` | `0.6276s` | `0.6451s` | **1.13×**（`urem` 高速経路 vs `srem`） |
| `strings`（`300 × 800KB`） | `0.3045 ± 0.0221s` | `0.8606s` | `0.6850s` | **2.83×**（遅延分割ビュー `FLAG_LAZY_SPLIT`） |
| `structs`（`Vec3[10] × 50M`） | `0.8038 ± 0.0311s` | `0.3148s` | `0.1891s` | **0.39×**（条件を揃えると 2.55× 低速・改善課題） |
| `hello`（起動 / サイズ） | `0.0027 ± 0.0008s` | `0.0030s` | `0.0025s` | **strip 後 `98.1 KB`（非 strip `111.2 KB`）** |

> 5 つの小さなマイクロベンチマーク＋起動時間・サイズの 9 ラウンド交互計測結果です（あらゆる処理で Rust/C を上回るという主張ではありません）。`objdump -d` 確認・標準偏差・min–max・再測定の詳細は [BENCH_ja.md](BENCH_ja.md) を参照してください。

### `std:ui` + `wgpu-native` GUI デモ（JSX & チェーンメソッド）

<p align="center">
  <img src="docs/images/wgpu_ui_demo.png" alt="ErisScript std:ui + wgpu-native Dashboard" width="760" />
</p>

`examples/wgpu_ui_app.ers` は、`std:ui` の **JSX 構文** と **チェーンメソッド構文** の両方でまったく同じダッシュボードツリーを構築し、実行時に `renderToString(jsx) === renderToString(chained)` を検証したうえで、`wgpu-native`（Vulkan / WGSL SDF シェーダ）でオフスクリーン描画・PNG 出力（純 ErisScript エンコーダ）した実際のキャプチャです。

```ts
// JSX 構文（パーサー段階でチェーンメソッドへ直接展開・仮想 DOM なし）
<Window title="ErisScript v1.3.1" width={960} height={600} padding={20} gap={12}>
  <Card padding={18} gap={10} bg="#162033" radius={12}>
    <Text text="ErisScript v1.3.1" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="eris build --release" bg="#F43F5E" />
  </Card>
</Window>

// チェーンメソッド構文（完全に同一の UiNode ツリーを生成）
Window().title("ErisScript v1.3.1").width(960).height(600).padding(20).gap(12)
  .child(
    Card().padding(18).gap(10).bg("#162033").radius(12)
      .child(Text().text("ErisScript v1.3.1").fontSize(22).color("#F8FAFC"))
      .child(Button().width(196).height(38).text("eris build --release").bg("#F43F5E"))
  );
```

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
- [新機能履歴](#v130-の主な新機能)

## インストール

[GitHub Releases](https://github.com/ErisScript/erisscript/releases) から各 OS 向け All-in-One パッケージを取得できます（既存環境は `eris update @latest` で更新可能）。

- **Windows (x64)**: `erisscript-windows-x64-setup.exe` を実行（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストールしユーザー `PATH` を自動設定）
- **Linux (x64)** / **macOS (arm64, x64)**: 配布アーカイブを展開し、`./install.sh` を実行（macOS ビルドはランナー混雑の影響を分離するため独立ワークフローで公開）
- **Android (Termux)**: `arm64` / `x64` / `x86` 向けランタイム＋`std` バンドルを配布

## クイックスタートと CLI

```bash
eris --version
eris check hello.ers                   # 型チェックのみ実行
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release arg1 arg2 # ビルドしてそのまま実行
eris fmt --write src/main.ers          # コード整形
eris lsp                               # LSP サーバー（stdio）
eris build app.ers --target wasm32 --release -o app.wasm
eris search http                       # 公式レジストリ検索
eris install -r eris.toml              # eris.toml の依存関係を解決・取得
eris install mypkg@1.0.0               # レジストリから個別インストール
eris update --check                    # 最新リリースの確認（@latest / vX.Y.Z / --force）
```

### 主なサブコマンド

| コマンド | 説明 |
| --- | --- |
| `eris check [<file.ers>]` | モジュール解決と静的型チェックのみ実行（省略時は `eris.toml`） |
| `eris build [<file.ers>] [-o <out>]` | ネイティブバイナリ／Wasm へコンパイル（ファイル省略時は `eris.toml` の `[package]` / `[build]` を参照） |
| `eris run [<file.ers>] [args...]` | 一時バイナリへビルドして実行し、終了後に自動削除 |
| `eris fmt [--write\|-w] [--check] <files...>` | コードフォーマッタ（コメント・文字列・テンプレート・JSX 対応） |
| `eris lsp` | LSP 3.17 言語サーバー（stdio: 診断・ホバー・定義ジャンプ・補完・整形） |
| `eris search [query]` | 公式パッケージレジストリ（`ErisScript/eris-registry`）を検索 |
| `eris install [-r [eris.toml] \| <pkg>[@ver] \| <git-url>]` | `eris.toml` 依存一括取得、レジストリパッケージまたは Git URL から導入（`sha256` 検証付き） |
| `eris update [@latest \| vX.Y.Z \| --check \| --force]` | GitHub Releases から ErisScript コンパイラ本体を更新・確認 |
| `eris pkg resolve [<dir>]` | `eris.toml` の依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache <status\|prune\|clear>` | 共有ストア・ビルドキャッシュの確認／整理／削除 |
| `eris --version` (`-V`) | バージョンを表示 |

### 主なフラグ・環境変数

| フラグ / 環境変数 | 説明 |
| --- | --- |
| `--debug` / `--release` | ビルドモード切替（debug は整数オーバーフローを検出・`-O0`、release はラップ・`-O3`） |
| `-O0` / `-O1` / `-O2` / `-O3` | 最適化レベルのみを上書き（オーバーフロー挙動は変更しない） |
| `--target <triple>` | クロスコンパイル／WebAssembly 出力先（例: `wasm32` / `wasm32-unknown-unknown`） |
| `--cpu <name>` | LLVM ターゲット CPU 指定（例: `native`） |
| `--link <lib>` / `-L <dir>` / `-I <dir>` | 外部 C ライブラリ・ライブラリ検索パス・ヘッダインクルードパスを指定 |
| `--timings` / `--no-config` | ビルド各フェーズの時間表示 / `eris.toml` の `[build]` 設定を無視 |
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
| 構文 | JavaScript そのまま（型注記は `: 型`）。セミコロン省略可（ASI 準拠）。**JSX 対応**（チェーンメソッドへ直接展開） |
| 型 | 静的型付け。`any` / `unknown` なし。`number` = `float64`、`int` = `int64` |
| 数値 | `int8`〜`int128` / `uint8`〜`uint128`、`float32` / `float64`、`char32`。オーバーフローは debug で検出・release でラップ |
| null | `null` のみ（`undefined` なし）。`T?` 型と `?.` / `??` / `??=` に対応 |
| class | フィールド・メソッド・`static`・継承・interface（構造的適合）・確定代入検査 |
| struct | C レイアウト互換の値型（インライン格納・コピー意味論・参照カウントなし） |
| ジェネリクス | 関数・クラスの単相化 |
| 関数 | クロージャ、型付き高階配列メソッド（`map` / `filter` / `reduce` 他） |
| モジュール | `import` / `export`。標準ライブラリは `std:fs` のように `std:` 指定。**`.wasm` 直接 `import` 対応** |
| エラー | `throw` / `try-catch` と `T?`。ソース行＋`^` 下線＋修正ヒントを表示 |
| メモリ管理 | 参照カウント（即時解放）＋循環参照回収 |
| 並列 | `async` / `await` を複数コアで実行 |
| C 互換 | C ヘッダを直接 `import`。生ポインタ操作と C 呼び出しは `unsafe {}` 内のみ |

標準ライブラリ: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:c` `std:encoding` `std:regex` `std:channel` `std:bytes` `std:crypto` `std:sync` `std:ui` `std:dom` `std:wasm` `std:net` `std:http` `std:sqlite`（詳細は [std/README_ja.md](std/README_ja.md)）。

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

[build]
out = "dist/app"
release = true
# target = "wasm32"
# cpu = "native"
# opt_level = 3
# link = ["wgpu_native"]
# link_dirs = ["/path/to/lib"]
# include_dirs = ["/path/to/include"]
# timings = true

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
| `examples/` | `wgpu_ui_app.ers` / `wgpu_gui_jsx.ers` / `jsx_wgpu_style.ers` / `libc_demo.ers` / `sdl_window.ers` / `wasm_browser/` / `wasm_import_demo.ers` / `export/` / `pkg-demo/` |

## v1.3.0 の主な新機能

- **ベンチマーク最適化 & 公平再監査**: 純粋自己再帰 1 段インライン化＋LLVM CSE（`fib` の漸化式を `fib(n-2) + 2*fib(n-3) + fib(n-4)` へ変換、`O(1.618^n) → O(1.466^n)`）、グローバルカウンタ対応 `tryGenBoolCountLoop` ＋ SSE2 `psadbw` `eris_array_count_true`（`sieve` は Rust と同等・C 比 `1.22×`）、`--release` 非負 `urem` 高速経路（`intloop` Rust 比 `1.13×`）、遅延分割ビュー（`strings` Rust 比 `2.83×`）。条件を揃えた `structs`（`Vec3[10] × 50M`）は現状 Rust 比 `0.39×`（改善課題）として [BENCH_ja.md](BENCH_ja.md) に明記
- **Linux メモリリーク修正 & 完全脱 Rust**: RC 所有権の厳密化、`eris_array_slice` の全ヒープ/Nullable 要素リテイン修正、`mir_lower.ers` の非破壊一時解放 `emitReleaseTempsFrom` と `for` 初期化子一時解放、適応的循環参照回収しきい値（`g_cc_threshold`）により $O(N^2)$ スラッシングとリークを解消。残存していた Rust `runtime/` と旧検証スクリプトを完全削除
- **`std:ui` + `wgpu-native` 実機 GUI デモ & ブランドアイコン**: `examples/wgpu_ui_app.ers` で JSX とチェーンメソッドの完全一致を検証し、Vulkan / WGSL SDF シェーダによるオフスクリーン描画スクリーンショット（`docs/images/wgpu_ui_demo.png`）とピンク赤アイコン（`docs/images/erisscript-icon.png`）を追加
- **公式パッケージレジストリ & CLI 拡張**: [`ErisScript/eris-registry`](https://erisscript.github.io/#registry)（PR 検証 CI＋GitHub Pages 検索サイト）、`eris search`、`eris install` / `eris install -r [eris.toml]` / `eris install <pkg>[@ver]`（`sha256` 検証付き）、`eris update [@latest | vX.Y.Z | --check | --force]`、`eris.toml` `[build]` セクション（`-I` / `--cpu` / `--timings` / `--no-config`・ファイル省略ビルド）
- **JS プロトタイプ拡張**: `String.{trimStart, trimEnd, repeat, padStart, padEnd, lastIndexOf}`、`Array.{isEmpty, reverse, fill, concat}` を追加（ネイティブ・Wasm32 両対応）

## v1.2.0 の主な新機能

- **最適化 & ランタイム強化（Phase 1 & 4）**: 自動借用推論（Rule D）・非エスケープクラスのスタック割り当て（Rule E、`new Point()` **232.9× 高速化**）・LLVM `noalias` 戻り値属性・SSO 短文字列最適化（2M 生成 `57 ms`）・インクリメンタル循環参照回収（Bacon-Rajan、最大遅延 `<= 1 ms`）・並列 C ヘッダ前処理。`hello` バイナリは **stripped `90.2 KB`**（`< 100 KB` 達成、Rust 比 **約 1/48**）
- **標準ライブラリ大幅拡充（Phase 2）**: `std:bytes` / `std:crypto` / `std:sync`（独自構文なし） / `std:ui`（外部レンダラ非依存 `Signal` & JSX `UiNode`） / `std:wasm`（fuel 制限・メモリ上限・文字列マーシャリング） / `std:net`（POSIX + Win32） / `std:http` / `std:sqlite` を追加。ジェネリッククラスのレイアウト・コンストラクタ単相化も修正
- **開発体験 & エディタ拡張（Phase 3）**: `eris fmt`・`eris lsp`（LSP 3.17 stdio）・VS Code 拡張（`editors/vscode/`）・ErisScript 製 Wasm による Zed 拡張（`editors/zed/`）、複数モジュールからの `c:` ヘッダ再マージ・Wasm トップレベル関数エクスポートに対応

## v1.1.0 の主な新機能

- **ブラウザ向け WebAssembly 出力（`--target wasm32`）**: WASI 非依存のフリースタンディング C ランタイム（`selfhost/runtime/wasm/rt_wasm.c`）、ブラウザ／Node.js 両対応 ES モジュールローダー（`eris_wasm.js`）、`std:dom` を同梱
- **仮想 DOM なし JSX 構文**: `<Column padding={16}><Text value="Hello" /></Column>` をパーサー段階で `Column().padding(16).child(Text().value("Hello"))` へ直接展開（手書きの `wgpu-native` / Rust 風チェーン構文と完全に同一の AST）
- **Rust 風 `.wasm` モジュールインポート**: 静的 `import { add, fib } from "./math.wasm"` と動的 `std:wasm`（`WasmInstance`）の両方に対応し、ゼロ依存の純 C11 Wasm MVP インタプリタ（`wasm_host.c`）をランタイムへ内蔵
- **macOS ワークフロー分離 & `@rpath/libLLVM.dylib` 修正**: macOS ビルドを独立ワークフロー（`.github/workflows/release-macos.yml`）に分離し、`-Wl,-rpath,@executable_path/../lib`・`install_name_tool`・ad-hoc 署名で All-in-One バンドルを完結

## エディタサポート（VS Code / Zed）

- **VS Code (`editors/vscode/`)**: シンタックスハイライト（TextMate）と `eris lsp` クライアント拡張を同梱しています。`cd editors/vscode && npm install` 後、`F5` で起動できます。
- **Zed (`editors/zed/`)**: 拡張ロジック本体（`src/lib.ers`）を **ErisScript で記述して `--target wasm32 --release` で `.wasm` へコンパイル**する Zed 拡張です。`cd editors/zed && ./build.sh` で `extension.wasm` を生成し、Zed の「Install Dev Extension」から読み込みます。
