# `std` — ErisScript 標準ライブラリ

[English](README.md) | 日本語

標準ライブラリは `std:` 指定子（パスではなくベア識別子）で `import` します。

```ts
import { readFileSync } from "std:fs";
```

コンパイラは次の順序で `std/` ディレクトリを探索します。
1. `$ERIS_STD_DIR`
2. `eris` 実行ファイルと同階層の `std/`
3. 実行ファイルから相対的なリポジトリ構成
4. `./std`

## モジュール一覧

| モジュール | 概要 |
| --- | --- |
| `std:fs` | 同期 UTF-8 ファイルシステム操作 |
| `std:path` | POSIX パス文字列操作（純粋な ErisScript 実装） |
| `std:io` | 標準入出力の基本操作 |
| `std:os` | プラットフォーム・アーキテクチャ・ホーム/一時ディレクトリ・CPU 数 |
| `std:process` | コマンドライン引数・環境変数・カレントディレクトリ・終了・PID |
| `std:time` | エポックミリ秒・スリープ・UTC カレンダー要素・ISO 8601 |
| `std:json` | 型付き JSON パース／シリアライズ・妥当性検査 |
| `std:test` | 簡易テストヘルパー |
| `std:c` | C 文字列境界ヘルパー（`CString` / `toCString` / `fromCString`） |
| `std:encoding` | 厳格な UTF-8 `TextEncoder` / `TextDecoder` |
| `std:regex` | 正規表現（フラグなし・先読み/後方参照なし） |
| `std:channel` | `async` タスク間通信用チャネル |

## 各モジュール詳細

### `std:fs` — 同期ファイルシステム（テキスト中心）

- `readFileSync(path): string`
- `writeFileSync(path, text)`
- `appendFileSync(path, text)`
- `existsSync(path): bool`
- `mkdirSync(path)`（親ディレクトリも作成、既存なら成功）
- `readdirSync(path): string[]`（名前のみ、ソート済み）
- `statSync(path): FileStat`（`{ size, mtimeMs, isFile, isDirectory }`）
- `removeSync(path)`（ファイル削除）
- `removeDirSync(path)`（空ディレクトリ削除）
- `copyFileSync(from, to)`
- `renameSync(from, to)`

ファイルは UTF-8 テキストとして扱い、不正な UTF-8 の読み込みは例外を投げます。すべての失敗はパスと OS エラーを含む捕捉可能な `Error` を投げます（例: `failed to read file '/x/y.txt': No such file or directory (os error 2)`）。

### `std:path` — POSIX パス文字列操作

`separator`（`"/"`）、`isAbsolute`、`join(...parts)`、`normalize`、`basename`、`dirname`、`extname`。

現バージョンでは全プラットフォームで POSIX セマンティクスを採用しています（区切り文字は `/`、`.` / `..` はシンボリックリンクを見ずに字句解決）。

### `std:io` — 標準入出力

- `readLineSync(): string?`（改行を除いた 1 行、EOF では `null`）
- `readStdinSync(): string`
- `writeStdout(text)` / `writeStderr(text)`（改行を付与せずそのまま出力）

### `std:os`

- `platform(): string`（`"linux"` / `"darwin"` / `"win32"`）
- `arch(): string`（`"x64"` / `"arm64"`）
- `homeDir(): string?`
- `tmpDir(): string`
- `cpuCount(): int`

### `std:process`

- `args: string[]`（プログラム名以降の引数。`eris run app.ers a b` なら `["a", "b"]`）
- `env(name): string?` / `envOr(name, fallback)`
- `cwd(): string`
- `exit(code)`
- `pid(): int`

### `std:time`

- `now(): int`（Unix エポックミリ秒）
- `sleep(ms)`
- `parts(ms): TimeParts` / `partsNow()`（UTC の `year`, `month`, `day`, `hour`, `minute`, `second`, `millis`, `weekday`。`0` = 日曜）
- `toIsoString(ms)`（ISO 8601 UTC）

現バージョンは UTC のみ対応（タイムゾーンなし）。

### `std:json`

- `isValidJson(text): bool`（例外を投げない）
- `parse<T>(text)` / `stringify<T>(value)` — グローバル `JSON.parse<T>` / `JSON.stringify` と同じ型付きラッパー

### `std:test`

任意のプログラムから使える軽量テストヘルパーです。
- `test(name, fn)` — 即座に実行し、失敗があればその場で報告
- `assertEqual` — `!==` で比較（プリミティブは値比較、オブジェクト／配列は同一性比較）
- `assertTrue` / `assertThrows`
- `finish(): int` — サマリを表示し、失敗件数を返す

### `std:c` — C 境界ヘルパー

- `toCString(s): CString` — 所有権付きの NUL 終端コピーを返す（`ptr: cstr` フィールドと `.free()` メソッドを持つ値型）
- `fromCString(p: cstr): string` — NUL 終端 C 文字列を ErisScript の `string` にコピー（所有権は奪わない）
- `cstrLength(p: cstr): int` — NUL 終端 C 文字列のバイト長

