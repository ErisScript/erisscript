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
| `std:datetime` | タイムゾーン（同梱ルール）、ISO 8601、期間、日付演算 |
| `std:cli` | 型安全な CLI ビルダー：オプション、サブコマンド、ヘルプ、シェル補完 |
| `std:log` | 構造化ログ：レベル、テキスト/JSON 行を stderr へ |
| `std:trace` | W3C / OpenTelemetry 互換のトレース・スパン ID とスパン計測 |
| `std:c` | C 文字列境界ヘルパー（`CString` / `toCString` / `fromCString`） |
| `std:encoding` | 厳格な UTF-8 `TextEncoder` / `TextDecoder` |
| `std:regex` | 正規表現（フラグなし・先読み/後方参照なし） |
| `std:channel` | `async` タスク間通信用チャネル |
| `std:bytes` | ゼロコピー `ByteSlice`、可変長 `ByteBuffer`、Hex/Base64 コーデック |
| `std:crypto` | SHA-256、HMAC-SHA256、CRC32、FNV-1a 64、定数時間比較、UUID v4/v7、OS CSPRNG |
| `std:sync` | `Mutex`、`RwLock`、`CancelSource`/`CancelToken`、`TaskGroup`（独自構文なし） |
| `std:ui` | 外部レンダラ非依存のゼロ VDOM `Signal` と JSX 対応 `UiNode` |
| `std:wasm` | fuel・メモリ上限および文字列マーシャリング付き `.wasm` サンドボックス実行 |
| `std:net` | クロスプラットフォーム TCP/UDP ソケット（POSIX + Win32） |
| `std:http` | `std:net` 上の軽量 HTTP/1.1 クライアント・サーバーと HTTPS クライアント |
| `std:sqlite` | `c:sqlite3.h` 直接バインディングの SQLite ラッパー（`--link sqlite3`） |
| `std:collections` | `Comparable<T>` インターフェースと境界付き型パラメータによる汎用順序ヘルパー（`sort` / `min` / `max` / `clamp`） |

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

### `std:datetime` — タイムゾーン、ISO 8601、期間

- カレンダー：`isLeapYear`、`daysInMonth`、`weekdayOf`、`dayOfYear`、`addDays`、`addMonths`（日を末日にクランプ）、`daysBetween`、`daysFromCivil`
- ゾーン：`zone(name)` / `zoneNames()` — IANA 名の同梱テーブル（固定オフセット、または US / EU / 南半球 AU・NZ のルール型 DST）。`offsetAt(zone, ms)`、`toLocal(zone, ms)`、`fromLocal(zone, ...)`（重複時刻は最初の出現、空白時刻は標準時読み）
- ISO 8601 / RFC 3339：`formatIso(ms, zone)`、`parseIso(text)`（オフセット `Z` / `±HH:MM` / `±HHMM`、小数秒）
- 期間：`parseDurationMs(text)` / `formatDurationMs(ms)`（固定長単位の ISO 8601。年・暦月は対象外）
### `std:cli` — コマンドラインインターフェースビルダー

- `new Cli(prog, description)` と `.option(spec)` / `.command(name, description)` でインターフェースを一度だけ宣言する。スペックは `flagOption(...)` / `valueOption(...)` / `optionSpec(...)` で作る
- `parse(args)` — 長短オプション、`--name=value`、短縮フラグのグループ化、`--` ターミネータ、デフォルト値と必須チェック。未知のオプション／コマンドはそのまま表示できる `Error` を投げる
- `helpText()` / `commandHelpText(name)` — 揃った usage テキスト。`dispatch(args)` は `on(name, handler)` / `onRoot(handler)` で登録したハンドラへ振り分け、`--help` / `--version` も処理する
- `completions("bash" | "zsh" | "fish" | "powershell")` — 同じ宣言から補完スクリプトを生成する
### `std:log` — 構造化ログ

- レベル `TRACE` / `DEBUG` / `INFO` / `WARN` / `ERROR` / `OFF` と `levelName(level)` / `parseLevel(name)`
- `setLevel(level)` / `setLevelByName(name)` — 出力する最小レベル（既定は `INFO`）。`enabled(level)` で出力可否を判定できる
- `log(level, msg)` / `logFields(level, msg, fields)` と `trace` / `debug` / `info` / `warn` / `error`（および `…Fields`）ヘルパー。出力先は stderr
- `setJsonMode(true)` で JSON 行に切替。`formatText(level, msg, tsMs, fields)` / `formatJson(...)` は時刻を明示して行をレンダリングする（出力はしない）

### `std:trace` — スパンとトレースコンテキスト

