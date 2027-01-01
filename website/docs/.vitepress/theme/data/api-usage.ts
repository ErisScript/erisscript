import { l, type UsageExample } from './api-types.ts'

export const CORE_USAGE: UsageExample[] = [
  {
    title: l('JSON の型付きパースと生成', 'Typed JSON parsing and serialization'),
    intro: l(
      '`JSON.parse<T>` は型引数が必須です。interface を定義してパースすると、フィールド型が保証されます。',
      '`JSON.parse<T>` requires an explicit type argument. Define an interface so the parsed fields are typed.',
    ),
    code: 'core-json.ers',
  },
  {
    title: l('Math と数値パース', 'Math and number parsing'),
    intro: l(
      '`Math` の関数はすべて `number`（float64）を返します。`parseInt` / `parseFloat` は数値の前置部分を読み、数値がなければ `null` を返します。',
      '`Math` functions return `number` (float64). `parseInt` / `parseFloat` parse a leading numeric prefix and return `null` when there is none.',
    ),
    code: 'core-math.ers',
  },
  {
    title: l('文字列と配列のメソッド', 'String and array methods'),
    intro: l(
      '文字列はコードポイント単位の `length` / `at` / `slice` を持ち、配列は `map` / `filter` / `reduce` などのコールバック API を持ちます。',
      'Strings have code-point-based `length` / `at` / `slice`; arrays have callback APIs such as `map` / `filter` / `reduce`.',
    ),
    code: 'core-strings.ers',
  },
  {
    title: l('async / await・atomic・エラー', 'async / await, atomic, and errors'),
    intro: l(
      'async 関数は `Promise<T>` を返し、`Promise.all` で並列実行できます。共有変数の check-then-act は `atomic()` で不可分になります。エラーは `throw` / `try`-`catch` で扱います。',
      'Async functions return `Promise<T>` and can run in parallel with `Promise.all`. Use `atomic()` for indivisible check-then-act updates on shared variables. Errors use `throw` / `try`-`catch`.',
    ),
    code: 'core-async.ers',
  },
]

