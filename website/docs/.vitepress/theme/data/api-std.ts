import { ApiModule, l } from './api-types.ts'

export const STD_MODULES: ApiModule[] = [
  {
    id: 'fs',
    title: 'std:fs',
    since: '1.0',
    summary: l('同期 UTF-8 ファイルシステム操作', 'Synchronous UTF-8 file system operations'),
    notes: [
      l(
        'ファイルは UTF-8 テキストとして扱い、不正な UTF-8 の読み込みは例外を投げます。すべての失敗はパスと OS エラーを含む捕捉可能な Error を投げます。',
        'Files are treated as UTF-8 text; reading invalid UTF-8 throws. All failures throw a catchable Error naming the path and OS error.',
      ),
    ],
    groups: [
      {
        title: l('ファイル操作', 'File operations'),
        items: [
          { name: 'readFileSync', sig: 'readFileSync(path: string): string', d: l('UTF-8 ファイルを文字列として同期読込', 'Read a UTF-8 file as a string') },
          { name: 'writeFileSync', sig: 'writeFileSync(path: string, text: string): void', d: l('文字列をファイルへ上書き書込', 'Write a UTF-8 string to a file (overwrite)') },
          { name: 'appendFileSync', sig: 'appendFileSync(path: string, text: string): void', d: l('ファイル末尾に文字列を追記', 'Append a UTF-8 string to a file') },
          { name: 'readFileBytes', sig: 'readFileBytes(path: string): uint8[]', d: l('バイナリファイルをバイト配列で読込', 'Read raw bytes from a file') },
          { name: 'writeFileBytes', sig: 'writeFileBytes(path: string, data: uint8[]): void', d: l('バイト配列をファイルへ書込', 'Write raw bytes to a file') },
          { name: 'existsSync', sig: 'existsSync(path: string): bool', d: l('ファイル／ディレクトリの存在判定', 'Check whether a path exists') },
          { name: 'removeSync', sig: 'removeSync(path: string): void', d: l('ファイルを削除', 'Remove a file') },
          { name: 'copyFileSync', sig: 'copyFileSync(src: string, dst: string): void', d: l('ファイルをコピー', 'Copy a file') },
          { name: 'renameSync', sig: 'renameSync(src: string, dst: string): void', d: l('ファイルを移動・リネーム', 'Move or rename a file') },
        ],
      },
      {
        title: l('ディレクトリ・メタデータ', 'Directories & metadata'),
        items: [
          { name: 'mkdirSync', sig: 'mkdirSync(path: string): void', d: l('ディレクトリを作成（親も作成、既存なら成功）', 'Create a directory (creates parents; succeeds if present)') },
          { name: 'readdirSync', sig: 'readdirSync(path: string): string[]', d: l('ディレクトリ内のエントリ名一覧（ソート済み）', 'List directory entry names (sorted)') },
          { name: 'removeDirSync', sig: 'removeDirSync(path: string): void', d: l('空ディレクトリを削除', 'Remove an empty directory') },
          { name: 'statSync', sig: 'statSync(path: string): FileStat', d: l('サイズ・種別・更新時刻を取得', 'Get file metadata') },
          { name: 'FileStat', sig: 'interface FileStat { size: int; mtimeMs: int; isFile: bool; isDirectory: bool }', d: l('statSync の戻り値', 'Return type of statSync') },
        ],
      },
    ],
  },
  {
    id: 'path',
    title: 'std:path',
    since: '1.0',
    summary: l('POSIX パス文字列操作（純粋な ErisScript 実装）', 'POSIX path string helpers (pure ErisScript)'),
    notes: [
      l(
        '全プラットフォームで POSIX セマンティクスを採用します（"/" 区切り、"." / ".." はシンボリックリンクを見ずに字句解決）。',
        'Uses POSIX semantics on every platform ("/" separator; "." / ".." resolve lexically without symlink awareness).',
      ),
    ],
    groups: [
      {
        title: l('定数・関数', 'Constants & functions'),
        items: [
          { name: 'separator', sig: 'const separator: string = "/"', d: l('パス区切り文字', 'Path separator string') },
          { name: 'isAbsolute', sig: 'isAbsolute(path: string): bool', d: l('絶対パスか判定', 'Check whether a path is absolute') },
          { name: 'normalize', sig: 'normalize(path: string): string', d: l('"." / ".." / 重複区切りを正規化', 'Normalize "." / ".." and duplicate separators') },
          { name: 'join', sig: 'join(...parts: string[]): string', d: l('複数セグメントを結合', 'Join path segments') },
          { name: 'basename', sig: 'basename(path: string): string', d: l('ファイル名を抽出', 'Extract the final path component') },
          { name: 'dirname', sig: 'dirname(path: string): string', d: l('親ディレクトリを抽出', 'Extract the parent directory') },
          { name: 'extname', sig: 'extname(path: string): string', d: l('拡張子を抽出', 'Extract the extension (including dot)') },
          { name: 'canonicalize', sig: 'canonicalize(path: string): string?', d: l('シンボリックリンク解決済みの実パスを返す（失敗時は null）', 'Resolve symlinks and relative segments to an absolute path (null on failure)') },
        ],
      },
    ],
  },
  {
    id: 'io',
    title: 'std:io',
    since: '1.0',
    summary: l('標準入出力の基本操作', 'Standard input/output basics'),
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'readLineSync', sig: 'readLineSync(): string?', d: l('標準入力から 1 行読込（改行なし、EOF で null）', 'Read one line from stdin without terminator (null at EOF)') },
          { name: 'readStdinSync', sig: 'readStdinSync(): string', d: l('標準入力を EOF まで全読込', 'Read all of stdin until EOF') },
          { name: 'writeStdout', sig: 'writeStdout(text: string): void', d: l('標準出力へ改行なしで書込', 'Write raw text to stdout (no newline)') },
          { name: 'writeStderr', sig: 'writeStderr(text: string): void', d: l('標準エラーへ改行なしで書込', 'Write raw text to stderr (no newline)') },
        ],
      },
    ],
  },
  {
    id: 'os',
    title: 'std:os',
    since: '1.0',
    summary: l('プラットフォーム・アーキテクチャ・ホーム/一時ディレクトリ・CPU 数', 'Platform, architecture, home/tmp directories, CPU count'),
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'platform', sig: 'platform(): string', d: l('OS 名（"linux" / "darwin" / "win32"）', 'OS name ("linux" / "darwin" / "win32")') },
          { name: 'arch', sig: 'arch(): string', d: l('CPU アーキテクチャ（"x64" / "arm64" など）', 'CPU architecture ("x64" / "arm64", etc.)') },
          { name: 'homeDir', sig: 'homeDir(): string?', d: l('ホームディレクトリのパス（未取得時は null）', 'Home directory path (null when unavailable)') },
          { name: 'tmpDir', sig: 'tmpDir(): string', d: l('一時ディレクトリのパス', 'Temporary directory path') },
          { name: 'cpuCount', sig: 'cpuCount(): int', d: l('論理 CPU コア数', 'Logical CPU core count') },
        ],
      },
    ],
  },
  {
    id: 'process',
    title: 'std:process',
    since: '1.0',
    summary: l('コマンドライン引数・環境変数・カレントディレクトリ・終了・PID・外部プロセス', 'CLI arguments, environment variables, cwd, exit, PID, subprocesses'),
    groups: [
      {
        title: l('変数・関数', 'Values & functions'),
        items: [
          { name: 'args', sig: 'const args: string[]', d: l('プログラム名以降の引数（eris run app.ers a b なら ["a", "b"]）', 'Arguments after the program name (eris run app.ers a b gives ["a", "b"])') },
          { name: 'env', sig: 'env(name: string): string?', d: l('環境変数を取得（未設定は null）', 'Read an environment variable (null when unset)') },
          { name: 'envOr', sig: 'envOr(name: string, fallback: string): string', d: l('デフォルト付きで環境変数を取得', 'Read an environment variable with a fallback') },
          { name: 'cwd', sig: 'cwd(): string', d: l('カレントディレクトリ', 'Current working directory') },
          { name: 'exit', sig: 'exit(code: int): void', d: l('終了コードを指定して終了', 'Exit the process with a status code') },
          { name: 'pid', sig: 'pid(): int', d: l('プロセス ID', 'Process ID') },
          { name: 'spawnSync', sig: 'spawnSync(program: string, argv: string[], cwd: string = "", envPairs: string[] = []): SpawnResult', d: l('外部プロセスを同期実行し stdout/stderr を取得', 'Run a subprocess synchronously and capture stdout/stderr') },
          { name: 'runSync', sig: 'runSync(program: string, argv: string[], cwd: string = "", envPairs: string[] = []): int', d: l('外部プロセスを同期実行し終了コードを返す', 'Run a subprocess synchronously and return its exit code') },
          { name: 'SpawnResult', sig: 'interface SpawnResult { status: int; stdout: string; stderr: string }', d: l('spawnSync の戻り値', 'Return type of spawnSync') },
        ],
      },
    ],
  },
  {
    id: 'time',
    title: 'std:time',
    since: '1.0',
    summary: l('エポックミリ秒・スリープ・UTC カレンダー要素・ISO 8601', 'Epoch milliseconds, sleep, UTC calendar parts, ISO 8601'),
    notes: [
      l('現バージョンは UTC のみ対応（タイムゾーン変換は v1.4 以降の std:datetime を利用）。', 'UTC only in this version (use std:datetime in v1.4+ for time zones).'),
    ],
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'now', sig: 'now(): int', d: l('Unix エポックミリ秒', 'Unix epoch milliseconds') },
          { name: 'sleep', sig: 'sleep(ms: int): void', d: l('指定ミリ秒スリープ', 'Sleep for the given milliseconds') },
          { name: 'parts', sig: 'parts(ms: int): TimeParts', d: l('タイムスタンプを UTC カレンダー要素へ分解', 'Decompose a timestamp into UTC calendar parts') },
          { name: 'partsNow', sig: 'partsNow(): TimeParts', d: l('現在時刻を UTC カレンダー要素へ分解', 'Decompose the current time into UTC calendar parts') },
          { name: 'toIsoString', sig: 'toIsoString(ms: int): string', d: l('ISO 8601 UTC 文字列へ変換', 'Format a timestamp as ISO 8601 UTC') },
          { name: 'TimeParts', sig: 'interface TimeParts { year, month, day, hour, minute, second, millis, weekday: int }', d: l('カレンダー要素（weekday は 0 = 日曜）', 'Calendar fields (weekday: 0 = Sunday)') },
        ],
      },
    ],
  },
  {
    id: 'json',
    title: 'std:json',
    since: '1.0',
    summary: l('型付き JSON パース／シリアライズ・妥当性検査', 'Typed JSON parsing/stringification and validation'),
    notes: [
      l(
        'JSON.parse<T> / JSON.stringify はグローバル組み込みの型付きラッパーです。オブジェクトキー順序は決定論的ハッシュ順で、挿入順ではありません。',
        'Wrappers around the global typed JSON.parse<T> / JSON.stringify. Object key order is deterministic hash order, not insertion order.',
      ),
    ],
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'isValidJson', sig: 'isValidJson(text: string): bool', d: l('JSON 構文の妥当性を検証（例外を投げない）', 'Validate JSON syntax (never throws)') },
          { name: 'parse', sig: 'parse<T>(text: string): T', d: l('JSON 文字列を型 T へパース（型引数必須）', 'Parse JSON into type T (explicit type argument required)') },
          { name: 'stringify', sig: 'stringify<T>(value: T): string', d: l('値を JSON 文字列へシリアライズ', 'Serialize a value to JSON') },
        ],
      },
    ],
  },
  {
    id: 'test',
    title: 'std:test',
    since: '1.0',
    summary: l('簡易テストヘルパー（テスト登録・アサーション・ベンチ・スナップショット）', 'Minimal test helpers (cases, assertions, benches, snapshots)'),
    groups: [
      {
        title: l('テスト実行', 'Test execution'),
        items: [
          { name: 'test', sig: 'test(name: string, body: () => void): void', d: l('テストケースを即時実行し失敗をその場で報告', 'Run a test case immediately and report failures as they happen') },
          { name: 'finish', sig: 'finish(): int', d: l('サマリを表示し失敗件数を返す', 'Print a summary and return the failure count') },
          { name: 'bench', sig: 'bench(name: string, body: () => void): BenchResult', d: l('ベンチマークを計測（v1.4+）', 'Measure a benchmark (v1.4+)'), since: '1.4' },
          { name: 'assertSnapshot', sig: 'assertSnapshot(name: string, actual: string): void', d: l('ゴールデンファイルと比較（v1.4+・--update-snapshots で更新）', 'Compare against a golden snapshot (v1.4+; update with --update-snapshots)'), since: '1.4' },
          { name: 'BenchResult', sig: 'interface BenchResult { name: string; iterations: int; totalMs: int; nsPerOp: float64 }', d: l('bench の計測結果（v1.4+）', 'Benchmark result (v1.4+)'), since: '1.4' },
        ],
      },
      {
        title: l('アサーション', 'Assertions'),
        items: [
          { name: 'assertTrue', sig: 'assertTrue(cond: bool): void', d: l('条件が真であることを検証', 'Assert a condition is true') },
          { name: 'assertEqual', sig: 'assertEqual<T>(actual: T, expected: T): void', d: l('!== で比較（プリミティブは値、オブジェクトは同一性）', 'Compare with !== (value equality for primitives, identity for objects)') },
          { name: 'assertNotEqual', sig: 'assertNotEqual<T>(actual: T, unexpected: T): void', d: l('!== であることを検証', 'Assert two values are not equal') },
          { name: 'assertApprox', sig: 'assertApprox(actual: float64, expected: float64, eps: float64): void', d: l('誤差 eps 以内であることを検証', 'Assert two floats are within eps') },
          { name: 'assertContains', sig: 'assertContains(haystack: string, needle: string): void', d: l('文字列が部分文字列を含むことを検証', 'Assert a string contains a substring') },
          { name: 'assertThrows', sig: 'assertThrows(body: () => void): void', d: l('コールバックが例外を投げることを検証', 'Assert a callback throws') },
        ],
      },
    ],
  },
  {
    id: 'datetime',
    title: 'std:datetime',
    since: '1.4',
    summary: l('タイムゾーン（同梱ルール）、ISO 8601、期間、日付演算', 'Time zones (bundled rules), ISO 8601, durations, date arithmetic'),
    notes: [
      l(
        '同梱ゾーン: UTC / Asia/Tokyo / Asia/Shanghai / Asia/Kolkata / America/Sao_Paulo（固定オフセット）、America/New_York・Chicago・Denver・Los_Angeles、Europe/London・Berlin、Australia/Sydney、Pacific/Auckland（DST ルール）。',
        'Bundled zones: UTC / Asia/Tokyo / Asia/Shanghai / Asia/Kolkata / America/Sao_Paulo (fixed offsets), America/New_York, Chicago, Denver, Los_Angeles, Europe/London, Berlin, Australia/Sydney, Pacific/Auckland (DST rules).',
      ),
      l(
        'fromLocal は重複時刻を最初の出現として扱い、DST 空白時刻は標準時として解釈します。parseDurationMs は固定長単位のみで、年・暦月は拒否します。',
        'fromLocal resolves overlaps to the first occurrence and gaps to standard time. parseDurationMs accepts fixed-length units only (years and calendar months are rejected).',
      ),
    ],
    example: 'datetime.ers',
    groups: [
      {
        title: l('カレンダー', 'Calendar'),
        items: [
          { name: 'isLeapYear', sig: 'isLeapYear(year: int): bool', d: l('うるう年判定', 'Leap year check') },
          { name: 'daysInMonth', sig: 'daysInMonth(year: int, month: int): int', d: l('月の日数', 'Days in a month') },
          { name: 'daysFromCivil', sig: 'daysFromCivil(year: int, month: int, day: int): int', d: l('1970-01-01 からの日数', 'Days since 1970-01-01') },
          { name: 'weekdayOf', sig: 'weekdayOf(year: int, month: int, day: int): int', d: l('曜日（0 = 日曜）', 'Weekday (0 = Sunday)') },
          { name: 'dayOfYear', sig: 'dayOfYear(year: int, month: int, day: int): int', d: l('年間通算日（1 始まり）', 'Day of year (1-based)') },
          { name: 'addDays', sig: 'addDays(year: int, month: int, day: int, delta: int): DateParts', d: l('日数を加算', 'Add days') },
          { name: 'addMonths', sig: 'addMonths(year: int, month: int, day: int, delta: int): DateParts', d: l('月を加算（日は末日にクランプ）', 'Add months (day clamped to month end)') },
          { name: 'daysBetween', sig: 'daysBetween(a: DateParts, b: DateParts): int', d: l('2 日付間の日数', 'Days between two dates') },
          { name: 'DateParts', sig: 'interface DateParts { year: int; month: int; day: int }', d: l('日付要素', 'Date fields') },
        ],
      },
      {
        title: l('タイムゾーン', 'Time zones'),
        items: [
          { name: 'zone', sig: 'zone(name: string): Zone', d: l('名前でゾーンを取得（未知の名前は Error）', 'Look up a zone by name (throws on unknown names)') },
          { name: 'zoneNames', sig: 'zoneNames(): string[]', d: l('同梱ゾーン名の一覧', 'List bundled zone names') },
          { name: 'utc', sig: 'utc(): Zone', d: l('UTC ゾーン', 'The UTC zone') },
          { name: 'offsetAt', sig: 'offsetAt(z: Zone, epochMs: int): ZoneOffset', d: l('指定時刻の UTC オフセットと DST 状態', 'Offset and DST status at an instant') },
          { name: 'toLocal', sig: 'toLocal(z: Zone, epochMs: int): LocalDateTime', d: l('エポックミリ秒をローカル日時に変換', 'Convert epoch milliseconds to local date-time') },
          { name: 'fromLocal', sig: 'fromLocal(z: Zone, year: int, month: int, day: int, hour: int, minute: int, second: int, millis: int): int', d: l('ローカル日時をエポックミリ秒へ変換', 'Convert a local date-time to epoch milliseconds') },
          { name: 'Zone', sig: 'interface Zone { name, stdMin, dstMin, stdAbbr, dstAbbr, ... }', d: l('ゾーン定義', 'Zone definition') },
          { name: 'ZoneOffset', sig: 'interface ZoneOffset { offsetMin: int; isDst: bool; abbrev: string }', d: l('オフセット情報', 'Offset information') },
          { name: 'LocalDateTime', sig: 'interface LocalDateTime { year, month, day, hour, minute, second, millis, weekday, offsetMin, isDst, abbrev }', d: l('ローカル日時', 'Local date-time') },
        ],
      },
      {
        title: l('ISO 8601 / 期間', 'ISO 8601 / durations'),
        items: [
          { name: 'formatIso', sig: 'formatIso(epochMs: int, z: Zone): string', d: l('ISO 8601 / RFC 3339 文字列へ整形', 'Format as ISO 8601 / RFC 3339') },
          { name: 'parseIso', sig: 'parseIso(text: string): int', d: l('ISO 8601 文字列をエポックミリ秒へパース', 'Parse ISO 8601 into epoch milliseconds') },
          { name: 'parseDurationMs', sig: 'parseDurationMs(text: string): int', d: l('ISO 8601 期間をミリ秒へパース', 'Parse an ISO 8601 duration into milliseconds') },
          { name: 'formatDurationMs', sig: 'formatDurationMs(ms: int): string', d: l('ミリ秒を ISO 8601 期間へ整形', 'Format milliseconds as an ISO 8601 duration') },
        ],
      },
    ],
  },
  {
    id: 'cli',
    title: 'std:cli',
    since: '1.4',
    summary: l('型安全な CLI ビルダー：オプション、サブコマンド、ヘルプ、シェル補完', 'Type-safe CLI builder: options, subcommands, help, shell completions'),
    notes: [
      l(
        '未知のオプション／コマンド、値の欠落、必須オプション不足はユーザーにそのまま表示できる Error を投げます。dispatching は --help / --version も処理します。',
        'Unknown options/commands, missing values, and missing required options throw user-facing Errors. dispatch also handles --help / --version.',
      ),
    ],
    example: 'cli-lib.ers',
    groups: [
      {
        title: l('生成ヘルパー', 'Spec helpers'),
        items: [
          { name: 'flagOption', sig: 'flagOption(name: string, short: string, description: string): OptionSpec', d: l('値なしフラグの OptionSpec を作成', 'Build a boolean flag OptionSpec') },
          { name: 'valueOption', sig: 'valueOption(name: string, short: string, description: string, valueName: string): OptionSpec', d: l('値付きオプションの OptionSpec を作成', 'Build a value-taking OptionSpec') },
          { name: 'optionSpec', sig: 'optionSpec(name, short, description, takesValue, valueName, defaultValue, required): OptionSpec', d: l('全フィールドを明示して OptionSpec を作成', 'Build an OptionSpec with every field explicit') },
          { name: 'OptionSpec', sig: 'interface OptionSpec { name, short, description, takesValue, valueName, defaultValue, required }', d: l('オプション宣言', 'Option declaration') },
        ],
      },
      {
        title: 'Cli',
        items: [
          { name: 'Cli', sig: 'new Cli(prog: string, description: string)', d: l('CLI 定義を作成', 'Create a CLI definition') },
          { name: 'Cli.setVersion', sig: 'setVersion(v: string): Cli', d: l('--version の値を設定', 'Set the --version value') },
          { name: 'Cli.option', sig: 'option(spec: OptionSpec): Cli', d: l('グローバルオプションを追加', 'Add a global option') },
          { name: 'Cli.command', sig: 'command(name: string, description: string): CommandDef', d: l('サブコマンドを定義', 'Declare a subcommand') },
          { name: 'Cli.on', sig: 'on(name: string, handler: (res: ParseResult) => int): Cli', d: l('サブコマンドのハンドラを登録', 'Register a subcommand handler') },
          { name: 'Cli.onRoot', sig: 'onRoot(handler: (res: ParseResult) => int): Cli', d: l('ルートコマンドのハンドラを登録', 'Register the root handler') },
          { name: 'Cli.findCommand', sig: 'findCommand(name: string): CommandDef?', d: l('名前でサブコマンドを検索', 'Find a subcommand by name') },
          { name: 'Cli.parse', sig: 'parse(args: string[]): ParseResult', d: l('引数を解析（長短オプション、--name=value、短縮フラグ結合、--）', 'Parse arguments (long/short, --name=value, grouped shorts, --)') },
          { name: 'Cli.dispatch', sig: 'dispatch(args: string[]): int', d: l('ハンドラへ振り分け（--help / --version を処理）', 'Route to handlers and handle --help / --version') },
          { name: 'Cli.helpText', sig: 'helpText(): string', d: l('プログラム全体のヘルプ', 'Program help text') },
          { name: 'Cli.commandHelpText', sig: 'commandHelpText(name: string): string', d: l('サブコマンドのヘルプ', 'Subcommand help text') },
          { name: 'Cli.completions', sig: 'completions(shell: "bash" | "zsh" | "fish" | "powershell"): string', d: l('補完スクリプトを生成', 'Generate a shell completion script') },
          { name: 'Cli.commandNames', sig: 'commandNames(): string[]', d: l('サブコマンド名一覧', 'List subcommand names') },
          { name: 'Cli.allOptionNames', sig: 'allOptionNames(): string[]', d: l('全オプション名一覧', 'List all option names') },
        ],
      },
      {
        title: l('サブコマンド・解析結果', 'Commands & parse results'),
        items: [
          { name: 'CommandDef', sig: 'class CommandDef { name, description, options; option(spec): CommandDef }', d: l('サブコマンド定義', 'Subcommand definition') },
          { name: 'ParseResult', sig: 'class ParseResult { command, positionals, values, presentFlags, helpRequested, versionRequested }', d: l('解析結果', 'Parse result') },
          { name: 'ParseResult.value', sig: 'value(name: string): string?', d: l('オプション値を取得（未指定は null、デフォルト適用済み）', 'Get an option value (null when absent; defaults applied)') },
          { name: 'ParseResult.flag', sig: 'flag(name: string): bool', d: l('フラグが指定されたか判定', 'Check whether a flag is present') },
        ],
      },
    ],
  },
  {
    id: 'log',
    title: 'std:log',
    since: '1.4',
    summary: l('構造化ログ：レベル、テキスト/JSON 行を stderr へ', 'Structured logging: levels, text/JSON lines to stderr'),
    notes: [
      l('既定レベルは INFO。出力先は stderr です。', 'Default level is INFO. Output goes to stderr.'),
    ],
    example: 'log-trace.ers',
    groups: [
      {
        title: l('定数', 'Constants'),
        items: [
          { name: 'TRACE', sig: 'const TRACE = 0', d: l('最も詳細なレベル', 'Most verbose level') },
          { name: 'DEBUG', sig: 'const DEBUG = 1', d: l('デバッグレベル', 'Debug level') },
          { name: 'INFO', sig: 'const INFO = 2', d: l('情報レベル', 'Informational level') },
          { name: 'WARN', sig: 'const WARN = 3', d: l('警告レベル', 'Warning level') },
          { name: 'ERROR', sig: 'const ERROR = 4', d: l('エラーレベル', 'Error level') },
          { name: 'OFF', sig: 'const OFF = 5', d: l('出力を無効化', 'Disable all output') },
        ],
      },
      {
        title: l('レベル・設定', 'Levels & configuration'),
        items: [
          { name: 'levelName', sig: 'levelName(level: int): string', d: l('レベル名を取得', 'Level name for a numeric level') },
          { name: 'parseLevel', sig: 'parseLevel(name: string): int', d: l('レベル名を数値へ変換（不正な名前は Error）', 'Parse a level name (throws on invalid names)') },
          { name: 'setLevel', sig: 'setLevel(level: int): void', d: l('出力する最小レベルを設定', 'Set the minimum emitted level') },
          { name: 'setLevelByName', sig: 'setLevelByName(name: string): void', d: l('レベル名で最小レベルを設定', 'Set the minimum level by name') },
          { name: 'getLevel', sig: 'getLevel(): int', d: l('現在の最小レベル', 'Current minimum level') },
          { name: 'setJsonMode', sig: 'setJsonMode(enabledFlag: bool): void', d: l('JSON 行出力へ切替', 'Switch JSON line output') },
          { name: 'isJsonMode', sig: 'isJsonMode(): bool', d: l('JSON モードか判定', 'Whether JSON mode is enabled') },
          { name: 'enabled', sig: 'enabled(level: int): bool', d: l('指定レベルが出力されるか判定', 'Whether a level would be emitted') },
        ],
      },
      {
        title: l('出力・整形', 'Emit & format'),
        items: [
          { name: 'formatText', sig: 'formatText(level: int, message: string, tsMs: int, fields: Map<string, string>): string', d: l('テキスト行を整形（出力はしない）', 'Render a text line without emitting') },
          { name: 'formatJson', sig: 'formatJson(level: int, message: string, tsMs: int, fields: Map<string, string>): string', d: l('JSON 行を整形（出力はしない）', 'Render a JSON line without emitting') },
          { name: 'log', sig: 'log(level: int, message: string): void', d: l('指定レベルで出力', 'Emit at a level') },
          { name: 'logFields', sig: 'logFields(level: int, message: string, fields: Map<string, string>): void', d: l('フィールド付きで出力', 'Emit with structured fields') },
          { name: 'trace', sig: 'trace(message: string): void', d: l('TRACE レベルで出力', 'Emit at TRACE') },
          { name: 'debug', sig: 'debug(message: string): void', d: l('DEBUG レベルで出力', 'Emit at DEBUG') },
          { name: 'info', sig: 'info(message: string): void', d: l('INFO レベルで出力', 'Emit at INFO') },
          { name: 'warn', sig: 'warn(message: string): void', d: l('WARN レベルで出力', 'Emit at WARN') },
          { name: 'error', sig: 'error(message: string): void', d: l('ERROR レベルで出力', 'Emit at ERROR') },
          { name: 'traceFields', sig: 'traceFields(message: string, fields: Map<string, string>): void', d: l('TRACE + フィールド', 'TRACE with fields') },
          { name: 'debugFields', sig: 'debugFields(message: string, fields: Map<string, string>): void', d: l('DEBUG + フィールド', 'DEBUG with fields') },
          { name: 'infoFields', sig: 'infoFields(message: string, fields: Map<string, string>): void', d: l('INFO + フィールド', 'INFO with fields') },
          { name: 'warnFields', sig: 'warnFields(message: string, fields: Map<string, string>): void', d: l('WARN + フィールド', 'WARN with fields') },
          { name: 'errorFields', sig: 'errorFields(message: string, fields: Map<string, string>): void', d: l('ERROR + フィールド', 'ERROR with fields') },
        ],
      },
    ],
  },
  {
    id: 'trace',
    title: 'std:trace',
    since: '1.4',
    summary: l('W3C / OpenTelemetry 互換のトレース・スパン ID とスパン計測', 'Span timing with W3C / OpenTelemetry trace and span ids'),
    example: 'log-trace.ers',
    groups: [
      {
        title: l('ID・コンテキスト', 'Ids & context'),
        items: [
          { name: 'newTraceId', sig: 'newTraceId(): string', d: l('CSPRNG から 32 文字小文字 hex のトレース ID を生成', 'Generate a 32-char lowercase hex trace id from the OS CSPRNG') },
          { name: 'newSpanId', sig: 'newSpanId(): string', d: l('CSPRNG から 16 文字 hex のスパン ID を生成', 'Generate a 16-char hex span id from the OS CSPRNG') },
          { name: 'traceparent', sig: 'traceparent(ctx: SpanContext): string', d: l('W3C traceparent ヘッダを生成（00-<traceId>-<spanId>-01）', 'Render a W3C traceparent header') },
          { name: 'parseTraceparent', sig: 'parseTraceparent(header: string): SpanContext?', d: l('traceparent ヘッダを解析（不正なら null）', 'Parse a traceparent header (null when invalid)') },
          { name: 'SpanContext', sig: 'interface SpanContext { traceId: string; spanId: string; parentSpanId: string }', d: l('トレースコンテキスト', 'Trace context') },
        ],
      },
      {
        title: l('スパン', 'Spans'),
        items: [
          { name: 'startSpan', sig: 'startSpan(name: string): Span', d: l('ルートスパンを開始', 'Start a root span') },
          { name: 'startSpanWithContext', sig: 'startSpanWithContext(name: string, parent: SpanContext): Span', d: l('既存コンテキストから子スパンを開始', 'Continue a trace from an existing context') },
          { name: 'Span', sig: 'class Span { name, traceId, spanId, parentSpanId, startMs, endMs }', d: l('計測スパン', 'Timed span') },
          { name: 'Span.child', sig: 'child(name: string): Span', d: l('同じトレースの子スパンを開始', 'Start a child span in the same trace') },
          { name: 'Span.end', sig: 'end(): int', d: l('スパンを終了し所要ミリ秒を返す（再呼び出しは同じ値）', 'End the span and return elapsed ms (idempotent)') },
          { name: 'Span.durationMs', sig: 'durationMs(): int', d: l('所要ミリ秒', 'Elapsed milliseconds') },
          { name: 'Span.context', sig: 'context(): SpanContext', d: l('スパンのコンテキストを取得', 'Get this span context') },
        ],
      },
    ],
  },
  {
    id: 'c',
    title: 'std:c',
    since: '1.0',
    summary: l('C 文字列境界ヘルパー（CString / toCString / fromCString）', 'C string boundary helpers (CString, toCString, fromCString)'),
    notes: [
      l(
        'ErisScript の string を C 呼び出しへ直接渡すと、その呼び出し中だけ有効な一時コピーへ変換されます（C 側でポインタを保持してはなりません）。toCString() の CString は呼び出し側が所有し、.free() を 1 回だけ呼びます。',
        'Passing an ErisScript string directly to a C call converts it to a temporary valid only for that call (C code must not retain it). A CString from toCString() is owned by the holder and must be freed exactly once via .free().',
      ),
    ],
    groups: [
      {
        title: l('型・関数', 'Types & functions'),
        items: [
          { name: 'CString', sig: 'struct CString { ptr: cstr; free(): void }', d: l('所有権付き NUL 終端 C 文字列', 'Owned, NUL-terminated C string') },
          { name: 'toCString', sig: 'toCString(s: string): CString', d: l('NUL 終端コピーを作成', 'Create an owned NUL-terminated copy') },
          { name: 'fromCString', sig: 'fromCString(p: cstr): string', d: l('C 文字列を string へコピー（所有権は奪わない）', 'Copy a C string into an ErisScript string (never takes ownership)') },
          { name: 'cstrLength', sig: 'cstrLength(p: cstr): int', d: l('NUL 終端 C 文字列のバイト長', 'Byte length of a NUL-terminated C string') },
        ],
      },
    ],
  },
  {
    id: 'encoding',
    title: 'std:encoding',
    since: '1.0',
    summary: l('厳格な UTF-8 TextEncoder / TextDecoder', 'Strict UTF-8 TextEncoder / TextDecoder'),
    groups: [
      {
        title: l('クラス', 'Classes'),
        items: [
          { name: 'TextEncoder.encode', sig: 'new TextEncoder().encode(text: string): uint8[]', d: l('文字列の UTF-8 バイト列を返す', 'Encode a string to UTF-8 bytes') },
          { name: 'TextDecoder.decode', sig: 'new TextDecoder().decode(bytes: uint8[]): string', d: l('UTF-8 を常に検証して文字列へ復号（不正なら Error）', 'Decode UTF-8 with unconditional validation (throws on invalid input)') },
        ],
      },
    ],
  },
  {
    id: 'regex',
    title: 'std:regex',
    since: '1.0',
    summary: l('正規表現（フラグなし・先読み/後方参照なし）', 'Regular expressions (no flags, no look-around/backreferences)'),
    notes: [
      l(
        '大文字小文字は区別され、"." は改行に一致しません。不正なパターンは捕捉可能な Error を投げます。',
        'Matching is case-sensitive and "." does not match a newline. Invalid patterns throw a catchable Error.',
      ),
    ],
    groups: [
      {
        title: l('クラス・関数', 'Class & functions'),
        items: [
          { name: 'RegExp', sig: 'new RegExp(pattern: string)', d: l('正規表現をコンパイル', 'Compile a pattern') },
          { name: 'RegExp.test', sig: 'test(text: string): bool', d: l('一致するか判定', 'Test for a match') },
          { name: 'RegExp.match', sig: 'match(text: string): string?', d: l('最初の一致を返す（なければ null）', 'First match or null') },
          { name: 'RegExp.captures', sig: 'captures(text: string): (string?)[]', d: l('全体一致＋グループ（不参加は null、不一致は空配列）', 'Whole match + groups (null for non-participating, [] for no match)') },
          { name: 'RegExp.replace', sig: 'replace(text: string, replacement: string): string', d: l('全一致を置換（$1 / $name 展開）', 'Replace all matches ($1 / $name expansion)') },
          { name: 'RegExp.split', sig: 'split(text: string): string[]', d: l('一致で分割', 'Split on matches') },
          { name: 'testRegex', sig: 'testRegex(pattern: string, text: string): bool', d: l('単発の一致判定', 'One-shot match test') },
        ],
      },
    ],
  },
  {
    id: 'channel',
    title: 'std:channel',
    since: '1.0',
    summary: l('async タスク間通信用チャネル', 'Channels for async task communication'),
    notes: [
      l(
        'Channel<T> は Map と同様の組み込み型です。new Channel<T>() または channel<T>() で作成し、send / await receive / close で操作します。未バッファは無制限 FIFO、EOF で receive は null を返し、閉じたチャネルへの送信は Error を投げます。',
        'Channel<T> is a built-in type like Map. Create with new Channel<T>() or channel<T>(), then send / await receive / close. It is an unbounded FIFO; receive resolves to null after close and drain; sending on a closed channel throws.',
      ),
    ],
    groups: [
      {
        title: l('関数・メソッド', 'Function & methods'),
        items: [
          { name: 'channel', sig: 'channel<T>(): Channel<T>', d: l('型付きチャネルを作成', 'Create a typed channel') },
          { name: 'Channel.send', sig: 'send(value: T): void', d: l('値を送信（閉じていれば Error）', 'Send a value (throws when closed)') },
          { name: 'Channel.receive', sig: 'await receive(): Promise<T?>', d: l('次の値を待機（閉じて空なら null）', 'Await the next value (null once closed and drained)') },
          { name: 'Channel.close', sig: 'close(): void', d: l('チャネルを閉じる', 'Close the channel') },
        ],
      },
    ],
  },
  {
    id: 'bytes',
    title: 'std:bytes',
    since: '1.0',
    summary: l('ゼロコピー ByteSlice、可変長 ByteBuffer、Hex/Base64 コーデック', 'Zero-copy ByteSlice, growable ByteBuffer, Hex/Base64 codecs'),
    groups: [
      {
        title: l('コーデック', 'Codecs'),
        items: [
          { name: 'toU8', sig: 'toU8(v: int): uint8', d: l('整数を 0–255 の uint8 へ変換', 'Convert an int to uint8') },
          { name: 'toHex', sig: 'toHex(bytes: uint8[]): string', d: l('16 進文字列へ変換', 'Encode bytes as hex') },
          { name: 'fromHex', sig: 'fromHex(hex: string): uint8[]', d: l('16 進文字列をデコード', 'Decode hex into bytes') },
          { name: 'toBase64', sig: 'toBase64(bytes: uint8[]): string', d: l('Base64 文字列へ変換', 'Encode bytes as Base64') },
          { name: 'fromBase64', sig: 'fromBase64(b64: string): uint8[]', d: l('Base64 文字列をデコード', 'Decode Base64 into bytes') },
        ],
      },
      {
        title: 'ByteSlice',
        items: [
          { name: 'ByteSlice', sig: 'class ByteSlice', d: l('uint8[] 上のゼロコピービュー', 'Zero-copy view over uint8[]') },
          { name: 'ByteSlice.from', sig: 'ByteSlice.from(data: uint8[]): ByteSlice', d: l('配列全体のビューを作成', 'View the entire array') },
          { name: 'ByteSlice.length', sig: 'length(): int', d: l('バイト長', 'Byte length') },
          { name: 'ByteSlice.at', sig: 'at(index: int): uint8', d: l('位置のバイトを取得', 'Read a byte at an index') },
          { name: 'ByteSlice.slice', sig: 'slice(start: int, end: int): ByteSlice', d: l('部分ビューを取得', 'Sub-slice view') },
          { name: 'ByteSlice.readU16LE', sig: 'readU16LE(pos: int): int', d: l('リトルエンディアン uint16 読込', 'Read a little-endian u16') },
          { name: 'ByteSlice.readU16BE', sig: 'readU16BE(pos: int): int', d: l('ビッグエンディアン uint16 読込', 'Read a big-endian u16') },
          { name: 'ByteSlice.readU32LE', sig: 'readU32LE(pos: int): int', d: l('リトルエンディアン uint32 読込', 'Read a little-endian u32') },
          { name: 'ByteSlice.readU32BE', sig: 'readU32BE(pos: int): int', d: l('ビッグエンディアン uint32 読込', 'Read a big-endian u32') },
          { name: 'ByteSlice.readI64LE', sig: 'readI64LE(pos: int): int', d: l('リトルエンディアン int64 読込', 'Read a little-endian i64') },
          { name: 'ByteSlice.readI64BE', sig: 'readI64BE(pos: int): int', d: l('ビッグエンディアン int64 読込', 'Read a big-endian i64') },
          { name: 'ByteSlice.equals', sig: 'equals(other: ByteSlice): bool', d: l('内容一致判定', 'Byte-wise equality') },
          { name: 'ByteSlice.startsWith', sig: 'startsWith(prefix: uint8[]): bool', d: l('先頭一致判定', 'Prefix check') },
          { name: 'ByteSlice.indexOf', sig: 'indexOf(needle: uint8[], fromIdx: int): int', d: l('部分バイト列の位置を検索', 'Find a byte pattern') },
          { name: 'ByteSlice.toBytes', sig: 'toBytes(): uint8[]', d: l('配列へコピー', 'Copy to a new array') },
          { name: 'ByteSlice.toUtf8', sig: 'toUtf8(): string', d: l('UTF-8 文字列へ復号', 'Decode as UTF-8') },
          { name: 'ByteSlice.hex', sig: 'hex(): string', d: l('16 進文字列へ変換', 'Hex representation') },
        ],
      },
      {
        title: 'ByteBuffer',
        items: [
          { name: 'ByteBuffer', sig: 'class ByteBuffer', d: l('可変長バイトバッファ（メソッドチェーン対応）', 'Growable fluent byte builder') },
          { name: 'ByteBuffer.create', sig: 'ByteBuffer.create(): ByteBuffer', d: l('空のバッファを作成', 'Create an empty buffer') },
          { name: 'ByteBuffer.length', sig: 'length(): int', d: l('現在のバイト長', 'Current byte length') },
          { name: 'ByteBuffer.clear', sig: 'clear(): void', d: l('内容をクリア', 'Clear the buffer') },
          { name: 'ByteBuffer.writeU8', sig: 'writeU8(v: int): ByteBuffer', d: l('1 バイト書込', 'Write a byte') },
          { name: 'ByteBuffer.writeU16LE', sig: 'writeU16LE(v: int): ByteBuffer', d: l('LE uint16 書込', 'Write a little-endian u16') },
          { name: 'ByteBuffer.writeU16BE', sig: 'writeU16BE(v: int): ByteBuffer', d: l('BE uint16 書込', 'Write a big-endian u16') },
          { name: 'ByteBuffer.writeU32LE', sig: 'writeU32LE(v: int): ByteBuffer', d: l('LE uint32 書込', 'Write a little-endian u32') },
          { name: 'ByteBuffer.writeU32BE', sig: 'writeU32BE(v: int): ByteBuffer', d: l('BE uint32 書込', 'Write a big-endian u32') },
          { name: 'ByteBuffer.writeI64LE', sig: 'writeI64LE(v: int): ByteBuffer', d: l('LE int64 書込', 'Write a little-endian i64') },
          { name: 'ByteBuffer.writeI64BE', sig: 'writeI64BE(v: int): ByteBuffer', d: l('BE int64 書込', 'Write a big-endian i64') },
          { name: 'ByteBuffer.writeBytes', sig: 'writeBytes(data: uint8[]): ByteBuffer', d: l('バイト配列を追記', 'Append bytes') },
          { name: 'ByteBuffer.writeSlice', sig: 'writeSlice(slice: ByteSlice): ByteBuffer', d: l('ByteSlice を追記', 'Append a ByteSlice') },
          { name: 'ByteBuffer.writeUtf8', sig: 'writeUtf8(text: string): ByteBuffer', d: l('UTF-8 文字列を追記', 'Append UTF-8 text') },
          { name: 'ByteBuffer.asSlice', sig: 'asSlice(): ByteSlice', d: l('内容の ByteSlice ビュー', 'View the buffer as a ByteSlice') },
          { name: 'ByteBuffer.toBytes', sig: 'toBytes(): uint8[]', d: l('配列へコピー', 'Copy to a new array') },
          { name: 'ByteBuffer.toUtf8', sig: 'toUtf8(): string', d: l('UTF-8 文字列へ復号', 'Decode as UTF-8') },
          { name: 'ByteBuffer.hex', sig: 'hex(): string', d: l('16 進文字列へ変換', 'Hex representation') },
        ],
      },
    ],
  },
  {
    id: 'crypto',
    title: 'std:crypto',
    since: '1.0',
    summary: l('SHA-256、HMAC-SHA256、CRC32、FNV-1a 64、定数時間比較、OS CSPRNG', 'SHA-256, HMAC-SHA256, CRC32, FNV-1a 64, constant-time equal, OS CSPRNG'),
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'sha256', sig: 'sha256(data: uint8[]): uint8[]', d: l('SHA-256 ダイジェスト（FIPS 180-4）', 'SHA-256 digest (FIPS 180-4)') },
          { name: 'sha256Hex', sig: 'sha256Hex(text: string): string', d: l('文字列の SHA-256 を hex で返す', 'SHA-256 of a string as lowercase hex') },
          { name: 'hmacSha256', sig: 'hmacSha256(key: uint8[], data: uint8[]): uint8[]', d: l('HMAC-SHA256（RFC 2104）', 'HMAC-SHA256 (RFC 2104)') },
          { name: 'hmacSha256Hex', sig: 'hmacSha256Hex(key: string, data: string): string', d: l('HMAC-SHA256 を hex で返す', 'HMAC-SHA256 as lowercase hex') },
          { name: 'crc32', sig: 'crc32(data: uint8[]): int', d: l('CRC32 チェックサム', 'CRC32 checksum') },
          { name: 'fnv1a64', sig: 'fnv1a64(data: uint8[]): int', d: l('FNV-1a 64bit ハッシュ', 'FNV-1a 64-bit hash') },
          { name: 'constantTimeEqual', sig: 'constantTimeEqual(a: uint8[], b: uint8[]): bool', d: l('定数時間バイト比較', 'Constant-time byte comparison') },
          { name: 'uuidv4', sig: 'uuidv4(): string', d: l('UUID v4 生成（RFC 9562）', 'Generate UUID v4 (RFC 9562)'), since: '1.5' },
          { name: 'uuidv7', sig: 'uuidv7(): string', d: l('UUID v7 生成（Unix 時刻ベース、RFC 9562）', 'Generate time-ordered UUID v7 (RFC 9562)'), since: '1.5' },
          { name: 'randomBytes', sig: 'randomBytes(n: int): uint8[]', d: l('OS CSPRNG から n バイト生成（/dev/urandom、BCryptGenRandom）', 'Generate n OS-CSPRNG bytes (/dev/urandom, BCryptGenRandom)') },
          { name: 'chacha20Block', sig: 'chacha20Block(key: uint8[], counter: int, nonce: uint8[]): uint8[]', d: l('ChaCha20 単一ブロック関数（RFC 8439）', 'ChaCha20 single block function (RFC 8439)'), since: '1.5' },
          { name: 'chacha20Xor', sig: 'chacha20Xor(key: uint8[], counter: int, nonce: uint8[], data: uint8[]): uint8[]', d: l('ChaCha20 ストリーム XOR（RFC 8439）', 'ChaCha20 stream XOR (RFC 8439)'), since: '1.5' },
          { name: 'poly1305Tag', sig: 'poly1305Tag(key: uint8[], msg: uint8[]): uint8[]', d: l('Poly1305 MAC タグ生成（RFC 8439）', 'Poly1305 MAC tag generation (RFC 8439)'), since: '1.5' },
          { name: 'chacha20Poly1305Seal', sig: 'chacha20Poly1305Seal(key: uint8[], nonce: uint8[], aad: uint8[], plaintext: uint8[]): uint8[]', d: l('ChaCha20-Poly1305 AEAD 暗号化（RFC 8439）', 'ChaCha20-Poly1305 AEAD seal (RFC 8439)'), since: '1.5' },
          { name: 'chacha20Poly1305Open', sig: 'chacha20Poly1305Open(key: uint8[], nonce: uint8[], aad: uint8[], ciphertextAndTag: uint8[]): uint8[]?', d: l('ChaCha20-Poly1305 AEAD 検証・復号（RFC 8439）', 'ChaCha20-Poly1305 AEAD open (RFC 8439)'), since: '1.5' },
          { name: 'x25519', sig: 'x25519(scalar: uint8[], uCoord: uint8[]): uint8[]', d: l('X25519 スカラー倍（RFC 7748）', 'X25519 scalar multiplication (RFC 7748)'), since: '1.5' },
          { name: 'x25519PublicKey', sig: 'x25519PublicKey(secretKey: uint8[]): uint8[]', d: l('X25519 公開鍵導出（RFC 7748）', 'X25519 public key derivation (RFC 7748)'), since: '1.5' },
          { name: 'aes256EncryptBlock', sig: 'aes256EncryptBlock(key: uint8[], block: uint8[]): uint8[]', d: l('AES-256 単一ブロック暗号化（FIPS 197）', 'AES-256 single-block encryption (FIPS 197)'), since: '1.5' },
          { name: 'aes256GcmSeal', sig: 'aes256GcmSeal(key: uint8[], iv: uint8[], aad: uint8[], plaintext: uint8[]): uint8[]', d: l('AES-256-GCM AEAD 暗号化（NIST SP 800-38D）', 'AES-256-GCM AEAD seal (NIST SP 800-38D)'), since: '1.5' },
          { name: 'aes256GcmOpen', sig: 'aes256GcmOpen(key: uint8[], iv: uint8[], aad: uint8[], ciphertextAndTag: uint8[]): uint8[]?', d: l('AES-256-GCM AEAD 検証・復号（NIST SP 800-38D）', 'AES-256-GCM AEAD open (NIST SP 800-38D)'), since: '1.5' },
          { name: 'sha512', sig: 'sha512(data: uint8[]): uint8[]', d: l('SHA-512 ダイジェスト（FIPS 180-4）', 'SHA-512 digest (FIPS 180-4)'), since: '1.5' },
          { name: 'ed25519PublicKey', sig: 'ed25519PublicKey(seed: uint8[]): uint8[]', d: l('Ed25519 公開鍵導出（RFC 8032）', 'Ed25519 public key derivation (RFC 8032)'), since: '1.5' },
          { name: 'ed25519Sign', sig: 'ed25519Sign(seed: uint8[], msg: uint8[]): uint8[]', d: l('Ed25519 署名生成（RFC 8032）', 'Ed25519 signature generation (RFC 8032)'), since: '1.5' },
          { name: 'ed25519Verify', sig: 'ed25519Verify(pubKey: uint8[], msg: uint8[], sig: uint8[]): bool', d: l('Ed25519 署名検証（RFC 8032）', 'Ed25519 signature verification (RFC 8032)'), since: '1.5' },
          { name: 'blake2b', sig: 'blake2b(data: uint8[], outLen: int): uint8[]', d: l('BLAKE2b ダイジェスト（RFC 7693）', 'BLAKE2b digest (RFC 7693)'), since: '1.5' },
          { name: 'argon2id', sig: 'argon2id(password: uint8[], salt: uint8[], secret: uint8[], ad: uint8[], timeCost: int, memKiB: int, parallelism: int, tagLen: int): uint8[]', d: l('Argon2id 鍵導出（RFC 9106）', 'Argon2id key derivation (RFC 9106)'), since: '1.5' },
        ],
      },
    ],
  },
  {
    id: 'sync',
    title: 'std:sync',
    since: '1.0',
    summary: l('Mutex、RwLock、CancelSource/CancelToken、TaskGroup、atomic 値（独自構文なし）', 'Mutex, RwLock, CancelSource/CancelToken, TaskGroup, atomic values (zero custom syntax)'),
    groups: [
      {
        title: l('チャネル・Mutex', 'Channels & mutexes'),
        items: [
          { name: 'makeChannel', sig: 'makeChannel<T>(): Channel<T>', d: l('型付きチャネルを作成', 'Create a typed channel') },
          { name: 'Mutex', sig: 'class Mutex<T>', d: l('排他ロック付き値', 'Mutually exclusive value') },
          { name: 'Mutex.lock', sig: 'lock(): void / unlock(): void', d: l('手動ロック／解除', 'Manual lock / unlock') },
          { name: 'Mutex.get', sig: 'get(): T / set(next: T): void', d: l('ロック下で値取得／設定', 'Read / write the value under the lock') },
          { name: 'Mutex.update', sig: 'update(fn: (v: T) => T): T', d: l('ロック下で更新し新値を返す', 'Update under the lock and return the new value') },
          { name: 'Mutex.withLock', sig: 'withLock(fn: (v: T) => T): T', d: l('ロック下で関数を実行', 'Run a function under the lock') },
          { name: 'RwLock', sig: 'class RwLock<T> { read(fn): T; write(fn): void; close(): void }', d: l('読み取り／書き込みロック', 'Read-write lock') },
        ],
      },
      {
        title: l('キャンセル・タスク管理', 'Cancellation & tasks'),
        items: [
          { name: 'CancelSource', sig: 'class CancelSource { token(): CancelToken; cancel(): void; isCancelled(): bool; close(): void }', d: l('キャンセルの発行元', 'Cancellation source') },
          { name: 'CancelToken', sig: 'class CancelToken { isCancelled(): bool; throwIfCancelled(): void }', d: l('キャンセル確認トークン', 'Cancellation token') },
          { name: 'TaskGroup', sig: 'class TaskGroup<T> { add(task: Promise<T>): void; awaitAll(): Promise<T[]>; token(): CancelToken; cancel(): void; close(): void }', d: l('タスク集約とキャンセル伝播', 'Task group with cancellation') },
        ],
      },
      {
        title: l('アトミック・同期プリミティブ', 'Atomics & primitives'),
        items: [
          { name: 'AtomicInt', sig: 'class AtomicInt { load(): int; store(v): void; add(d): int; sub(d): int; compareAndSwap(expected, desired): bool; close(): void }', d: l('アトミック整数', 'Atomic integer') },
          { name: 'Once', sig: 'class Once { call(fn: () => void): bool; isDone(): bool; close(): void }', d: l('1 回だけ実行', 'One-shot initialization') },
          { name: 'WaitGroup', sig: 'class WaitGroup { add(delta: int): void; done(): void; pending(): int; isDone(): bool; close(): void }', d: l('完了待ちバリア', 'Wait barrier') },
        ],
      },
    ],
  },
  {
    id: 'ui',
    title: 'std:ui',
    since: '1.0',
    summary: l('外部レンダラ非依存のゼロ VDOM Signal と JSX 対応 UiNode', 'Decoupled zero-VDOM reactive Signal and fluent JSX UiNode tree builders'),
    example: 'jsx-lang.ers',
    groups: [
      {
        title: l('リアクティブ', 'Reactivity'),
        items: [
          { name: 'signal', sig: 'signal<T>(initial: T): Signal<T>', d: l('シグナルを作成', 'Create a signal') },
          { name: 'computed', sig: 'computed<T>(fn: () => T): Signal<T>', d: l('派生シグナルを作成', 'Create a derived signal') },
          { name: 'onSignal', sig: 'onSignal<T>(s: Signal<T>, fn: (v: T) => void): void', d: l('購読して現在値で即時通知', 'Subscribe and emit the current value immediately') },
          { name: 'batch', sig: 'batch(fn: () => void): void', d: l('通知をバッチ化', 'Batch notifications') },
          { name: 'Signal', sig: 'class Signal<T> { get(): T; set(next: T): void; update(fn): T; subscribe(fn): void }', d: l('リアクティブ値', 'Reactive value') },
        ],
      },
      {
        title: l('UiNode ビルダー', 'UiNode builders'),
        items: [
          { name: 'UiNode', sig: 'class UiNode', d: l('仮想 DOM なしの UI ツリーノード', 'Zero-VDOM UI tree node') },
          { name: 'UiNode.prop', sig: 'prop(key: string, value: string): UiNode', d: l('任意プロパティを設定', 'Set an arbitrary prop') },
          { name: 'UiNode.id', sig: 'id(value: string): UiNode', d: l('ID を設定', 'Set id') },
          { name: 'UiNode.className', sig: 'className(value: string): UiNode', d: l('クラス名を設定', 'Set class name') },
          { name: 'UiNode.title', sig: 'title(value: string): UiNode', d: l('タイトルを設定', 'Set title') },
          { name: 'UiNode.bg', sig: 'bg(value: string): UiNode', d: l('背景色を設定', 'Set background color') },
          { name: 'UiNode.color', sig: 'color(value: string): UiNode', d: l('文字色を設定', 'Set text color') },
          { name: 'UiNode.borderColor', sig: 'borderColor(value: string): UiNode', d: l('枠線色を設定', 'Set border color') },
          { name: 'UiNode.borderWidth', sig: 'borderWidth(value: int): UiNode', d: l('枠線幅を設定', 'Set border width') },
          { name: 'UiNode.border', sig: 'border(width: int, col: string): UiNode', d: l('枠線幅と色をまとめて設定', 'Set border width and color') },
          { name: 'UiNode.radius', sig: 'radius(value: int): UiNode', d: l('角丸半径を設定', 'Set corner radius') },
          { name: 'UiNode.fontSize', sig: 'fontSize(value: int): UiNode', d: l('文字サイズを設定', 'Set font size') },
          { name: 'UiNode.align', sig: 'align(value: string): UiNode', d: l('主軸直交方向の揃えを設定', 'Set cross-axis alignment') },
          { name: 'UiNode.justify', sig: 'justify(value: string): UiNode', d: l('主軸方向の揃えを設定', 'Set main-axis alignment') },
          { name: 'UiNode.flex', sig: 'flex(value: int): UiNode', d: l('flex 係数を設定', 'Set flex factor') },
          { name: 'UiNode.value', sig: 'value(v: int): UiNode', d: l('Progress の値を設定', 'Set progress value') },
          { name: 'UiNode.max', sig: 'max(v: int): UiNode', d: l('Progress の最大値を設定', 'Set progress maximum') },
          { name: 'UiNode.padding', sig: 'padding(value: int): UiNode', d: l('パディングを設定', 'Set padding') },
          { name: 'UiNode.gap', sig: 'gap(value: int): UiNode', d: l('子要素間隔を設定', 'Set gap between children') },
          { name: 'UiNode.width', sig: 'width(value: int): UiNode', d: l('幅を設定', 'Set width') },
          { name: 'UiNode.height', sig: 'height(value: int): UiNode', d: l('高さを設定', 'Set height') },
          { name: 'UiNode.text', sig: 'text(value: string): UiNode', d: l('テキストを設定', 'Set text') },
          { name: 'UiNode.child', sig: 'child(node: UiNode): UiNode', d: l('子ノードを追加', 'Append a child node') },
          { name: 'UiNode.addChildren', sig: 'addChildren(nodes: UiNode[]): UiNode', d: l('複数の子ノードを追加', 'Append multiple children') },
          { name: 'UiNode.nodeCount', sig: 'nodeCount(): int', d: l('サブツリーのノード数', 'Number of nodes in the subtree') },
          { name: 'UiNode.toDebugString', sig: 'toDebugString(): string', d: l('デバッグ用文字列', 'Debug rendering') },
        ],
      },
      {
        title: l('要素・レイアウト', 'Elements & layout'),
        items: [
          { name: 'renderToString', sig: 'renderToString(node: UiNode): string', d: l('ツリーを文字列へ描画', 'Render a tree to a string') },
          { name: 'Box / Row / Column / VStack / HStack', sig: 'Box(), Row(), Column(), VStack(), HStack(): UiNode', d: l('レイアウトプリミティブ', 'Layout primitive constructors') },
          { name: 'Window / Card / Badge / Progress / Spacer', sig: 'Window(), Card(), Badge(), Progress(), Spacer(): UiNode', d: l('UI プリミティブ', 'UI primitive constructors') },
          { name: 'Label / Button / Text / Fragment', sig: 'Label(), Button(), Text(), Fragment(), fragment(): UiNode', d: l('その他の要素コンストラクタ', 'Other element constructors') },
          { name: 'computeLayout', sig: 'computeLayout(root: UiNode, x: float64, y: float64, w: float64, h: float64): LayoutRect[]', d: l('レイアウト矩形を計算', 'Compute layout rectangles') },
          { name: 'LayoutRect', sig: 'class LayoutRect { kind, text, x, y, w, h, bg, color, ... }', d: l('レイアウト済み矩形', 'Computed layout rectangle') },
        ],
      },
    ],
  },
  {
    id: 'dom',
    title: 'std:dom',
    since: '1.0',
    summary: l('wasm32 向け軽量 HTML / DOM ビルダー', 'Lightweight HTML/DOM builder for wasm32'),
    example: 'wasm-browser.ers',
    groups: [
      {
        title: l('要素・関数', 'Element & functions'),
        items: [
          { name: 'Element', sig: 'class Element { tag, attrs, children, textContent, isText }', d: l('HTML 要素ノード', 'HTML element node') },
          { name: 'Element.id', sig: 'id(value: string): Element', d: l('id 属性を設定', 'Set the id attribute') },
          { name: 'Element.className', sig: 'className(value: string): Element', d: l('class 属性を設定', 'Set the class attribute') },
          { name: 'Element.style', sig: 'style(value: string): Element', d: l('style 属性を設定', 'Set the style attribute') },
          { name: 'Element.attr', sig: 'attr(name: string, value: string): Element', d: l('任意属性を設定', 'Set an arbitrary attribute') },
          { name: 'Element.child', sig: 'child(node: Element): Element', d: l('子要素を追加', 'Append a child') },
          { name: 'Element.text', sig: 'text(value: string): Element', d: l('テキスト内容を設定', 'Set text content') },
          { name: 'Element.toHtml', sig: 'toHtml(): string', d: l('HTML 文字列へ変換', 'Serialize to HTML') },
          { name: 'toHtml', sig: 'toHtml(node: Element): string', d: l('HTML 文字列へ変換', 'Serialize a node to HTML') },
          { name: 'mount', sig: 'mount(node: Element, selector: string): string', d: l('マウント用 HTML 断片を返す', 'Return a mount HTML fragment for a selector') },
          { name: 'text / fragment', sig: 'text(value: string): Element / fragment(): Element', d: l('テキスト／フラグメントノード', 'Text / fragment nodes') },
          { name: 'div / span / p / h1..h3 / button / section / header / footer / main / ul / li', sig: 'div(), span(), p(), h1(), h2(), h3(), button(), section(), header(), footer(), main(), ul(), li(): Element', d: l('HTML 要素コンストラクタ', 'HTML element constructors') },
        ],
      },
    ],
  },
  {
    id: 'wasm',
    title: 'std:wasm',
    since: '1.0',
    summary: l('fuel・メモリ上限および文字列マーシャリング付き .wasm サンドボックス実行', 'Sandboxed .wasm loader with fuel/memory limits and string marshaling'),
    notes: [
      l(
        'ネイティブ実行ファイルから .wasm を動的呼び出しできます。コンパイル時の静的インポート（import { add } from "./math.wasm"）も別途サポートされています。',
        'Invoke .wasm modules dynamically from native binaries. Compile-time static imports (import { add } from "./math.wasm") are also supported.',
      ),
    ],
    example: 'wasm-instance.txt',
    groups: [
      {
        title: l('読み込み・呼び出し', 'Loading & calls'),
        items: [
          { name: 'WasmInstance.loadFile', sig: 'WasmInstance.loadFile(path: string): WasmInstance', d: l('ファイルから .wasm を読み込む', 'Load a .wasm module from a file') },
          { name: 'WasmInstance.loadBytes', sig: 'WasmInstance.loadBytes(bytes: uint8[]): WasmInstance', d: l('バイト列から .wasm を読み込む', 'Load a .wasm module from bytes') },
          { name: 'WasmInstance.call', sig: 'call(name: string, args: int[]): int', d: l('整数引数で関数を呼び出す', 'Call an exported function with integer arguments') },
          { name: 'WasmInstance.callF64', sig: 'callF64(name: string, args: float[]): float', d: l('浮動小数引数で関数を呼び出す', 'Call an exported function with float arguments') },
        ],
      },
      {
        title: l('メモリ・文字列', 'Memory & strings'),
        items: [
          { name: 'WasmInstance.memorySize', sig: 'memorySize(): int', d: l('線形メモリのバイト長', 'Linear memory size in bytes') },
          { name: 'WasmInstance.memoryRead', sig: 'memoryRead(offset: int, len: int): uint8[]', d: l('メモリを読み出す', 'Read memory bytes') },
          { name: 'WasmInstance.memoryWrite', sig: 'memoryWrite(offset: int, data: uint8[]): void', d: l('メモリへ書き込む', 'Write memory bytes') },
          { name: 'WasmInstance.writeString', sig: 'writeString(offset: int, text: string): int', d: l('UTF-8 文字列を書き込む', 'Write a UTF-8 string') },
          { name: 'WasmInstance.readString', sig: 'readString(offset: int, len: int): string', d: l('UTF-8 文字列を読み出す', 'Read a UTF-8 string') },
          { name: 'WasmInstance.writeCString', sig: 'writeCString(offset: int, text: string): int', d: l('NUL 終端文字列を書き込む', 'Write a NUL-terminated string') },
          { name: 'WasmInstance.readCString', sig: 'readCString(offset: int, maxLen: int): string', d: l('NUL 終端文字列を読み出す', 'Read a NUL-terminated string') },
        ],
      },
      {
        title: l('サンドボックス制御', 'Sandbox controls'),
        items: [
          { name: 'WasmInstance.setFuel', sig: 'setFuel(steps: int): void', d: l('実行ステップ上限を設定', 'Set the execution fuel limit') },
          { name: 'WasmInstance.remainingFuel', sig: 'remainingFuel(): int', d: l('残り fuel', 'Remaining fuel') },
          { name: 'WasmInstance.setMaxMemoryPages', sig: 'setMaxMemoryPages(pages: int): void', d: l('最大メモリページ数を設定', 'Set the maximum memory pages') },
          { name: 'WasmInstance.close', sig: 'close(): void', d: l('インスタンスを解放', 'Release the instance') },
        ],
      },
    ],
  },
  {
    id: 'net',
    title: 'std:net',
    since: '1.0',
    summary: l('クロスプラットフォーム TCP/UDP ソケット（POSIX + Win32）', 'Cross-platform TCP and UDP sockets (POSIX + Win32)'),
    groups: [
      {
        title: 'TcpStream',
        items: [
          { name: 'TcpStream.connect', sig: 'TcpStream.connect(host: string, port: int, timeoutMs?: int): TcpStream', d: l('TCP 接続を開く（省略可能なタイムアウト ms 指定）', 'Open a TCP connection (optional timeout in ms)') },
          { name: 'TcpStream.setTimeout', sig: 'setTimeout(timeoutMs: int): void', d: l('送受信タイムアウト（ms）を設定（v1.5+）', 'Set read/write timeout in milliseconds (v1.5+)'), since: '1.5' },
          { name: 'TcpStream.read', sig: 'read(maxBytes: int): uint8[]', d: l('最大 maxBytes 読み取る', 'Read up to maxBytes') },
          { name: 'TcpStream.readAll', sig: 'readAll(): uint8[]', d: l('EOF まで読み取る', 'Read until EOF') },
          { name: 'TcpStream.write', sig: 'write(data: uint8[]): int', d: l('バイト列を書き込む', 'Write bytes') },
          { name: 'TcpStream.writeString', sig: 'writeString(text: string): int', d: l('文字列を書き込む', 'Write a string') },
          { name: 'TcpStream.readString', sig: 'readString(maxBytes: int): string', d: l('文字列として読み取る', 'Read as a string') },
          { name: 'TcpStream.close', sig: 'close(): void', d: l('接続を閉じる', 'Close the stream') },
        ],
      },
      {
        title: 'TcpListener / UdpSocket',
        items: [
          { name: 'TcpListener.bind', sig: 'TcpListener.bind(host: string, port: int): TcpListener', d: l('待ち受けソケットを作成', 'Bind a listening socket') },
          { name: 'TcpListener.localPort', sig: 'localPort(): int', d: l('実際の待ち受けポート', 'Bound local port') },
          { name: 'TcpListener.accept', sig: 'accept(): TcpStream', d: l('接続を受理', 'Accept a connection') },
          { name: 'TcpListener.close', sig: 'close(): void', d: l('リスナーを閉じる', 'Close the listener') },
          { name: 'UdpSocket.bind', sig: 'UdpSocket.bind(host: string, port: int): UdpSocket', d: l('UDP ソケットを作成', 'Bind a UDP socket') },
          { name: 'UdpSocket.localPort', sig: 'localPort(): int', d: l('ローカルポート', 'Local port') },
          { name: 'UdpSocket.sendTo', sig: 'sendTo(host: string, port: int, data: uint8[]): int', d: l('データグラムを送信', 'Send a datagram') },
          { name: 'UdpSocket.recvFrom', sig: 'recvFrom(maxBytes: int): uint8[]', d: l('データグラムを受信', 'Receive a datagram') },
          { name: 'UdpSocket.close', sig: 'close(): void', d: l('ソケットを閉じる', 'Close the socket') },
        ],
      },
    ],
  },
  {
    id: 'http',
    title: 'std:http',
    since: '1.0',
    summary: l('std:net 上の軽量 HTTP/1.1 クライアント・サーバーと HTTPS クライアント', 'Lightweight HTTP/1.1 client and server built on std:net, plus an HTTPS client'),
    example: 'http.txt',
    groups: [
      {
        title: l('リクエスト・レスポンス', 'Request & response'),
        items: [
          { name: 'HttpRequest', sig: 'class HttpRequest { method, path, version, headerKeys, headerValues, body; header(name): string? }', d: l('HTTP リクエスト', 'HTTP request') },
          { name: 'HttpResponse', sig: 'class HttpResponse { status, statusText, contentType, body }', d: l('HTTP レスポンス', 'HTTP response') },
          { name: 'HttpResponse.text', sig: 'HttpResponse.text(body: string): HttpResponse', d: l('text/plain レスポンスを作成', 'Create a text/plain response') },
          { name: 'HttpResponse.json', sig: 'HttpResponse.json(body: string): HttpResponse', d: l('application/json レスポンスを作成', 'Create an application/json response') },
          { name: 'HttpResponse.notFound', sig: 'HttpResponse.notFound(): HttpResponse', d: l('404 レスポンス', '404 response') },
          { name: 'HttpResponse.badRequest', sig: 'HttpResponse.badRequest(msg: string): HttpResponse', d: l('400 レスポンス', '400 response') },
          { name: 'HttpResponse.internalError', sig: 'HttpResponse.internalError(msg: string): HttpResponse', d: l('500 レスポンス', '500 response') },
          { name: 'parseHttpRequest', sig: 'parseHttpRequest(raw: string): HttpRequest', d: l('生 HTTP リクエストを解析', 'Parse a raw HTTP request') },
          { name: 'formatHttpResponse', sig: 'formatHttpResponse(res: HttpResponse): string', d: l('レスポンスをワイヤ形式へ整形', 'Serialize a response to wire format') },
          { name: 'parseQuery', sig: 'parseQuery(rawPath: string): Map<string, string>', d: l('クエリ文字列を解析', 'Parse a query string into a Map') },
        ],
      },
      {
        title: l('サーバー・ルーター', 'Server & router'),
        items: [
          { name: 'HttpServer', sig: 'HttpServer.bind(host: string, port: int): HttpServer', d: l('HTTP サーバーを作成', 'Bind an HTTP server') },
          { name: 'HttpServer.localPort', sig: 'localPort(): int', d: l('待ち受けポート', 'Bound local port') },
          { name: 'HttpServer.serveOnce', sig: 'serveOnce(handler: (req: HttpRequest) => HttpResponse): void', d: l('1 リクエスト処理', 'Handle a single request') },
          { name: 'HttpServer.serve', sig: 'serve(handler: (req: HttpRequest) => HttpResponse): void', d: l('リクエストを処理し続ける', 'Serve requests in a loop') },
          { name: 'HttpServer.close', sig: 'close(): void', d: l('サーバーを閉じる', 'Close the server') },
          { name: 'HttpRouter', sig: 'new HttpRouter()', d: l('チェーンメソッド式ルーター', 'Fluent router') },
          { name: 'HttpRouter.get', sig: 'get(path: string, handler): HttpRouter', d: l('GET ルートを追加', 'Add a GET route') },
          { name: 'HttpRouter.post', sig: 'post(path: string, handler): HttpRouter', d: l('POST ルートを追加', 'Add a POST route') },
          { name: 'HttpRouter.route', sig: 'route(method: string, path: string, handler): HttpRouter', d: l('任意メソッドのルートを追加', 'Add a route for any method') },
          { name: 'HttpRouter.handle', sig: 'handle(req: HttpRequest): HttpResponse', d: l('リクエストを振り分け', 'Dispatch a request') },
        ],
      },
      {
        title: l('クライアント（HTTP / HTTPS）', 'Client (HTTP / HTTPS)'),
        items: [
          { name: 'httpRequest', sig: 'httpRequest(host, port, method, path, body): HttpResponse', d: l('同期 HTTP リクエスト', 'Synchronous HTTP request') },
          { name: 'httpGet', sig: 'httpGet(host, port, path): HttpResponse', d: l('GET リクエスト', 'HTTP GET') },
          { name: 'httpPost', sig: 'httpPost(host, port, path, body): HttpResponse', d: l('POST リクエスト', 'HTTP POST') },
          { name: 'HttpBytesResponse', sig: 'class HttpBytesResponse { status, statusText, contentType, body: uint8[] }', d: l('バイナリ本文のレスポンス（v1.4+）', 'Binary-body response (v1.4+)'), since: '1.4' },
          { name: 'httpRequestBytes', sig: 'httpRequestBytes(host, port, method, path, body: uint8[], headers?): HttpBytesResponse', d: l('バイナリ本文・追加ヘッダー対応の HTTP リクエスト（v1.4+）', 'HTTP request with binary body and extra headers (v1.4+)'), since: '1.4' },
          { name: 'httpGetBytes', sig: 'httpGetBytes(host, port, path, headers?): HttpBytesResponse', d: l('バイナリ GET（v1.4+）', 'Binary HTTP GET (v1.4+)'), since: '1.4' },
          { name: 'httpPostBytes', sig: 'httpPostBytes(host, port, path, body: uint8[], headers?): HttpBytesResponse', d: l('バイナリ POST（v1.4+）', 'Binary HTTP POST (v1.4+)'), since: '1.4' },
          { name: 'httpsRequest', sig: 'httpsRequest(host, port, method, path, body, headers?): HttpResponse', d: l('HTTPS リクエスト（TLS はシステム curl に委譲・v1.4+）', 'HTTPS request (TLS delegated to system curl; v1.4+)'), since: '1.4' },
          { name: 'httpsGet', sig: 'httpsGet(host, port, path, headers?): HttpResponse', d: l('HTTPS GET（v1.4+）', 'HTTPS GET (v1.4+)'), since: '1.4' },
          { name: 'httpsPost', sig: 'httpsPost(host, port, path, body, headers?): HttpResponse', d: l('HTTPS POST（v1.4+）', 'HTTPS POST (v1.4+)'), since: '1.4' },
          { name: 'httpsRequestBytes', sig: 'httpsRequestBytes(host, port, method, path, body, headers?): HttpBytesResponse', d: l('バイナリ HTTPS リクエスト（v1.4+）', 'Binary HTTPS request (v1.4+)'), since: '1.4' },
          { name: 'httpsGetBytes', sig: 'httpsGetBytes(host, port, path, headers?): HttpBytesResponse', d: l('バイナリ HTTPS GET（v1.4+）', 'Binary HTTPS GET (v1.4+)'), since: '1.4' },
        ],
      },
    ],
  },
  {
    id: 'sqlite',
    title: 'std:sqlite',
    since: '1.0',
    summary: l('c:sqlite3.h 直接バインディングの SQLite ラッパー（--link sqlite3）', 'Direct c:sqlite3.h SQLite database wrapper (--link sqlite3)'),
    notes: [
      l('ビルド時に --link sqlite3 が必要です。', 'Requires --link sqlite3 at build time.'),
    ],
    groups: [
      {
        title: l('データベース・行', 'Database & rows'),
        items: [
          { name: 'Database.open', sig: 'Database.open(path: string): Database', d: l('データベースを開く', 'Open a SQLite database') },
          { name: 'Database.exec', sig: 'exec(sql: string): void', d: l('SQL を実行', 'Execute SQL') },
          { name: 'Database.query', sig: 'query(sql: string): SqliteRow[]', d: l('クエリを実行して行を返す', 'Run a query and return rows') },
          { name: 'Database.lastError', sig: 'lastError(): string', d: l('直近のエラーメッセージ', 'Last error message') },
          { name: 'Database.close', sig: 'close(): void', d: l('データベースを閉じる', 'Close the database') },
          { name: 'SqliteRow', sig: 'class SqliteRow { columns: string[]; values: string[]; get(column: string): string? }', d: l('結果行', 'Result row') },
        ],
      },
    ],
  },
  {
    id: 'compress',
    title: 'std:compress',
    since: '1.5',
    summary: l('Adler-32、DEFLATE、zlib、gzip、POSIX ustar tar（純 ErisScript）', 'Adler-32, DEFLATE, zlib, gzip, and POSIX ustar tar (pure ErisScript)'),
    groups: [
      {
        title: l('関数・クラス', 'Functions & classes'),
        items: [
          { name: 'adler32', sig: 'adler32(data: uint8[]): int', d: l('Adler-32 チェックサム', 'Adler-32 checksum') },
          { name: 'inflate', sig: 'inflate(data: uint8[]): uint8[]', d: l('DEFLATE 展開（block type 0/1/2）', 'DEFLATE inflate (block types 0/1/2)') },
          { name: 'deflateStored', sig: 'deflateStored(data: uint8[]): uint8[]', d: l('DEFLATE stored ブロック圧縮', 'DEFLATE stored-block output') },
          { name: 'deflate', sig: 'deflate(data: uint8[]): uint8[]', d: l('DEFLATE 圧縮', 'DEFLATE compress') },
          { name: 'zlibCompress', sig: 'zlibCompress(data: uint8[]): uint8[]', d: l('zlib 圧縮', 'zlib compress') },
          { name: 'zlibDecompress', sig: 'zlibDecompress(data: uint8[]): uint8[]', d: l('zlib 展開', 'zlib decompress') },
          { name: 'gzipCompress', sig: 'gzipCompress(data: uint8[]): uint8[]', d: l('gzip 圧縮', 'gzip compress') },
          { name: 'gzipDecompress', sig: 'gzipDecompress(data: uint8[]): uint8[]', d: l('gzip 展開', 'gzip decompress') },
          { name: 'TarEntry', sig: 'class TarEntry { name: string; data: uint8[]; mode: int }', d: l('tar アーカイブエントリ', 'POSIX ustar tar entry') },
          { name: 'tarPack', sig: 'tarPack(entries: TarEntry[]): uint8[]', d: l('POSIX ustar tar パック', 'POSIX ustar tar pack') },
          { name: 'tarUnpack', sig: 'tarUnpack(archive: uint8[]): TarEntry[]', d: l('POSIX ustar tar アンパック', 'POSIX ustar tar unpack') },
        ],
      },
    ],
  },
  {
    id: 'arena',
    title: 'std:arena',
    since: '1.5',
    summary: l('バンプ割り当てアリーナ・スコープ再利用', 'Bump-allocated Arena, ArenaSlice, ArenaMark, and withArena'),
    groups: [
      {
        title: l('型・関数', 'Types & functions'),
        items: [
          { name: 'ArenaSlice', sig: 'struct ArenaSlice { slabIndex: int; offset: int; length: int }', d: l('アリーナ内スライス記述子', 'Slice descriptor within an Arena') },
          { name: 'ArenaMark', sig: 'struct ArenaMark { slabIndex: int; offset: int; totalUsed: int }', d: l('save/restore 用マーク', 'Saved bump-allocator mark') },
          { name: 'withArena', sig: 'withArena<T>(initialCapacity: int, fn: (a: Arena) => T): T', d: l('スコープ付きアリーナ実行', 'Run callback with scoped Arena') },
        ],
      },
      {
        title: 'Arena',
        items: [
          { name: 'Arena', sig: 'new Arena(initialCapacity: int = 4096)', d: l('スラブ再利用型アリーナを作成', 'Create a slab-reusing bump arena') },
          { name: 'Arena.alloc', sig: 'alloc(size: int, align: int = 8): ArenaSlice', d: l('アライメント付き領域を確保', 'Allocate aligned slice') },
          { name: 'Arena.allocZeroed', sig: 'allocZeroed(size: int, align: int = 8): ArenaSlice', d: l('ゼロ初期化領域を確保', 'Allocate zero-filled slice') },
          { name: 'Arena.allocBytes', sig: 'allocBytes(data: uint8[], align: int = 1): ArenaSlice', d: l('バイト列をコピー確保', 'Copy bytes into arena') },
          { name: 'Arena.readBytes', sig: 'readBytes(s: ArenaSlice): uint8[]', d: l('スライスをバイト列で読取', 'Read slice as bytes') },
          { name: 'Arena.allocString', sig: 'allocString(text: string): ArenaSlice', d: l('UTF-8 文字列を格納', 'Store UTF-8 string in arena') },
          { name: 'Arena.readString', sig: 'readString(s: ArenaSlice): string', d: l('スライスを文字列で読取', 'Read slice as UTF-8 string') },
          { name: 'Arena.writeByte', sig: 'writeByte(s: ArenaSlice, relOffset: int, val: int): void', d: l('スライス内 1 バイト書込', 'Write byte at relative offset') },
          { name: 'Arena.readByte', sig: 'readByte(s: ArenaSlice, relOffset: int): int', d: l('スライス内 1 バイト読取', 'Read byte at relative offset') },
          { name: 'Arena.save', sig: 'save(): ArenaMark', d: l('現在位置を記録', 'Save current allocator mark') },
          { name: 'Arena.restore', sig: 'restore(mark: ArenaMark): void', d: l('記録位置へ巻き戻し', 'Restore allocator to mark') },
          { name: 'Arena.reset', sig: 'reset(): void', d: l('全領域を再利用可能に戻す', 'Reset arena for reuse') },
          { name: 'Arena.shrink', sig: 'shrink(): void', d: l('余剰スラブを解放', 'Release extra slabs') },
          { name: 'Arena.bytesUsed', sig: 'bytesUsed(): int', d: l('使用中バイト数', 'Bytes currently used') },
          { name: 'Arena.bytesPeak', sig: 'bytesPeak(): int', d: l('最大使用バイト数', 'Peak bytes used') },
          { name: 'Arena.bytesCapacity', sig: 'bytesCapacity(): int', d: l('確保済み容量（バイト）', 'Total slab capacity in bytes') },
          { name: 'Arena.slabCount', sig: 'slabCount(): int', d: l('スラブ数', 'Number of allocated slabs') },
        ],
      },
    ],
  },
  {
    id: 'concurrency',
    title: 'std:concurrency',
    since: '1.5',
    summary: l('CancelToken、CancelSource、TaskGroup、タイムアウト期限', 'CancelToken, CancelSource, TaskGroup, and timeout deadlines'),
    groups: [
      {
        title: 'CancelToken',
        items: [
          { name: 'CancelToken.isCancelled', sig: 'isCancelled(): bool', d: l('キャンセル済みまたは期限超過か判定', 'Check if cancelled or past deadline') },
          { name: 'CancelToken.reason', sig: 'reason(): string', d: l('キャンセル理由文字列', 'Cancellation reason') },
          { name: 'CancelToken.remainingMs', sig: 'remainingMs(): int', d: l('期限までの残りミリ秒', 'Remaining time until deadline (ms)') },
          { name: 'CancelToken.throwIfCancelled', sig: 'throwIfCancelled(): void', d: l('キャンセル時に Error を送出', 'Throw Error if cancelled') },
          { name: 'CancelToken.onCancel', sig: 'onCancel(cb: () => void): void', d: l('キャンセル時コールバック登録', 'Register cancellation callback') },
        ],
      },
      {
        title: 'CancelSource / TaskGroup',
        items: [
          { name: 'CancelSource', sig: 'new CancelSource(deadlineMs: int)', d: l('キャンセル発生源を作成', 'Create cancellation token source') },
          { name: 'CancelSource.token', sig: 'token(): CancelToken', d: l('トークンを取得', 'Get associated CancelToken') },
          { name: 'CancelSource.cancel', sig: 'cancel(reason: string = "cancelled"): void', d: l('キャンセルを発行', 'Trigger cancellation') },
          { name: 'TaskGroup', sig: 'new TaskGroup()', d: l('構造化タスクグループを作成', 'Create structured task group') },
          { name: 'TaskGroup.token', sig: 'token(): CancelToken', d: l('グループ共通の CancelToken', 'Group CancelToken') },
          { name: 'TaskGroup.spawn', sig: 'spawn(fn: (tok: CancelToken) => void): void', d: l('タスクを登録', 'Register task callback') },
          { name: 'TaskGroup.cancel', sig: 'cancel(reason: string = "group cancelled"): void', d: l('グループ全体をキャンセル', 'Cancel all tasks in group') },
          { name: 'TaskGroup.runAll', sig: 'runAll(): void', d: l('全タスクを実行', 'Execute all registered tasks') },
          { name: 'TaskGroup.completedCount', sig: 'completedCount(): int', d: l('完了タスク数', 'Number of completed tasks') },
        ],
      },
    ],
  },
  {
    id: 'ffi',
    title: 'std:ffi',
    since: '1.5',
    summary: l('動的ライブラリロード (DynamicLibrary)・ビットフィールド・アライメント', 'Dynamic library loading (DynamicLibrary), bitfields, and alignment'),
    groups: [
      {
        title: 'DynamicLibrary',
        items: [
          { name: 'DynamicLibrary', sig: 'new DynamicLibrary(handle: ptr<void>, path: string, owned: bool)', d: l('共有ライブラリラッパ', 'Shared library wrapper') },
          { name: 'DynamicLibrary.symbol', sig: 'symbol(name: string): ptr<void>?', d: l('シンボルアドレスを取得', 'Resolve exported symbol pointer') },
          { name: 'DynamicLibrary.isOpen', sig: 'isOpen(): bool', d: l('オープン状態か確認', 'Check if library handle is open') },
          { name: 'DynamicLibrary.close', sig: 'close(): void', d: l('ハンドルを解放', 'Close library handle') },
        ],
      },
      {
        title: l('ビット・アライメント関数', 'Bitfield & alignment helpers'),
        items: [
          { name: 'bitMask', sig: 'bitMask(width: int): int', d: l('ビットマスク生成', 'Generate bit mask') },
          { name: 'getBitfield', sig: 'getBitfield(word: int, offset: int, width: int): int', d: l('ビットフィールド抽出', 'Extract bitfield') },
          { name: 'setBitfield', sig: 'setBitfield(word: int, offset: int, width: int, value: int): int', d: l('ビットフィールド更新', 'Update bitfield') },
          { name: 'alignOffset', sig: 'alignOffset(offset: int, align: int): int', d: l('アライメント切り上げ', 'Align offset upward') },
          { name: 'structPad', sig: 'structPad(offset: int, align: int): int', d: l('構造体パディング幅計算', 'Compute struct padding bytes') },
        ],
      },
    ],
  },
  {
    id: 'iter',
    title: 'std:iter',
    since: '1.5',
    summary: l('push 型遅延イテレータパイプライン（早期終了対応）', 'Push-based lazy Iter<T> pipelines with early termination'),
    groups: [
      {
        title: 'Iter<T>',
        items: [
          { name: 'Iter', sig: 'new Iter<T>(drive: (emit: (v: T) => bool) => void)', d: l('push 型遅延イテレータを作成', 'Create push-based lazy iterator') },
          { name: 'Iter.filter', sig: 'filter(pred: (v: T) => bool): Iter<T>', d: l('条件でフィルタ', 'Filter items lazily') },
          { name: 'Iter.take', sig: 'take(n: int): Iter<T>', d: l('先頭 n 件を取得（早期終了）', 'Take first n items') },
          { name: 'Iter.skip', sig: 'skip(n: int): Iter<T>', d: l('先頭 n 件を読み飛ばし', 'Skip first n items') },
          { name: 'Iter.chain', sig: 'chain(other: Iter<T>): Iter<T>', d: l('2 つのイテレータを連結', 'Chain two iterators') },
          { name: 'Iter.forEach', sig: 'forEach(fn: (v: T) => void): void', d: l('全要素に処理を実行', 'Consume iterator with callback') },
          { name: 'Iter.any', sig: 'any(pred: (v: T) => bool): bool', d: l('いずれかが一致するか判定', 'Return true if any item matches') },
          { name: 'Iter.all', sig: 'all(pred: (v: T) => bool): bool', d: l('すべてが一致するか判定', 'Return true if all items match') },
          { name: 'Iter.count', sig: 'count(): int', d: l('要素数をカウント', 'Count emitted items') },
          { name: 'Iter.collect', sig: 'collect(): T[]', d: l('配列へ収集', 'Collect items into array') },
        ],
      },
      {
        title: l('ヘルパー関数', 'Helper functions'),
        items: [
          { name: 'mapIter', sig: 'mapIter<T, U>(it: Iter<T>, fn: (v: T) => U): Iter<U>', d: l('遅延 map 変換', 'Lazy map transform') },
          { name: 'foldIter', sig: 'foldIter<T, Acc>(it: Iter<T>, init: Acc, fn: (acc: Acc, v: T) => Acc): Acc', d: l('畳み込み', 'Fold iterator into accumulator') },
          { name: 'fromArray', sig: 'fromArray<T>(arr: T[]): Iter<T>', d: l('配列から Iter を作成', 'Create Iter from array') },
          { name: 'range', sig: 'range(start: int, end: int, step: int = 1): Iter<int>', d: l('整数範囲イテレータ', 'Integer range iterator') },
          { name: 'repeat', sig: 'repeat<T>(value: T, times: int): Iter<T>', d: l('指定回数の繰り返し', 'Repeat value times') },
          { name: 'findOr', sig: 'findOr<T>(it: Iter<T>, pred: (v: T) => bool, fallback: T): T', d: l('最初の一致要素または既定値', 'First matching item or fallback') },
          { name: 'sumInts', sig: 'sumInts(it: Iter<int>): int', d: l('整数合計', 'Sum int items') },
          { name: 'sumNumbers', sig: 'sumNumbers(it: Iter<number>): number', d: l('浮動小数合計', 'Sum number items') },
        ],
      },
    ],
  },
  {
    id: 'math',
    title: 'std:math',
    since: '1.5',
    summary: l('Vec2/Vec3/Vec4、Mat4、Quat、決定論的 Xoshiro256++ PRNG', 'Vec2/Vec3/Vec4, Mat4, Quat, and deterministic Xoshiro256PlusPlus PRNG'),
    groups: [
      {
        title: l('定数・スカラー', 'Constants & scalars'),
        items: [
          { name: 'PI', sig: 'const PI: number', d: l('円周率', 'Pi constant') },
          { name: 'TAU', sig: 'const TAU: number', d: l('2π', 'Tau (2*pi) constant') },
          { name: 'degToRad', sig: 'degToRad(deg: number): number', d: l('度→ラジアン変換', 'Degrees to radians') },
          { name: 'radToDeg', sig: 'radToDeg(rad: number): number', d: l('ラジアン→度変換', 'Radians to degrees') },
          { name: 'clamp', sig: 'clamp(v: number, lo: number, hi: number): number', d: l('範囲クランプ', 'Clamp value') },
          { name: 'lerp', sig: 'lerp(a: number, b: number, t: number): number', d: l('線形補間', 'Linear interpolation') },
          { name: 'approxEq', sig: 'approxEq(a: number, b: number, eps: number = 1e-6): bool', d: l('近似等価判定', 'Approximate equality') },
        ],
      },
      {
        title: l('ベクトル', 'Vectors'),
        items: [
          { name: 'Vec2', sig: 'struct Vec2 { x: number; y: number }', d: l('2次元ベクトル', '2D vector') },
          { name: 'vec2Add / vec2Sub / vec2Scale / vec2Dot / vec2Length / vec2Normalize / vec2Lerp', sig: 'vec2*(...)', d: l('Vec2 演算群', 'Vec2 operations') },
          { name: 'Vec3', sig: 'struct Vec3 { x: number; y: number; z: number }', d: l('3次元ベクトル', '3D vector') },
          { name: 'vec3Add / vec3Sub / vec3Scale / vec3Dot / vec3Cross / vec3Length / vec3Normalize / vec3Lerp', sig: 'vec3*(...)', d: l('Vec3 演算群', 'Vec3 operations') },
          { name: 'Vec4', sig: 'struct Vec4 { x: number; y: number; z: number; w: number }', d: l('4次元ベクトル', '4D vector') },
          { name: 'vec4Dot', sig: 'vec4Dot(a: Vec4, b: Vec4): number', d: l('Vec4 内積', 'Vec4 dot product') },
        ],
      },
      {
        title: l('行列・四元数・PRNG', 'Matrix, Quaternion & PRNG'),
        items: [
          { name: 'Mat4', sig: 'class Mat4 { m: number[]; mul(other: Mat4): Mat4; mulVec4(v: Vec4): Vec4 }', d: l('4x4 変換行列', '4x4 transformation matrix') },
          { name: 'Quat', sig: 'struct Quat { x: number; y: number; z: number; w: number }', d: l('四元数', 'Quaternion') },
          { name: 'quatIdentity / quatFromAxisAngle / quatNormalize / quatMul / quatRotateVec3', sig: 'quat*(...)', d: l('Quat 演算群', 'Quaternion operations') },
          { name: 'Xoshiro256PlusPlus', sig: 'class Xoshiro256PlusPlus { nextInt(): int; nextFloat(): number }', d: l('決定論的 PRNG', 'Deterministic PRNG') },
        ],
      },
    ],
  },
  {
    id: 'simd',
    title: 'std:simd',
    since: '1.5',
    summary: l('128-bit 固定レーン SIMD ベクタ型（F32x4 / F64x2 / I32x4）', 'Explicit 128-bit SIMD vector structs (F32x4 / F64x2 / I32x4)'),
    groups: [
      {
        title: 'F32x4',
        items: [
          { name: 'F32x4', sig: 'struct F32x4 { x: float32; y: float32; z: float32; w: float32 }', d: l('4レーン float32 ベクタ', '4-lane float32 vector') },
          { name: 'f32x4 / f32x4Splat', sig: 'f32x4(x, y, z, w) / f32x4Splat(v): F32x4', d: l('生成・スプラット', 'Construct or splat F32x4') },
          { name: 'f32x4Add / Sub / Mul / Div / Fma', sig: 'f32x4*(a, b[, c]): F32x4', d: l('レーン算術演算・FMA', 'Lane arithmetic and FMA') },
          { name: 'f32x4Dot / Sum / Min / Max / Clamp', sig: 'f32x4*(...)', d: l('内積・総和・最小/最大・クランプ', 'Dot, sum, min/max, clamp') },
        ],
      },
      {
        title: 'F64x2',
        items: [
          { name: 'F64x2', sig: 'struct F64x2 { x: number; y: number }', d: l('2レーン float64 ベクタ', '2-lane float64 vector') },
          { name: 'f64x2 / f64x2Splat', sig: 'f64x2(x, y) / f64x2Splat(v): F64x2', d: l('生成・スプラット', 'Construct or splat F64x2') },
          { name: 'f64x2Add / Sub / Mul / Div / Fma', sig: 'f64x2*(a, b[, c]): F64x2', d: l('レーン算術演算・FMA', 'Lane arithmetic and FMA') },
          { name: 'f64x2Dot / Min / Max', sig: 'f64x2*(...)', d: l('内積・最小/最大', 'Dot, min/max') },
        ],
      },
      {
        title: 'I32x4',
        items: [
          { name: 'I32x4', sig: 'struct I32x4 { x: int32; y: int32; z: int32; w: int32 }', d: l('4レーン int32 ベクタ', '4-lane int32 vector') },
          { name: 'i32x4 / i32x4Splat', sig: 'i32x4(x, y, z, w) / i32x4Splat(v): I32x4', d: l('生成・スプラット', 'Construct or splat I32x4') },
          { name: 'i32x4Add / Sub / Mul / And / Or / Xor', sig: 'i32x4*(a, b): I32x4', d: l('整数・ビット演算', 'Integer and bitwise lane ops') },
          { name: 'i32x4Sum / Min / Max', sig: 'i32x4*(...)', d: l('総和・最小/最大', 'Sum, min/max') },
        ],
      },
    ],
  },
  {
    id: 'unicode',
    title: 'std:unicode',
    since: '1.5',
    summary: l('表示幅計測（CJK/ハングル/絵文字/結合文字）・切詰・パディング・折返し', 'Display width (CJK/Hangul/emoji/combining), truncation, padding, and wrapping'),
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'isCombining', sig: 'isCombining(cp: int): bool', d: l('結合文字判定', 'Check combining character') },
          { name: 'isWideChar', sig: 'isWideChar(cp: int): bool', d: l('全角文字判定', 'Check East Asian wide char') },
          { name: 'charWidth', sig: 'charWidth(cp: int): int', d: l('単一文字の表示幅', 'Display width of code point') },
          { name: 'stringWidth', sig: 'stringWidth(s: string): int', d: l('端末表示幅を計算', 'Compute terminal display width') },
          { name: 'truncateWidth', sig: 'truncateWidth(s: string, maxCols: int): string', d: l('表示幅で切詰', 'Truncate to display width') },
          { name: 'padEndWidth', sig: 'padEndWidth(s: string, targetCols: int): string', d: l('末尾を空白パディング', 'Right-pad to display width') },
          { name: 'padStartWidth', sig: 'padStartWidth(s: string, targetCols: int): string', d: l('先頭を空白パディング', 'Left-pad to display width') },
          { name: 'wrapWidth', sig: 'wrapWidth(s: string, maxCols: int): string[]', d: l('表示幅で折返し', 'Wrap text to display width') },
        ],
      },
    ],
  },
  {
    id: 'web',
    title: 'std:web',
    since: '1.5',
    summary: l('軽量 HTTP ルータ・ミドルウェア・Req/Res ヘルパー', 'Lightweight HTTP router, middleware, and request/response helpers'),
    groups: [
      {
        title: l('クラス・関数', 'Classes & functions'),
        items: [
          { name: 'WebApp', sig: 'class WebApp { use(mw); route(method, pattern, handler); get/post/put/del(pattern, handler); handle(req): HttpResponse; dispatch(method, rawPath, body): HttpResponse }', d: l('HTTP ルータ / アプリ', 'HTTP router / app') },
          { name: 'WebRequest', sig: 'class WebRequest { method; path; body; param(name): string; queryParam(name): string; header(name): string }', d: l('HTTP リクエストラッパー', 'HTTP request wrapper') },
          { name: 'parseQueryString', sig: 'parseQueryString(qs: string): Map<string, string>', d: l('クエリ文字列をパース', 'Parse query string') },
          { name: 'textResponse', sig: 'textResponse(status: int, body: string): HttpResponse', d: l('テキストレスポンス生成', 'Create text response') },
          { name: 'jsonResponse', sig: 'jsonResponse(status: int, jsonBody: string): HttpResponse', d: l('JSON レスポンス生成', 'Create JSON response') },
          { name: 'htmlResponse', sig: 'htmlResponse(status: int, htmlBody: string): HttpResponse', d: l('HTML レスポンス生成', 'Create HTML response') },
        ],
      },
    ],
  },
  {
    id: 'redis',
    title: 'std:redis',
    since: '1.5',
    summary: l('RESP2 / RESP3 プロトコルコーデックとコマンドビルダー', 'RESP2 / RESP3 protocol codec and command builders'),
    groups: [
      {
        title: l('型・関数', 'Types & functions'),
        items: [
          { name: 'RespValue', sig: 'class RespValue { kind: string; text: string; num: int; items: RespValue[] }', d: l('RESP 値ノード', 'RESP value node') },
          { name: 'encodeResp', sig: 'encodeResp(val: RespValue): string', d: l('RESP 値をワイヤ形式へエンコード', 'Encode RespValue to wire format') },
          { name: 'encodeCommand', sig: 'encodeCommand(args: string[]): string', d: l('RESP コマンド配列をエンコード', 'Encode RESP command array') },
          { name: 'decodeResp', sig: 'decodeResp(wire: string): RespValue', d: l('ワイヤ形式から RESP 値をデコード', 'Decode RESP wire string') },
        ],
      },
    ],
  },
  {
    id: 'mcp',
    title: 'std:mcp',
    since: '1.5',
    summary: l('JSON-RPC 2.0 / Model Context Protocol (MCP) ヘルパー', 'JSON-RPC 2.0 / Model Context Protocol (MCP) helpers'),
    groups: [
      {
        title: l('クラス', 'Classes'),
        items: [
          { name: 'McpTool', sig: 'class McpTool { name: string; description: string; inputSchemaJson: string; handler: (argsJson: string) => string }', d: l('MCP ツール定義', 'MCP tool definition') },
          { name: 'McpServer', sig: 'class McpServer { registerTool(tool: McpTool): void; listToolsJson(): string; handleRequest(requestJson: string): string }', d: l('MCP サーバヘルパー', 'MCP server helper') },
        ],
      },
    ],
  },
  {
    id: 'ws',
    title: 'std:ws',
    since: '1.5',
    summary: l('RFC 6455 WebSocket ハンドシェイク・フレーミング・マスキング', 'RFC 6455 WebSocket handshake, framing, and masking'),
    groups: [
      {
        title: l('定数・型・関数', 'Constants, types & functions'),
        items: [
          { name: 'WS_OPCODE_*', sig: 'WS_OPCODE_CONT (0x0), TEXT (0x1), BINARY (0x2), CLOSE (0x8), PING (0x9), PONG (0xA)', d: l('WebSocket オペコード定数', 'WebSocket frame opcode constants') },
          { name: 'sha1', sig: 'sha1(data: uint8[]): uint8[]', d: l('SHA-1 ハッシュ（ハンドシェイク用）', 'SHA-1 digest for handshake') },
          { name: 'wsAcceptKey', sig: 'wsAcceptKey(clientKey: string): string', d: l('Sec-WebSocket-Accept 値を計算', 'Compute Sec-WebSocket-Accept header value') },
          { name: 'WsFrame', sig: 'class WsFrame { fin: bool; opcode: int; masked: bool; payload: uint8[]; text(): string }', d: l('WebSocket フレーム', 'Decoded WebSocket frame') },
          { name: 'encodeWsFrame', sig: 'encodeWsFrame(opcode: int, payload: uint8[], fin: bool = true, maskKey: uint8[] = []): uint8[]', d: l('フレームをエンコード', 'Encode WebSocket frame') },
          { name: 'encodeWsText', sig: 'encodeWsText(text: string, maskKey: uint8[] = []): uint8[]', d: l('テキストフレームをエンコード', 'Encode UTF-8 text frame') },
          { name: 'decodeWsFrame', sig: 'decodeWsFrame(data: uint8[]): [WsFrame, int]', d: l('フレームと消費バイト数を返す', 'Decode frame and bytes consumed') },
        ],
      },
    ],
  },
  {
    id: 'result',
    title: 'std:result',
    since: '1.5',
    summary: l('明示的エラー値ワークフロー向けヘルパー', 'Helpers for explicit error-value workflows'),
    groups: [
      {
        title: 'Result<T, E>',
        items: [
          { name: 'Result', sig: 'class Result<T, E> { isOkValue: bool; okVal: T?; errVal: E? }', d: l('成功値またはエラー値', 'Ok value or error value') },
          { name: 'Result.isOk / isErr', sig: 'isOk(): bool / isErr(): bool', d: l('状態判定', 'Check Ok/Err state') },
          { name: 'Result.unwrap / unwrapErr', sig: 'unwrap(): T / unwrapErr(): E', d: l('値を取り出す（不一致時 throw）', 'Unwrap Ok or Err value') },
          { name: 'Result.unwrapOr / unwrapOrElse', sig: 'unwrapOr(fallback: T): T / unwrapOrElse(fn: (err: E) => T): T', d: l('既定値付き取り出し', 'Unwrap with fallback') },
          { name: 'Result.expect / expectErr', sig: 'expect(msg: string): T / expectErr(msg: string): E', d: l('メッセージ付き取り出し', 'Unwrap with custom message') },
        ],
      },
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'ok', sig: 'ok<T, E>(value: T): Result<T, E>', d: l('成功 Result を生成', 'Construct Ok Result') },
          { name: 'err', sig: 'err<T, E>(error: E): Result<T, E>', d: l('エラー Result を生成', 'Construct Err Result') },
          { name: 'mapResult', sig: 'mapResult<T, E, U>(r: Result<T, E>, fn: (val: T) => U): Result<U, E>', d: l('成功値を変換', 'Map Ok value') },
          { name: 'mapErrResult', sig: 'mapErrResult<T, E, F>(r: Result<T, E>, fn: (err: E) => F): Result<T, F>', d: l('エラー値を変換', 'Map Err value') },
          { name: 'andThenResult', sig: 'andThenResult<T, E, U>(r: Result<T, E>, fn: (val: T) => Result<U, E>): Result<U, E>', d: l('Result を返す関数を連結', 'Chain Result-returning function') },
        ],
      },
    ],
  },
  {
    id: 'collections',
    title: 'std:collections',
    since: '1.5',
    summary: l('Comparable<T> インターフェースと汎用順序ヘルパー', 'Comparable<T> interface and generic ordering helpers'),
    groups: [
      {
        title: l('インターフェース・関数', 'Interfaces & functions'),
        items: [
          { name: 'Comparable', sig: 'interface Comparable<T>', d: l('比較可能インターフェース', 'Comparable interface') },
          { name: 'sort', sig: 'sort<T extends Comparable<T>>(arr: T[]): T[]', d: l('in-place ソート', 'In-place sort') },
          { name: 'max', sig: 'max<T extends Comparable<T>>(a: T, b: T): T', d: l('最大値', 'Maximum value') },
          { name: 'min', sig: 'min<T extends Comparable<T>>(a: T, b: T): T', d: l('最小値', 'Minimum value') },
          { name: 'clamp', sig: 'clamp<T extends Comparable<T>>(v: T, lo: T, hi: T): T', d: l('範囲クランプ', 'Clamp value to range') },
        ],
      },
    ],
  },
  {
    id: 'gc',
    title: 'std:gc',
    since: '1.5',
    summary: l('増分サイクル GC のポーズ上限・ルート閾値・FPS 自動連動制御', 'Incremental cycle GC pacing, pause caps, root limits, and FPS-driven collection'),
    groups: [
      {
        title: l('関数', 'Functions'),
        items: [
          { name: 'gcConfigure', sig: 'gcConfigure(minRoots: int, maxRoots: int, stepBudget: int, targetFps: int, maxPauseUs: int): void', d: l('増分 GC 制御パラメータ一括設定', 'Configure all incremental GC pacing controls') },
          { name: 'gcSetThreshold', sig: 'gcSetThreshold(minRoots: int, maxRoots: int): void', d: l('適応ルートバッファ範囲設定', 'Set adaptive root buffer bounds') },
          { name: 'gcSetStepBudget', sig: 'gcSetStepBudget(budget: int): void', d: l('1 ステップあたりノード予算設定', 'Set per-step node budget') },
          { name: 'gcSetTargetFps', sig: 'gcSetTargetFps(fps: int): void', d: l('FPS 自動連動ターゲット設定', 'Set target FPS for automatic pacing') },
          { name: 'gcSetMaxPauseUs', sig: 'gcSetMaxPauseUs(maxPauseUs: int): void', d: l('1 スライスあたり時間上限（マイクロ秒）', 'Set wall-clock pause cap in microseconds') },
          { name: 'gcStep', sig: 'gcStep(budget: int): int', d: l('指定ノード数だけ増分回収', 'Advance cycle collector by node budget') },
          { name: 'gcStepPaced', sig: 'gcStepPaced(budget: int, maxPauseUs: int): int', d: l('ノード数と時間上限付き増分回収', 'Advance cycle collector with pause cap') },
          { name: 'gcTickFrame', sig: 'gcTickFrame(frameTimeUs: int): int', d: l('フレーム経過時間に応じた増分回収', 'Drive incremental collection per frame') },
          { name: 'gcCollect', sig: 'gcCollect(): int', d: l('同期フル回収を実行', 'Run a full collection cycle') },
          { name: 'gcRootsLen', sig: 'gcRootsLen(): int', d: l('現在の候補ルート数', 'Current buffered root count') },
          { name: 'gcThreshold', sig: 'gcThreshold(): int', d: l('現在の回収閾値', 'Current collection threshold') },
          { name: 'gcMaxPauseUs', sig: 'gcMaxPauseUs(): int', d: l('設定中のポーズ上限（マイクロ秒）', 'Configured pause cap in microseconds') },
          { name: 'gcLastPauseUs', sig: 'gcLastPauseUs(): int', d: l('直近ステップの実測時間（マイクロ秒）', 'Last step pause duration in microseconds') },
          { name: 'gcLastReclaimed', sig: 'gcLastReclaimed(): int', d: l('直近ステップの回収オブジェクト数', 'Objects reclaimed in last step') },
        ],
      },
    ],
  },
]

export const STD_MODULE_IDS = STD_MODULES.map((m) => m.id)

export function modulesForVersion(versionId: string): ApiModule[] {
  const [major, minor] = versionId.replace(/^v/, '').split('.').map(Number)
  const target = major * 100 + (minor || 0)
  return STD_MODULES.filter((m) => {
    const [mj, mn] = m.since.split('.').map(Number)
    return mj * 100 + (mn || 0) <= target
  })
}