- `newTraceId()`（小文字 hex 32 文字）/ `newSpanId()`（hex 16 文字）を OS CSPRNG から生成 — W3C Trace Context / OpenTelemetry の ID 形式
- `startSpan(name)` でルート `Span` を開始、`span.child(name)` で同じトレースの子スパンを継続、`span.end(): int` が所要ミリ秒を返す
- `traceparent(ctx)` は `00-<traceId>-<spanId>-01` を生成。`parseTraceparent(header)` で受信ヘッダを `SpanContext` に変換し、`startSpanWithContext(name, ctx)` で継続する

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

### `std:bytes` — バイトビュー・コーデック

- `toU8(v: int): uint8`
- `toHex(bytes): string` / `fromHex(hex): uint8[]`
- `toBase64(bytes): string` / `fromBase64(b64): uint8[]`
- `ByteSlice` — `uint8[]` 上のゼロコピービュー（`ByteSlice.from`, `length`, `slice`, `readU16LE`, `readU32BE`, `toUtf8` 等）
- `ByteBuffer` — メソッドチェーン対応の可変長バッファ（`ByteBuffer.create`, `writeU16LE`, `writeU32BE`, `writeUtf8`, `asSlice`, `toBytes`, `hex`）

### `std:crypto` — ハッシュ・HMAC・UUID・OS CSPRNG

- `sha256(data): uint8[]` / `sha256Hex(text): string`（FIPS 180-4）
- `hmacSha256(key, data): uint8[]` / `hmacSha256Hex(key, data): string`（RFC 2104）
- `crc32(data): int` / `fnv1a64(data): int`
- `constantTimeEqual(a, b): bool` — データ依存分岐を持たない C ランタイムの定数時間比較。長さの差も結果に畳み込む（可変長の秘密は先にハッシュするか固定長同士で比較してください）
- `uuidv4(): string` — RFC 9562 version 4 のランダム UUID
- `uuidv7(): string` — 現在の Unix 時刻（ミリ秒）を使う RFC 9562 version 7 UUID
- `randomBytes(n): uint8[]`（POSIX `/dev/urandom`、Win32 `BCryptGenRandom`）

### `std:sync` — 構造化並行性（独自構文なし）

- `makeChannel<T>(): Channel<T>`
- `Mutex<T>`（`lock`, `unlock`, `get`, `set`, `update`, `withLock`, `close`）
- `RwLock<T>`（`read`, `write`, `close`）
- `CancelSource` / `CancelToken`（`token`, `cancel`, `isCancelled`, `throwIfCancelled`, `close`）
- `TaskGroup<T>`（`add`, `awaitAll`, `token`, `cancel`, `close`）

### `std:ui` — 外部非依存の Signal・JSX UI ノード

- `Signal<T>`, `signal<T>(initial)`, `onSignal<T>(s, fn)` — 仮想 DOM なしのリアクティブ状態
- `UiNode` — JSX およびメソッドチェーン両対応のノードビルダー（`prop`, `id`, `child`, `toDebugString`, `nodeCount` 等）
- コンストラクタ: `Box`, `Row`, `Column`, `Label`, `Button`, `Text`, `Fragment` / `fragment`
- レンダリングバックエンド（外部 `wgpu-native` ライブラリ等）はコアから分離

### `std:wasm` — サンドボックス `.wasm` ホスト

- `WasmInstance.loadFile(path)` / `WasmInstance.loadBytes(bytes)`
- `call(name, args: int[]): int` / `callF64(name, args: float[]): float`
- `memorySize`, `memoryRead`, `memoryWrite`, `writeString`, `readString`, `writeCString`, `readCString`
- サンドボックス制御: `setFuel(steps)`, `remainingFuel()`, `setMaxMemoryPages(pages)`, `close()`

### `std:net` — クロスプラットフォーム TCP/UDP ソケット

- `TcpStream`（`connect(host, port, timeoutMs?)`, `setTimeout`, `read`, `readAll`, `readString`, `write`, `writeString`, `close`）
- `TcpListener`（`bind`, `localPort`, `accept`, `close`）
- `UdpSocket`（`bind`, `localPort`, `sendTo`, `recvFrom`, `close`）

Linux/macOS/Android では POSIX ソケット、Windows では Winsock2（`selfhost/runtime/rt_net.c`）を利用します。

### `std:http` — 軽量 HTTP/1.1