export const STD_USAGE: Record<string, UsageExample[]> = {
  fs: [
    {
      title: l('テキストの書き込み・読み込み・ディレクトリ操作', 'Write, read, and manage files'),
      intro: l(
        '`writeFileSync` は上書き、`appendFileSync` は追記です。`mkdirSync` は親も作成し、既に存在しても成功します。`readdirSync` はソート済みのエントリ名を返します。',
        '`writeFileSync` overwrites and `appendFileSync` appends. `mkdirSync` creates parents and succeeds if the directory already exists. `readdirSync` returns sorted entry names.',
      ),
      code: 'fs-text.ers',
    },
    {
      title: l('バイナリファイルの読み書き', 'Read and write binary files'),
      intro: l(
        '`readFileBytes` / `writeFileBytes` は `uint8[]` をそのまま読み書きします。テキスト系 API と違い UTF-8 検証は行いません。',
        '`readFileBytes` / `writeFileBytes` read and write raw `uint8[]` data without UTF-8 validation.',
      ),
      code: 'fs-bytes.ers',
    },
    {
      title: l('エラー処理', 'Handling errors'),
      intro: l(
        '存在しないファイルの読み込みなどは、パスと OS エラーを含む捕捉可能な `Error` を投げます。',
        'Failures such as reading a missing file throw a catchable `Error` naming the path and OS error.',
      ),
      code: 'fs-errors.ers',
    },
  ],
  path: [
    {
      title: l('パスの結合・正規化・分解', 'Join, normalize, and split paths'),
      intro: l(
        '`join` はセグメントを結合し、`normalize` は `.` / `..` を解決します。`basename` / `dirname` / `extname` で要素を取り出します。',
        '`join` combines segments and `normalize` resolves `.` / `..`. Use `basename` / `dirname` / `extname` to extract parts.',
      ),
      code: 'path-basics.ers',
    },
    {
      title: l('実パスの解決（canonicalize）', 'Resolve canonical paths'),
      intro: l(
        '`canonicalize` はシンボリックリンクと相対パスを解決した絶対パスを返します。存在しないパスでは `null` になります。',
        '`canonicalize` resolves symlinks and relative segments to an absolute path. Returns `null` when the path does not exist.',
      ),
      code: 'path-canonicalize.ers',
    },
  ],
  io: [
    {
      title: l('標準入力の行単位処理', 'Line-by-line stdin'),
      intro: l(
        '`readLineSync` は改行を除いた 1 行を返し、EOF では `null` を返します。`writeStdout` / `writeStderr` は改行を付けずにそのまま出力します。',
        '`readLineSync` returns one line without the terminator, or `null` at EOF. `writeStdout` / `writeStderr` write text without adding a newline.',
      ),
      code: 'io-stdin.ers',
    },
  ],
  os: [
    {
      title: l('プラットフォーム情報の取得', 'Query platform information'),
      intro: l(
        '`platform()` は `"linux"` / `"darwin"` / `"win32"`、`arch()` は `"x64"` / `"arm64"` などを返します。`homeDir()` は取得できない場合 `null` です。',
        '`platform()` returns `"linux"` / `"darwin"` / `"win32"`; `arch()` returns `"x64"` / `"arm64"`, etc. `homeDir()` returns `null` when unavailable.',
      ),
      code: 'os-info.ers',
    },
  ],
  process: [
    {
      title: l('引数・環境変数・終了コード', 'Arguments, environment, and exit'),
      intro: l(
        '`args` にはプログラム名以降の引数が入ります（`eris run app.ers a b` で `["a", "b"]`）。`env(name)` は未設定なら `null` なので、`envOr` でデフォルトを指定できます。',
        '`args` holds arguments after the program name (`eris run app.ers a b` gives `["a", "b"]`). `env(name)` returns `null` when unset; use `envOr` for a default.',
      ),
      code: 'process-args.ers',
    },
    {
      title: l('外部コマンドの実行', 'Run external commands'),
      intro: l(
        '`spawnSync` は stdout/stderr を文字列で受け取ります。`runSync` は標準出力を継承して終了コードだけを返します。',
        '`spawnSync` captures stdout/stderr as strings. `runSync` inherits stdio and returns only the exit code.',
      ),
      code: 'process-spawn.ers',
    },
  ],
  time: [
    {
      title: l('現在時刻・スリープ・UTC 分解', 'Clock, sleep, and UTC parts'),
      intro: l(
        '`now()` は Unix エポックミリ秒を返します。`parts()` / `partsNow()` は UTC のカレンダー要素に分解します。タイムゾーン変換は `std:datetime` を使います。',
        '`now()` returns Unix epoch milliseconds. `parts()` / `partsNow()` decompose into UTC calendar fields. Use `std:datetime` for time zones.',
      ),
      code: 'time-basics.ers',
    },
  ],
  json: [
    {
      title: l('interface への型付きパースと再シリアライズ', 'Typed parse into an interface and stringify'),
      intro: l(
        '`parse<T>` / `stringify<T>` はグローバル `JSON.parse<T>` / `JSON.stringify` のラッパーです。`isValidJson` は例外を投げずに構文だけを検証します。',
        '`parse<T>` / `stringify<T>` wrap the global `JSON.parse<T>` / `JSON.stringify`. `isValidJson` validates syntax without throwing.',
      ),
      code: 'json-typed.ers',
    },
    {
      title: l('不正な JSON・型不一致の捕捉', 'Catch malformed JSON and shape mismatches'),
      intro: l(
        '不正な構文やフィールド不足は行・列番号付きの `Error` として投げられます。',
        'Malformed input or missing fields throw an `Error` with line/column information.',
      ),
      code: 'json-errors.ers',
    },
  ],
  test: [
    {
      title: l('テストケースとアサーション', 'Test cases and assertions'),
      intro: l(
        '`test(name, fn)` は定義したその場で実行され、`finish()` が失敗件数を返します。`eris test` はテストファイルを自動検出して実行します。',
        '`test(name, fn)` runs immediately when declared, and `finish()` returns the failure count. `eris test` discovers and runs test files automatically.',
      ),
      code: 'test-basic.ers',
    },
    {
      title: l('ベンチマークとスナップショット（v1.4+）', 'Benchmarks and snapshots (v1.4+)'),
      intro: l(
        '`bench` は `eris test --bench` のときだけ計測し、それ以外ではスキップします。`assertSnapshot` は `snapshots/<name>.snap` と比較し、`eris test --update-snapshots` で更新できます。',
        '`bench` measures only under `eris test --bench` and is skipped otherwise. `assertSnapshot` compares against `snapshots/<name>.snap` and can be updated with `eris test --update-snapshots`.',
      ),
      code: 'test-bench.ers',
      since: '1.4',
    },
  ],
  datetime: [
    {
      title: l('ゾーン変換と ISO 8601 整形', 'Time zones and ISO 8601 formatting'),
      intro: l(
        '`zone(name)` で同梱ゾーンを取得し、`toLocal` でローカル日時へ変換します。`formatIso` はオフセット付きの ISO 8601 文字列を返します。',
        'Look up a bundled zone with `zone(name)` and convert with `toLocal`. `formatIso` renders an ISO 8601 string with offset.',
      ),
      code: 'datetime-zones.ers',
    },
    {
      title: l('ローカル日時からエポックミリ秒へ', 'Local wall time to epoch milliseconds'),
      intro: l(
        '`fromLocal` は指定ゾーンの壁時計時刻を UTC エポックミリ秒へ変換します。`offsetAt` でその時点のオフセットと DST 状態を確認できます。',
        '`fromLocal` converts a wall-clock time in a zone to UTC epoch milliseconds. `offsetAt` reports the offset and DST state at that instant.',
      ),
      code: 'datetime-local.ers',
    },
    {
      title: l('ISO 8601 と期間のパース', 'Parsing ISO 8601 dates and durations'),
      intro: l(
        '`parseIso` は `Z` / `±HH:MM` / `±HHMM` と小数秒を解釈します。`parseDurationMs` / `formatDurationMs` は固定長単位の ISO 8601 期間を扱います（年・暦月は不可）。',
        '`parseIso` accepts `Z` / `±HH:MM` / `±HHMM` offsets and fractional seconds. `parseDurationMs` / `formatDurationMs` handle fixed-length ISO 8601 durations (no years or calendar months).',
      ),
      code: 'datetime-iso-duration.ers',
    },
    {
      title: l('日付演算', 'Date arithmetic'),
      intro: l(
        '`addDays` / `addMonths` は `DateParts` を返します。`addMonths` は日を月末にクランプします。',
        '`addDays` / `addMonths` return `DateParts`; `addMonths` clamps the day to the end of the month.',
      ),
      code: 'datetime-calendar.ers',
    },
  ],
  cli: [
    {
      title: l('オプション・サブコマンド・ハンドラ', 'Options, subcommands, and handlers'),
      intro: l(
        '`Cli` にオプションとサブコマンドを宣言し、`dispatch(args)` でハンドラへ振り分けます。`--help` / `--version` は自動処理されます。`res.value(name)` は未指定なら `null`（デフォルト適用済み）を返します。',
        'Declare options and subcommands on `Cli`, then route with `dispatch(args)`. `--help` / `--version` are handled automatically. `res.value(name)` returns `null` when absent (defaults already applied).',
      ),
      code: 'cli-basic.ers',
    },
    {
      title: l('ヘルプとシェル補完の生成', 'Help text and shell completions'),
      intro: l(
        '`helpText()` / `commandHelpText(name)` は整列された usage を返し、`completions(shell)` は bash / zsh / fish / powershell 用の補完スクリプトを同じ宣言から生成します。',
        '`helpText()` / `commandHelpText(name)` render aligned usage text; `completions(shell)` generates bash / zsh / fish / powershell scripts from the same declarations.',
      ),
      code: 'cli-completions.ers',
    },
  ],
  log: [
    {
      title: l('レベル制御・構造化フィールド・JSON 出力', 'Levels, structured fields, and JSON output'),
      intro: l(
        'ログは stderr に出力されます。既定の最小レベルは `INFO` です。`setLevel(parseLevel("debug"))` で変更でき、`setJsonMode(true)` で 1 行 1 JSON に切り替えます。',
        'Logs go to stderr with a default minimum level of `INFO`. Change it with `setLevel(parseLevel("debug"))`, and enable one-JSON-per-line output with `setJsonMode(true)`.',
      ),
      code: 'log-basic.ers',
    },
  ],
  trace: [
    {
      title: l('スパンの親子関係と所要時間', 'Parent/child spans and durations'),
      intro: l(
        '`startSpan` でルートスパンを開き、`child()` で同じトレースの子スパンを開始します。`end()` は所要ミリ秒を返します（複数回呼んでも同じ値）。',
        'Open a root span with `startSpan`, then start child spans in the same trace with `child()`. `end()` returns elapsed milliseconds (idempotent).',
      ),
      code: 'trace-span.ers',
    },
    {
      title: l('受信した traceparent の継続', 'Continuing an incoming traceparent'),
      intro: l(
        '`parseTraceparent` で W3C Trace Context ヘッダを解析し、`startSpanWithContext` で既存トレースを引き継ぎます。',
        'Parse a W3C Trace Context header with `parseTraceparent` and continue the trace with `startSpanWithContext`.',
      ),
      code: 'trace-context.ers',
    },
  ],
  c: [
    {
      title: l('所有権付き C 文字列の作成と解放', 'Owned C strings and cleanup'),
      intro: l(
        '`toCString` が返す `CString` は呼び出し側が所有します。`.free()` をちょうど 1 回呼んで解放します。`fromCString` は C 文字列をコピーするだけで所有権を取りません。',
        'The `CString` returned by `toCString` is owned by the caller: release it with `.free()` exactly once. `fromCString` copies a C string without taking ownership.',
      ),
      code: 'c-helpers.ers',
    },
    {
      title: l('C 標準ライブラリの呼び出し', 'Calling the C standard library'),
      intro: l(
        '`c:` ヘッダを import した関数は `unsafe {}` 内でのみ呼び出せます。ErisScript の `string` を直接渡すと、その呼び出し中だけ有効な一時バッファになります。',
        'Functions imported from `c:` headers may only be called inside `unsafe {}`. Passing an ErisScript `string` directly creates a temporary buffer valid only for that call.',
      ),
      code: 'c-libc.ers',
    },
  ],
  encoding: [
    {
      title: l('UTF-8 エンコードとデコード', 'UTF-8 encode and decode'),
      intro: l(
        '`TextEncoder.encode` は UTF-8 バイト列を返し、`TextDecoder.decode` は常に UTF-8 を検証します。不正なバイト列は最初の不正位置を含む `Error` を投げます。',
        '`TextEncoder.encode` produces UTF-8 bytes; `TextDecoder.decode` always validates UTF-8 and throws an `Error` naming the first invalid byte.',
      ),
      code: 'encoding-utf8.ers',
    },
  ],
  regex: [
    {
      title: l('基本的なマッチ・置換・分割', 'Basic match, replace, and split'),
      intro: l(
        '`new RegExp(pattern)` でコンパイルします。フラグはなく大文字小文字を区別します。`.` は改行に一致しません。',
        'Compile with `new RegExp(pattern)`. There are no flags and matching is case-sensitive; `.` does not match a newline.',
      ),
      code: 'regex-basics.ers',
    },
    {
      title: l('キャプチャと置換の展開', 'Captures and replacement expansion'),
      intro: l(
        '`captures` は先頭が全体一致、以降がグループです（不参加は `null`、不一致は空配列）。`replace` は全一致を置換し、`$0`（全体）と `$1` / `$name` を展開します。',
        '`captures` returns the whole match first, then groups (`null` for non-participating groups, empty array for no match). `replace` replaces all matches and expands `$0` (whole), `$1`, and `$name`.',
      ),
      code: 'regex-captures.ers',
    },
  ],
  channel: [
    {
      title: l('ワーカー間のジョブ配信', 'Fan-out jobs to workers'),
      intro: l(
        '`Channel<T>` は Map 同様の組み込み型で、境界なしの FIFO キューです。`await receive()` はキューの値か、クローズ済みで空なら `null` を返します。クローズ後の `send` は `Error` を投げます。',
        '`Channel<T>` is a built-in unbounded FIFO queue like Map. `await receive()` resolves to the next value, or `null` once closed and drained. Sending on a closed channel throws.',
      ),
      code: 'channel-tasks.ers',
    },
  ],
  bytes: [
    {
      title: l('ゼロコピーの ByteSlice で読み取る', 'Read values with a zero-copy ByteSlice'),
      intro: l(
        '`ByteSlice.from` は `uint8[]` のコピーを作らずにビューを作ります。エンディアンを指定した整数読み取りに便利です。',
        '`ByteSlice.from` creates a view without copying the `uint8[]`, with explicit endianness readers.',
      ),
      code: 'bytes-slice.ers',
    },
    {
      title: l('ByteBuffer でバイナリを組み立てる', 'Build binary data with ByteBuffer'),
      intro: l(
        '`ByteBuffer` はメソッドチェーンで書き込める可変長バッファです。`asSlice()` でコピーなしのビュー、`toBytes()` で配列コピーを取得します。',
        '`ByteBuffer` is a growable fluent builder. `asSlice()` returns a view without copying, and `toBytes()` copies to a new array.',
      ),
      code: 'bytes-buffer.ers',
    },
  ],
  crypto: [
    {
      title: l('ハッシュ・チェックサム・乱数', 'Hashes, checksums, and random bytes'),
      intro: l(
        '`sha256` / `hmacSha256` はバイト列を扱い、`sha256Hex` / `hmacSha256Hex` は文字列から hex を返します。`randomBytes` は OS の CSPRNG を使います。',
        '`sha256` / `hmacSha256` operate on bytes; `sha256Hex` / `hmacSha256Hex` take strings and return hex. `randomBytes` reads from the OS CSPRNG.',
      ),
      code: 'crypto-hash.ers',
    },
    {
      title: l('HMAC の検証（定数時間比較）', 'Verify an HMAC with constant-time comparison'),
      intro: l(
        '署名や MAC の比較には `constantTimeEqual` を使います。通常の `==` による比較はタイミング攻撃の材料になり得ます。',
        'Use `constantTimeEqual` to compare MACs or signatures; ordinary `==` comparison can leak timing information.',
      ),
      code: 'crypto-verify.ers',
    },
  ],
  sync: [
    {
      title: l('Mutex で共有状態を保護する', 'Protect shared state with Mutex'),
      intro: l(
        '`Mutex<T>` は `get` / `set` / `update` / `withLock` をロック下で実行します。コールバックで更新する `update` を使うと、読み取りと書き込みの間の競合を避けられます。',
        '`Mutex<T>` runs `get` / `set` / `update` / `withLock` under the lock. `update` avoids races between read and write.',
      ),
      code: 'sync-mutex.ers',
    },
    {
      title: l('AtomicInt・Once・WaitGroup', 'AtomicInt, Once, and WaitGroup'),
      intro: l(
        '`AtomicInt` は `add` / `sub` が更新後の値を返し、`compareAndSwap(expected, desired)` は成功時に `true` を返します。`Once.call` は最初の 1 回だけコールバックを実行します。',
        '`AtomicInt` `add` / `sub` return the new value, and `compareAndSwap(expected, desired)` returns `true` on success. `Once.call` runs its callback only the first time.',
      ),
      code: 'sync-atomics.ers',
    },
    {
      title: l('TaskGroup とキャンセルトークン', 'TaskGroup and cancellation tokens'),
      intro: l(
        '`TaskGroup<T>` はタスクを集約し、`awaitAll()` でまとめて待機します。`token()` をタスクへ渡して `isCancelled()` / `throwIfCancelled()` で協調的なキャンセルを行えます。',
        '`TaskGroup<T>` collects tasks and waits with `awaitAll()`. Pass `token()` into tasks for cooperative cancellation via `isCancelled()` / `throwIfCancelled()`.',
      ),
      code: 'sync-cancel.ers',
    },
  ],
  ui: [
    {
      title: l('Signal・computed・batch', 'Signals, computed values, and batching'),
      intro: l(
        '`signal<T>(initial)` がリアクティブな値を作り、`computed(fn)` が派生シグナルを作ります。`batch(() => { ... })` は複数更新の通知をまとめます。`onSignal` は購読時に現在値で即時通知します。',
        '`signal<T>(initial)` creates reactive state and `computed(fn)` derives a signal. `batch(() => { ... })` coalesces notifications; `onSignal` subscribes and emits the current value immediately.',
      ),
      code: 'ui-signal.ers',
    },
    {
      title: l('JSX とチェーンメソッドは同じツリーになる', 'JSX and chained methods build the same tree'),
      intro: l(
        'JSX は仮想 DOM を作らず、そのまま `Column().child(...)` などのチェーンメソッド呼び出しへ展開されます。`renderToString` / `toDebugString` は同じ文字列を返します。',
        'JSX does not build a virtual DOM: it lowers directly to chained calls such as `Column().child(...)`. Both forms render the same string with `renderToString` / `toDebugString`.',
      ),
      code: 'ui-jsx.ers',
    },
    {
      title: l('レイアウト計算（computeLayout）', 'Compute layout rectangles'),
      intro: l(
        '`computeLayout(root, x, y, w, h)` は Flex レイアウトを計算し、描画用の `LayoutRect[]` を返します。外部レンダラ（eris-wgpu など）はこの矩形を受け取って描画します。',
        '`computeLayout(root, x, y, w, h)` computes flex layout and returns `LayoutRect[]` for a render backend such as eris-wgpu.',
      ),
      code: 'ui-layout.ers',
    },
  ],
  dom: [
    {
      title: l('HTML 要素ツリーの構築', 'Build an HTML element tree'),
      intro: l(
        '`std:dom` の `div()` / `h1()` などはチェーンメソッドで属性と子要素を設定できます。`toHtml` で HTML 文字列化でき、wasm32 ターゲットのブラウザコードから利用します。',
        '`div()` / `h1()` and friends build HTML elements with chained attribute/child calls. `toHtml` serializes the tree; use it from wasm32 browser code.',
      ),
      code: 'dom-build.ers',
    },
  ],
  wasm: [
    {
      title: l('fuel とメモリ上限付きで .wasm を呼び出す', 'Call .wasm with fuel and memory limits'),
      intro: l(
        '`WasmInstance.loadFile` / `loadBytes` でインスタンスを作成します。`setFuel` は実行ステップ上限、`setMaxMemoryPages` は線形メモリの上限です。使い終わったら `close()` で解放します。',
        'Create an instance with `WasmInstance.loadFile` / `loadBytes`. `setFuel` caps execution steps and `setMaxMemoryPages` caps linear memory. Release with `close()`.',
      ),
      code: 'wasm-host.ers',
    },
    {
      title: l('コンパイル時の静的インポート', 'Static import at compile time'),
      intro: l(
        '`import { add } from "./math.wasm"` のように `.wasm` を直接 import すると、エクスポート関数が型付きの通常関数として使えます。',
        'Importing a `.wasm` file directly (`import { add } from "./math.wasm"`) exposes its exported functions as typed functions.',
      ),
      code: 'wasm-static.ers',
    },
  ],
  net: [
    {
      title: l('TCP サーバー（bind / accept / readString）', 'TCP server (bind / accept / readString)'),
      intro: l(
        '`TcpListener.bind(host, port)` で待ち受けます。ポート `0` を指定すると OS が空きポートを選び、`localPort()` で取得できます。`accept()` は接続を待って `TcpStream` を返します。',
        'Bind with `TcpListener.bind(host, port)`. Port `0` asks the OS to pick a free port available from `localPort()`. `accept()` waits for a connection and returns a `TcpStream`.',
      ),
      code: 'net-tcp-server.ers',
    },
    {
      title: l('TCP クライアント', 'TCP client'),
      intro: l(
        '`TcpStream.connect(host, port)` で接続し、`writeString` / `readString` でテキストを送受信します。`readAll()` は EOF まで読み取ります。',
        'Connect with `TcpStream.connect(host, port)`, then exchange text with `writeString` / `readString` (or `readAll()` until EOF).',
      ),
      code: 'net-tcp-client.ers',
    },
    {
      title: l('UDP ソケット', 'UDP sockets'),
      intro: l(
        '`UdpSocket.bind` でソケットを作り、`sendTo(host, port, bytes)` と `recvFrom(maxBytes)` でデータグラムを送受信します。',
        'Create a socket with `UdpSocket.bind`, then send and receive datagrams with `sendTo(host, port, bytes)` and `recvFrom(maxBytes)`.',
      ),
      code: 'net-udp.ers',
    },
  ],
  http: [
    {
      title: l(
        'HTTP サーバーを立てる（HttpServer + HttpRouter）',
        'Run an HTTP server (HttpServer + HttpRouter)',
      ),
      intro: l(
        '`HttpServer.bind(host, port)` がソケットを開き、`serve(handler)` が接続ごとに `HttpRequest` を渡します。`HttpRouter` は `method + パス（クエリを除く）` が完全一致するルートへ振り分け、未一致なら `HttpResponse.notFound()` を返します。`parseQuery(req.path)` で `?limit=3` などのクエリを取り出せます。`serve` は 1 接続ずつ順番に処理するブロッキングループです。',
        '`HttpServer.bind(host, port)` opens a listener and `serve(handler)` passes each connection as an `HttpRequest`. `HttpRouter` matches the exact `method + path (without query)` and returns `HttpResponse.notFound()` otherwise. Use `parseQuery(req.path)` for query parameters such as `?limit=3`. `serve` is a blocking loop handling one connection at a time.',
      ),
      code: 'http-server.ers',
      after: l(
        '`localhost` ではなく `127.0.0.1` を bind するとファイアウォールの確認を避けられます。`HttpServer.close()` で待ち受けを閉じられます。',
        'Bind to `127.0.0.1` instead of `localhost` to avoid firewall prompts. Use `HttpServer.close()` to stop listening.',
      ),
    },
    {
      title: l('curl で動作を確かめる', 'Test the server with curl'),
      intro: l(
        'サーバーを起動したまま別ターミナルから curl でアクセスします。`HttpRouter` のルートはメソッドとパスが完全一致する点に注意してください。',
        'Keep the server running and query it from another terminal with curl. Note that `HttpRouter` matches the exact method and path.',
      ),
      code: 'http-curl.bash',
    },
    {
      title: l('HTTP クライアント（httpGet / httpPost / httpRequest）', 'HTTP client (httpGet / httpPost / httpRequest)'),
      intro: l(
        'クライアント関数は同期的にリクエストを送り、`HttpResponse`（`status`, `statusText`, `contentType`, `body`）を返します。第 1 引数はホスト、第 2 引数はポート番号です（URL ではありません）。',
        'Client functions are synchronous and return an `HttpResponse` (`status`, `statusText`, `contentType`, `body`). The first argument is a host and the second is a port number, not a URL.',
      ),
      code: 'http-client.ers',
    },
    {
      title: l(
        'リクエストの読み方とレスポンスヘルパー',
        'Reading requests and response helpers',
      ),
      intro: l(
        '`req.method` / `req.path` / `req.body` と `req.header(name)`（大文字小文字を区別しない、無ければ `null`）でリクエストを調べます。レスポンスは `HttpResponse.text` / `json` / `notFound` / `badRequest` / `internalError` で作れます。',
        'Inspect requests with `req.method` / `req.path` / `req.body` and `req.header(name)` (case-insensitive, `null` when absent). Build responses with `HttpResponse.text` / `json` / `notFound` / `badRequest` / `internalError`.',
      ),
      code: 'http-response.ers',
    },
    {
      title: l('生の HTTP/1.1 をパース・整形する', 'Parse and format raw HTTP/1.1'),
      intro: l(
        '`parseHttpRequest(raw)` は `HttpRequest` に、`formatHttpResponse(res)` はワイヤ形式の文字列に変換します。自分でソケットを扱う場合や、テストでリクエストを組み立てる場合に使います。',
        '`parseHttpRequest(raw)` converts wire text into an `HttpRequest`, and `formatHttpResponse(res)` converts a response back to wire format — useful with raw sockets or in tests.',
      ),
      code: 'http-raw.ers',
    },
    {
      title: l('バイナリ本文と追加ヘッダー（v1.4+）', 'Binary bodies and extra headers (v1.4+)'),
      intro: l(
        '`httpGetBytes` / `httpPostBytes` / `httpRequestBytes` は本文を `uint8[]` で扱い、`Map<string, string>` のヘッダーを送れます。戻り値は `HttpBytesResponse`（`body: uint8[]`）です。',
        '`httpGetBytes` / `httpPostBytes` / `httpRequestBytes` use `uint8[]` bodies and accept a `Map<string, string>` of headers. They return `HttpBytesResponse` (`body: uint8[]`).',
      ),
      code: 'http-binary.ers',
      since: '1.4',
    },
    {
      title: l('HTTPS クライアント（v1.4+）', 'HTTPS client (v1.4+)'),
      intro: l(
        '`httpsGet` / `httpsPost` / `httpsRequest` などは TLS をシステムの `curl` コマンドに委譲します。`curl` が `PATH` にある必要があり、リダイレクトは追跡しません。`headers` は `Name: Value` の `Map<string, string>` です。',
        '`httpsGet` / `httpsPost` / `httpsRequest` delegate TLS to the system `curl` executable, which must be on `PATH`; redirects are not followed. `headers` is a `Map<string, string>` of `Name: Value` entries.',
      ),
      code: 'http-https.ers',
      since: '1.4',
    },
  ],
  sqlite: [
    {
      title: l('データベースの作成・クエリ・クローズ', 'Create, query, and close a database'),
      intro: l(
        '`Database.open(path)` は SQLite3 を開きます。`exec` でスキーマ変更や INSERT、`query` で `SqliteRow[]` を取得します。`SqliteRow.get(column)` は列値（文字列）または `null` を返します。ビルド時は `--link sqlite3` が必要です。',
        '`Database.open(path)` opens SQLite3. Use `exec` for schema/INSERT statements and `query` for `SqliteRow[]`. `SqliteRow.get(column)` returns the column value as a string or `null`. Build with `--link sqlite3`.',
      ),
      code: 'sqlite-basic.ers',
      after: l(
        'ビルド例: `eris build app.ers --release --link sqlite3 -o app`',
        'Build example: `eris build app.ers --release --link sqlite3 -o app`',
      ),
    },
  ],
}