**ライフタイム規則**（`std/c.ers` 先頭にも記載）:
- ErisScript の `string` を C 呼び出しへ直接渡すと、**その呼び出し中だけ有効な** 一時コピーへ変換されます（C 側でポインタを保持してはならない）。
- `toCString()` が返す `CString` は呼び出し側が所有権を持ち、`.free()` を **1 回だけ** 呼んで解放します。

### `std:encoding` — UTF-8 バイトコーデック

- `TextEncoder.encode(text): uint8[]` — 文字列の UTF-8 バイト列を返す
- `TextDecoder.decode(bytes): string` — 常に UTF-8 検証を実施（JS の `{ fatal: true }` 相当）。不正な UTF-8 は最初の不正バイト位置を含む `Error` を投げる

現バージョンは UTF-8 のみ対応（ラベルやオプションなし）。

### `std:regex`

- `RegExp` クラス: `test`、`match`（最初の一致または `null`）、`captures`（`(string?)[]`: 先頭が全体一致、以降がグループ。不参加グループは `null`、不一致時は空配列）、`replace`（全一致置換、`$1` / `$name` 展開対応）、`split`
- `testRegex(pattern, text)` — 単発判定

先読み・後方参照・フラグは非対応です。大文字小文字は区別され、`.` は改行に一致しません。不正なパターンは捕捉可能な `Error` を投げます。

## 組み込みグローバル

- **`Math`**: `floor`, `ceil`, `round`, `trunc`, `abs`, `sign`, `sqrt`, `pow`, `exp`, `log`, `log2`, `log10`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `cbrt`, `hypot`, `max`, `min`, `random`、および定数 `PI` / `E`。すべて `number` を返し、JS のエッジケース（丸め方向や `max` / `min` での `NaN` 伝播）を維持します。
- **`JSON.parse<T>(text)` / `JSON.stringify(value)`**: レコード、インターフェース、配列、タプル、プリミティブ（`char` は 1 文字の文字列）、文字列キーの `Map`（整数／char／bool キーは書き出し時に文字列化）、`Set`（JSON 配列）、Nullable 値、判別可能ユニオン（`stringify` のみ）に対応。クラスインスタンスはコンストラクタが実行されないため `parse` 不可（同じフィールドの `interface` へパースしてください）。不正入力や型不一致時は行・列番号付きの `Error` を投げます。
- **`parseInt(text): int?` / `parseFloat(text): number?`**: JS 準拠の前置パース（`parseInt` の `0x` 16 進、`parseFloat` の `Infinity`）。数値プレフィックスがない場合は `null`。`parseInt` のオーバーフロー時は `int64` 範囲へ飽和します。
- **`atomic<T>(fn: () => T): T`**: 共有変数に対する check-then-act などの一連の操作を不可分に実行します。コールバックは同期関数のみ（`async` はコンパイルエラー）。再入可能でデッドロックせず、例外発生時もアンワインド時に自動解放されます。

## 文字列・`char32` ヘルパー

- `string.codePointAt(index): int?` — UTF-16 コード単位ではなく **コードポイント単位** の位置にある Unicode コードポイント（範囲外は `null`）
- `String.fromCodePoint(cp): string` — `int` / `char32` から 1 文字の文字列を生成（負数、`U+10FFFF` 超、UTF-16 サロゲートは `Error`）
- `char32.codePoint(): int` — `char32` から `int` への型付き変換
- `char32.isAlphabetic(): bool` / `char32.isAlphanumeric(): bool` — 識別子字句解析でも使用される Unicode 判定（`runtime/src/unicode_tables.rs`、`scripts/verify_unicode.sh` で検証）

## 現バージョンでの既知の差異

- `JSON.stringify` のオブジェクトキー順序は挿入順ではなくランタイム `Map` の決定論的ハッシュ順です。キー順に依存しないでください。
- 128 ビット整数は JSON 経由で浮動小数点数として扱われます（精度は `2^53` まで）。
- `std:time` の日時分解は UTC のみです。

## 内部ネイティブバインディングの仕組み

`std` の大部分は ErisScript で実装されています（`std:path`、`std:time` / `std:test` / `std:process` の大半）。OS 機能が必要な箇所のみ、本体なしの `declare function` を宣言します。

```ts
declare function _statRaw(path: string): int[];
```

これは **ユーザー向け機能ではなく**、以下の 3 段階で制限されています。
1. チェッカはモジュールリンカが付与する `std$` プレフィックスで始まる宣言以外を拒否します。
2. 完全な型注記・非ジェネリック・rest/デフォルト引数なし・ネイティブ安全な型のみに限定されます。
3. コード生成は `(モジュール名, 宣言名)` の明示的テーブル（`native_symbol`）でシンボルへ結合し、未登録はコンパイルエラーになります。

ランタイム側の `eris_std_*` 関数は既存の所有権規約（引数は借用、戻り値は呼び出し側解放の `+1` 参照）に従い、エラーは `eris_throw` で捕捉可能な `Error` として送出されます。

`JSON.parse` / `JSON.stringify` はこの仕組みを使わず、コンパイラ組み込みとして対象型ごとに変換コードを生成し、ランタイム DOM（`eris_json_*`）を走査します。