- `HttpRequest`, `HttpResponse`（`text`, `json`, `notFound`）
- `parseHttpRequest(raw)`, `formatHttpResponse(res)`
- `HttpServer`（`bind`, `localPort`, `serveOnce`, `serve`, `close`）
- `httpRequest(host, port, method, path, body)`, `httpGet(host, port, path)`, `httpPost(host, port, path, body)`
- `HttpBytesResponse`, `httpRequestBytes`, `httpGetBytes`, `httpPostBytes` — バイナリ本文と追加ヘッダーに対応（HTTP は `std:net` の TCP を直接使用）
- `httpsRequest(host, port, method, path, body, headers?)`, `httpsGet`, `httpsPost`, `httpsRequestBytes`, `httpsGetBytes` — HTTPS クライアント。TLS はシステムの `curl` コマンドに委譲し、`headers` は `Name: Value` の `Map<string, string>`
- ヘッダー値とリクエストライン要素は CR/LF/NUL および不正なヘッダー名を拒否し、`Host`・`Connection`・`Content-Length`・`Transfer-Encoding` は `std:http` が管理するため `headers` から指定できません
- クライアントはタイムアウト（接続 30 秒、I/O 30 秒、全体 120 秒）と応答上限（本文 64 MiB、HTTPS ヘッダー 1 MiB）を持ち、`HttpServer` は 15 秒のアイドルタイムアウト、30 秒のリクエスト期限、64 KiB のリクエスト上限を適用します

### `std:sqlite` — SQLite バインディング（`--link sqlite3`）

- `Database.open(path)` — `c:sqlite3.h` を直接利用（`prepare_v2`/`step`/`finalize`）
- `exec(sql)`, `query(sql): SqliteRow[]`, `close()`

### `std:collections` — Comparable と汎用順序ヘルパー

- `Comparable<T>` — `compareTo(other: T): int` と、インターフェースのデフォルト実装として提供される派生比較（`isLessThan`、`isGreaterThan`、`isLessOrEqual`、`isGreaterOrEqual`）
- `sort<T extends Comparable<T>>(arr: T[]): T[]` — `compareTo` でインプレースにソートし、配列を返す
- 任意の `T extends Comparable<T>` に対する `min(a, b)` / `max(a, b)` / `clamp(v, lo, hi)`

## 組み込みグローバル

- **`Math`**: `floor`, `ceil`, `round`, `trunc`, `abs`, `sign`, `sqrt`, `pow`, `exp`, `log`, `log2`, `log10`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `cbrt`, `hypot`, `max`, `min`, `random`、および定数 `PI` / `E`。すべて `number` を返し、JS のエッジケース（丸め方向や `max` / `min` での `NaN` 伝播）を維持します。
- **`JSON.parse<T>(text)` / `JSON.stringify(value)`**: レコード、インターフェース、配列、タプル、プリミティブ（`char` は 1 文字の文字列）、文字列キーの `Map`（整数／char／bool キーは書き出し時に文字列化）、`Set`（JSON 配列）、Nullable 値、判別可能ユニオン（`stringify` のみ）に対応。クラスインスタンスはコンストラクタが実行されないため `parse` 不可（同じフィールドの `interface` へパースしてください）。不正入力や型不一致時は行・列番号付きの `Error` を投げます。
- **`parseInt(text): int?` / `parseFloat(text): number?`**: JS 準拠の前置パース（`parseInt` の `0x` 16 進、`parseFloat` の `Infinity`）。数値プレフィックスがない場合は `null`。`parseInt` のオーバーフロー時は `int64` 範囲へ飽和します。
- **`atomic<T>(fn: () => T): T`**: 共有変数に対する check-then-act などの一連の操作を不可分に実行します。コールバックは同期関数のみ（`async` はコンパイルエラー）。再入可能でデッドロックせず、例外発生時もアンワインド時に自動解放されます。

## 文字列・`char32` ヘルパー

- `string.codePointAt(index): int?` — UTF-16 コード単位ではなく **コードポイント単位** の位置にある Unicode コードポイント（範囲外は `null`）
- `String.fromCodePoint(cp): string` — `int` / `char32` から 1 文字の文字列を生成（負数、`U+10FFFF` 超、UTF-16 サロゲートは `Error`）
- `char32.codePoint(): int` — `char32` から `int` への型付き変換
- `char32.isAlphabetic(): bool` / `char32.isAlphanumeric(): bool` — 識別子字句解析でも使用される Unicode 判定（`selfhost/runtime/rt_abi.c`）
- **String プロトタイプ拡張 (v1.3.0)**: `trimStart()`, `trimEnd()`, `repeat(n)`, `padStart(len, pad?)`, `padEnd(len, pad?)`, `lastIndexOf(s)`, `at(index)`
- **Array プロトタイプ拡張 (v1.3.0)**: `at(index)`, `findIndex(fn)`, `reverse()`, `fill(val, start?, end?)`, `concat(other)`, `isEmpty()`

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
