<div align="center">

# ErisScript

**JavaScript の構文のまま、ネイティブへ。**

静的型付け・AOT コンパイル・完全セルフホスト（v1.0.0 / 脱 Rust）

[English](README_en.md) | 日本語

</div>


## 概要

ErisScript（略称 Eris）は、JavaScript の構文と書き味を保ちつつ、型とランタイムをネイティブ実行向けに設計した静的型付け言語です。LLVM 18 で機械語へ AOT コンパイルし、VM・JIT・JS エンジンは挟みません。

- `any` / `unknown` は存在せず、すべての型がコンパイル時に確定
- 暗黙の型変換・`undefined` を廃止し、`null` は `T?` 型で安全に表現
- C ヘッダを直接 `import` 可能（生ポインタ操作は `unsafe {}` 内のみ）
- 参照カウント＋循環参照回収による自動メモリ管理
- コンパイラとランタイムコアは **ErisScript 自身で完全セルフホスト**

同一環境（Windows 11）計測で、fib(38) は C (clang -O2) / Rust (rustc -O) を上回る 0.1442s。intloop / structs / hello も C・Rust と同速クラスで、sieve も Node.js の約 2.3 倍速い。全項目コンパイル 0.2s 前後、バイナリサイズ約 226 KB

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

## インストール（v1.0.0）

[GitHub Releases](https://www.google.com/search?q=https%3A%2F%2Fgithub.com%2Fsofia-gros%2Ferisscript%2Freleases%2Ftag%2Fv1.0.0) から各 OS 向けパッケージを取得できます。

- **Windows (x64)**: `erisscript-windows-x64-setup.exe` を実行（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストールしユーザー `PATH` を自動設定）
- **Linux (x64)** / **macOS (arm64, x64)**: 配布アーカイブを展開し、`./install.sh` を実行
- **Android (Termux)**: `arm64` / `x64` / `x86` 向けランタイム＋`std` バンドルを配布

### クイックスタート

```bash
eris --version
eris build hello.ers --release -o hello
./hello
```

よく使うフラグ・環境変数:
- `--debug` / `--release` / `-O0`〜`-O3`（最適化レベル指定）
- `ERIS_NO_CACHE=1`（ビルドキャッシュを無効化）/ `ERIS_BUILD_CACHE`（キャッシュ保存先を変更）
- `ERIS_TIMINGS=1`（各フェーズの所要時間を表示）/ `ERIS_VERIFY_IR=1`（LLVM IR 検証を有効化）
- `--lang ja`（コンパイルエラーメッセージを日本語で表示）

## 言語仕様

| 項目 | ErisScript |
| --- | --- |
| 構文 | JavaScript そのまま（型注記は `: 型`）。セミコロン省略可（ASI 準拠） |
| 型 | 静的型付け。`any` / `unknown` なし。`number` = `float64`、`int` = `int64` |
| 数値 | `int8`〜`int128` / `uint8`〜`uint128`、`float32/64`、`char32`。オーバーフローは debug で検出・release でラップ |
| null | `null` のみ（`undefined` なし）。`T?` 型と `?.` / `??` / `??=` に対応 |
| class | フィールド・メソッド・`static`・継承・interface（構造的適合）・確定代入検査 |
| struct | C レイアウト互換の値型（インライン格納・コピー意味論・参照カウントなし） |
| ジェネリクス | 関数・クラスの単相化 |
| 関数 | クロージャ、型付き高階配列メソッド（`map` / `filter` / `reduce` 他） |
| モジュール | `import` / `export`。標準ライブラリは `std:fs` のような `std:` 指定 |
| エラー | `throw` / `try-catch` と `T?`。ソース行＋`^` 下線＋修正ヒントを表示 |
| メモリ管理 | 参照カウント（即時解放）＋循環参照回収 |
| 並列 | `async` / `await` を複数コアで実行 |
| C 互換 | C ヘッダを直接 `import`。生ポインタ操作は `unsafe {}` 内のみ |

標準ライブラリ: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:regex` `std:channel`、型付き `JSON.parse<T>`、`Math`。

## 例コード

### クラスとジェネリクス
```js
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

### 値型（struct）と並列（async）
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

### C ライブラリの import（SDL）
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

他言語（Rust / C / Node.js / Python）との実行速度・コンパイル時間・バイナリサイズ比較は [BENCH.md](./BENCH.md) を参照してください。

## ロードマップ（v1.0.0 以降）

- **Phase 1: WebAssembly 対応** — ブラウザ向け wasm 出力とブラウザ API ベースのランタイム（WASI 対象外）
- **Phase 2: JSX 構文対応** — 仮想 DOM なしのチェーン式ビルダー展開（手書きチェーン構文と完全同一の AST に変換し、ブラウザ UI / `wgpu-native` GUI の両方で利用）
