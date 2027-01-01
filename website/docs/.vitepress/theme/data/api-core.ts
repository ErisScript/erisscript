import { ApiModule, l } from './api-types.ts'

export const CORE_REFERENCE: ApiModule = {
  id: 'core',
  title: '組み込みグローバル / Built-ins',
  since: '1.0',
  summary: l(
    '追加 import なしで使える言語組み込みの型・オブジェクト・メソッド。',
    'Language built-in types, objects, and methods available without any import.',
  ),
  groups: [
    {
      title: l('コンソール出力', 'Console output'),
      items: [
        { name: 'console.log', sig: 'console.log(...values): void', d: l('値を標準出力へ改行付きで出力', 'Print values to stdout with a trailing newline') },
        { name: 'console.error', sig: 'console.error(...values): void', d: l('値を標準エラーへ出力', 'Print values to stderr') },
        { name: 'console.warn', sig: 'console.warn(...values): void', d: l('警告を標準エラーへ出力', 'Print a warning to stderr') },
      ],
    },
    {
      title: l('Math', 'Math'),
      items: [
        { name: 'Math.PI / Math.E', sig: 'Math.PI: float64 / Math.E: float64', d: l('円周率・自然対数の底', 'Pi and Euler\'s number') },
        { name: 'Math.rounding', sig: 'Math.floor(x) / ceil(x) / round(x) / trunc(x)', d: l('丸め・切り捨て／切り上げ（JS の丸め規則を維持）', 'Rounding functions with JS edge semantics') },
        { name: 'Math.basic', sig: 'Math.abs(x) / sign(x) / sqrt(x) / cbrt(x) / pow(x, y) / hypot(...xs)', d: l('基本数学関数（すべて number を返す）', 'Basic math functions (all return number)') },
        { name: 'Math.log', sig: 'Math.exp(x) / log(x) / log2(x) / log10(x)', d: l('指数・対数', 'Exponentials and logarithms') },
        { name: 'Math.trig', sig: 'Math.sin / cos / tan / asin / acos / atan / atan2 / sinh / cosh / tanh', d: l('三角関数・双曲線関数', 'Trigonometric and hyperbolic functions') },
        { name: 'Math.maxMin', sig: 'Math.max(...xs) / Math.min(...xs)', d: l('最大値・最小値（NaN は伝播）', 'Maximum and minimum (NaN propagates)') },
        { name: 'Math.random', sig: 'Math.random(): float64', d: l('[0, 1) の乱数', 'Random number in [0, 1)') },
      ],
    },
    {
      title: l('JSON・数値パース', 'JSON & number parsing'),
      items: [
        { name: 'JSON.parse', sig: 'JSON.parse<T>(text: string): T', d: l('型引数必須の型付き JSON パース（不正入力は行・列付き Error）', 'Typed JSON parse (type argument required; malformed input throws an Error with line/column)') },
        { name: 'JSON.stringify', sig: 'JSON.stringify(value): string', d: l('レコード・interface・配列・タプル・Map・Set・Nullable 等を JSON 化（キー順は決定論的ハッシュ順）', 'Serialize records, interfaces, arrays, tuples, Map, Set, nullable values, etc. (key order is deterministic hash order)') },
        { name: 'parseInt', sig: 'parseInt(text: string): int?', d: l('JS 準拠の前置パース（0x 16 進対応）。数値がなければ null、オーバーフローは int64 へ飽和', 'JS-style prefix parse (supports 0x hex); null when no numeric prefix; saturates at int64 bounds') },
        { name: 'parseFloat', sig: 'parseFloat(text: string): number?', d: l('JS 準拠の浮動小数前置パース（Infinity 対応）。数値がなければ null', 'JS-style float prefix parse (supports Infinity); null when no numeric prefix') },
      ],
    },
    {
      title: l('文字列 String', 'String'),
      items: [
        { name: 'String.length', sig: 'length: int', d: l('コードポイント数', 'Number of code points') },
        { name: 'String.charAt', sig: 'charAt(index: int): string', d: l('位置の1文字（範囲外は空文字）', 'Character at an index (empty string when out of range)') },
        { name: 'String.at', sig: 'at(index: int): string?', d: l('負数対応の1文字取得（範囲外は null）', 'Character at an index with negative indexing (null when out of range)') },
        { name: 'String.codePointAt', sig: 'codePointAt(index: int): int?', d: l('コードポイント単位の位置にある Unicode コードポイント', 'Unicode code point at a code-point index (null when out of range)') },
        { name: 'String.includes', sig: 'includes(s: string) / startsWith(s) / endsWith(s): bool', d: l('部分文字列・先頭・末尾の判定', 'Substring, prefix, and suffix checks') },
        { name: 'String.indexOf', sig: 'indexOf(s: string) / lastIndexOf(s: string): int', d: l('部分文字列の位置（なければ -1）', 'Substring position (-1 when not found)') },
        { name: 'String.slice', sig: 'slice(start?: int, end?: int): str', d: l('部分文字列のビュー（負数は末尾から）', 'Substring view (negative indices count from the end)') },
        { name: 'String.split', sig: 'split(sep: string): string[]', d: l('区切り文字で分割', 'Split on a separator') },
        { name: 'String.replace', sig: 'replace(old: string, new: string) / replaceAll(old, new): string', d: l('最初の一致／全一致を置換', 'Replace the first / all occurrences') },
        { name: 'String.repeat', sig: 'repeat(n: int): string', d: l('n 回繰り返した文字列（n <= 0 は空文字）', 'Repeat n times (empty for n <= 0)') },
        { name: 'String.padStart', sig: 'padStart(len: int, pad?: string) / padEnd(len, pad?): string', d: l('指定長までパディング（既定は空白）', 'Pad to a length (default pad is a space)') },
        { name: 'String.toCase', sig: 'toLowerCase() / toUpperCase(): string', d: l('大文字・小文字変換', 'Lowercase / uppercase conversion') },
        { name: 'String.trim', sig: 'trim() / trimStart() / trimEnd(): string', d: l('前後／先頭／末尾の空白を除去', 'Trim whitespace at both ends / start / end') },
        { name: 'String.toString', sig: 'toString(): string', d: l('文字列化', 'Convert to string') },
        { name: 'String.fromCodePoint', sig: 'String.fromCodePoint(cp: int | char32): string', d: l('コードポイントから1文字生成（不正値は Error）', 'Build a one-character string from a code point (throws on invalid input)') },
      ],
    },
    {
      title: l('char32', 'char32'),
      items: [
        { name: 'char32.codePoint', sig: 'codePoint(): int', d: l('char32 から int への変換', 'Convert char32 to int') },
        { name: 'char32.isAlphabetic', sig: 'isAlphabetic(): bool / isAlphanumeric(): bool', d: l('Unicode 範囲表による判定', 'Unicode-range predicates') },
        { name: 'char32.toString', sig: 'toString(): string', d: l('1 文字の文字列へ変換', 'Convert to a one-character string') },
      ],
    },
    {
      title: l('配列 Array', 'Array'),
      items: [
        { name: 'Array.length', sig: 'length: int', d: l('要素数', 'Element count') },
        { name: 'Array.push / pop', sig: 'push(value: T): void / pop(): T?', d: l('末尾へ追加／取り出し', 'Append / remove at the end') },
        { name: 'Array.at', sig: 'at(index: int): T?', d: l('負数対応の要素取得（範囲外は null）', 'Element access with negative indexing (null when out of range)') },
        { name: 'Array.slice', sig: 'slice(start?: int, end?: int): T[]', d: l('部分配列をコピー', 'Copy a slice') },
        { name: 'Array.reverse', sig: 'reverse(): T[]', d: l('配列を反転（その場で変更し同じ配列を返す）', 'Reverse in place and return the array') },
        { name: 'Array.fill', sig: 'fill(value: T, start?: int, end?: int): T[]', d: l('範囲を値で埋める（負数は末尾から）', 'Fill a range (negative indices count from the end)') },
        { name: 'Array.concat', sig: 'concat(other: T[]): T[]', d: l('別配列を連結した新しい配列', 'New array concatenating another array') },
        { name: 'Array.isEmpty', sig: 'isEmpty(): bool', d: l('空配列か判定', 'Whether the array is empty') },
        { name: 'Array.indexOf', sig: 'indexOf(value: T): int', d: l('位置検索（なければ -1）', 'Find an index (-1 when absent)') },
        { name: 'Array.includes', sig: 'includes(value: T): bool', d: l('含むか判定', 'Membership test') },
        { name: 'Array.join', sig: 'join(sep?: string): string', d: l('要素を区切り文字で結合（既定は ","）', 'Join elements with a separator (default ",")') },
        { name: 'Array.map', sig: 'map(fn: (x: T, i: int) => U): U[]', d: l('各要素を変換した新配列', 'Transform each element into a new array') },
        { name: 'Array.filter', sig: 'filter(fn: (x: T, i: int) => bool): T[]', d: l('条件を満たす要素の新配列', 'Keep elements matching a predicate') },
        { name: 'Array.reduce', sig: 'reduce(fn: (acc: U, x: T, i: int) => U, initial?: U): U', d: l('畳み込み（初期値省略時は先頭要素を使用）', 'Fold the array (first element used when initial is omitted)') },
        { name: 'Array.forEach', sig: 'forEach(fn: (x: T, i: int) => void): void', d: l('各要素に副作用を実行', 'Run a callback for its side effects') },
        { name: 'Array.find / findIndex', sig: 'find(fn): T? / findIndex(fn): int', d: l('最初の一致要素／位置（なければ null / -1）', 'First matching element / index (null / -1 when absent)') },
        { name: 'Array.some / every', sig: 'some(fn): bool / every(fn): bool', d: l('いずれか／すべてが条件を満たすか', 'Whether any / all elements match') },
        { name: 'Array.sort', sig: 'sort(compare?: (a: T, b: T) => int): T[]', d: l('その場でソートし同じ配列を返す（既定は昇順・文字列は辞書順）', 'Sort in place and return the array (ascending by default; lexicographic for strings)') },
        { name: 'for..of / for..in', sig: 'for (const x of arr) / for (const i in arr)', d: l('要素反復／インデックス反復', 'Iterate elements / indices') },
      ],
    },
    {
      title: l('Map / Set', 'Map / Set'),
      items: [
        { name: 'Map', sig: 'new Map<K, V>() / new Map<K, V>([[k, v], ...])', d: l('挿入順を保持する連想配列（エントリ配列から構築可）', 'Insertion-ordered map (buildable from entry tuples)') },
        { name: 'Map methods', sig: 'get(k): V? / set(k, v): Map / has(k): bool / delete(k): bool / clear(): void / size: int', d: l('取得・設定・存在判定・削除・全削除・要素数', 'Get, set, membership, delete, clear, size') },
        { name: 'Map.forEach', sig: 'forEach((v: V, k: K) => void): void', d: l('各エントリに関数を実行', 'Run a callback for each entry') },
        { name: 'Set', sig: 'new Set<T>() / new Set<T>([values...])', d: l('重複を排除する集合（値配列から構築可）', 'Unique-value set (buildable from an array)') },
        { name: 'Set methods', sig: 'add(v): Set / has(v): bool / delete(v): bool / clear(): void / size: int', d: l('追加・存在判定・削除・全削除・要素数', 'Add, membership, delete, clear, size') },
        { name: 'for..of (Map/Set)', sig: 'for (const [k, v] of map) / for (const v of set)', d: l('挿入順で反復', 'Iterate in insertion order') },
        { name: 'new Array<T>', sig: 'new Array<T>(iterable)', d: l('反復可能値から配列をコピー', 'Copy an iterable into an array') },
      ],
    },
    {
      title: l('並行実行 Promise / async / atomic', 'Concurrency: Promise / async / atomic'),
      items: [
        { name: 'Promise.all', sig: 'await Promise.all(promises: Promise<T>[]): Promise<T[]>', d: l('複数タスクを並列実行し順序どおりに結果を返す', 'Run tasks in parallel and collect results in order') },
        { name: 'Promise.race', sig: 'await Promise.race(promises: Promise<T>[]): Promise<T>', d: l('最初に完了したタスクの結果を返す', 'Resolve with the first settled task') },
        { name: 'Promise.resolve', sig: 'Promise.resolve(value: T): Promise<T>', d: l('値を Promise で包む', 'Wrap a value in a promise') },
        { name: 'async / await', sig: 'async function f(): Promise<T> / await p', d: l('async 関数は Promise を返し、await で完了を待機する', 'Async functions return promises; await suspends until settled') },
        { name: 'atomic', sig: 'atomic<T>(fn: () => T): T', d: l('共有変数に対する一連の操作を不可分に実行（同期コールバックのみ、再入可能）', 'Run a synchronous check-then-act region indivisibly (reentrant; async callbacks are a compile error)') },
      ],
    },
    {
      title: l('エラー Error / try-catch', 'Errors: Error / try-catch'),
      items: [
        { name: 'Error', sig: 'new Error(message: string)', d: l('捕捉可能なエラー値を作成', 'Create a catchable error value') },
        { name: 'Error.message / stack', sig: 'err.message: string / err.stack: string', d: l('メッセージとスタックトレース', 'Message and stack trace') },
        { name: 'throw / try..catch', sig: 'throw new Error("...") / try { ... } catch (e) { ... }', d: l('例外送出と捕捉。throw は文字列も Error へラップする', 'Throw and catch. Throwing a string wraps it in an Error') },
      ],
    },
  ],
}
