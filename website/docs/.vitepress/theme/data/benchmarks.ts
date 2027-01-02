import { l, type L } from './api-types.ts'

export interface BenchRow {
  name: string
  eris: number
  sd: number
  min: number
  max: number
  rust: number
  c: number
  vsRust: string
  vsC: string
  compile: string
  size: string
  tone: 'success' | 'info' | 'warning' | 'muted'
  note: L
}

export const BENCH_MEASURED_TAG = 'v1.5.0 (PR #195 / 80c99b8)'
export const BENCH_ENVIRONMENT = 'Linux x64 / GitHub Actions Ubuntu 24.04 VM'

export const BENCH_ROWS: BenchRow[] = [
  {
    name: 'structs (Vec3[10]×50M)',
    eris: 0.1078,
    sd: 0.0008,
    min: 0.1066,
    max: 0.1087,
    rust: 0.1909,
    c: 0.1072,
    vsRust: '1.77×',
    vsC: '0.99×',
    compile: '0.067s',
    size: '123,464 / 108,704 B',
    tone: 'success',
    note: l('1.77× vs Rust（TBAA LICM/SIMD 191 ops）', '1.77× vs Rust (TBAA LICM/SIMD 191 ops)'),
  },
  {
    name: 'intloop (10⁸)',
    eris: 0.3205,
    sd: 0.0009,
    min: 0.3197,
    max: 0.3222,
    rust: 0.4199,
    c: 0.3648,
    vsRust: '1.31×',
    vsC: '1.14×',
    compile: '0.056s',
    size: '123,464 / 108,704 B',
    tone: 'success',
    note: l('1.31× vs Rust（urem 高速経路）', '1.31× vs Rust (urem fast path)'),
  },
  {
    name: 'sieve (10×10⁷)',
    eris: 0.299,
    sd: 0.0006,
    min: 0.2982,
    max: 0.2998,
    rust: 0.3121,
    c: 0.3171,
    vsRust: '1.04×',
    vsC: '1.06×',
    compile: '0.058s',
    size: '123,456 / 108,704 B',
    tone: 'success',
    note: l('1.04× vs Rust / 1.06× vs C', '1.04× vs Rust / 1.06× vs C'),
  },
  {
    name: 'strings (300×800KB)',
    eris: 0.1733,
    sd: 0.0015,
    min: 0.1724,
    max: 0.1761,
    rust: 0.3336,
    c: 0.2184,
    vsRust: '1.92×',
    vsC: '1.26×',
    compile: '0.061s',
    size: '123,464 / 108,704 B',
    tone: 'success',
    note: l('1.92× vs Rust（遅延分割ビュー）', '1.92× vs Rust (lazy split view)'),
  },
  {
    name: 'fib(40) [CLI arg]',
    eris: 0.007,
    sd: 0.0,
    min: 0.007,
    max: 0.0071,
    rust: 0.2585,
    c: 0.1382,
    vsRust: '36.93×',
    vsC: '19.74×',
    compile: '0.121s',
    size: '148,744 / 129,256 B',
    tone: 'info',
    note: l('36.93× vs Rust（漸化式変換 + フレーム追跡省略）', '36.93× vs Rust (recurrence + no-frame release opt)'),
  },
  {
    name: 'hello (startup only)',
    eris: 0.0004,
    sd: 0.0,
    min: 0.0004,
    max: 0.0005,
    rust: 0.0005,
    c: 0.0003,
    vsRust: '1.25×',
    vsC: '0.75×',
    compile: '0.053s',
    size: '123,456 / 108,704 B',
    tone: 'muted',
    note: l('起動遅延のみ（108,704 B strip）', 'Startup only (108,704 B stripped)'),
  },
]

export interface BenchAuditNote {
  title: L
  body: L
}

export const BENCH_AUDIT_NOTES: BenchAuditNote[] = [
  {
    title: l(
      '1. fib — 「関数呼び出しが 30〜40 倍速い」のではない',
      '1. fib — NOT "30–40× faster function calls"',
    ),
    body: l(
      '定数畳み込みではないことを実行時 CLI 引数で確認済み。純粋な 1 引数・整数自己再帰関数を 1 段インライン化し、<code>--release</code> で純粋リーフ／純粋自己再帰関数のフレーム追跡呼出を省略（PR #195）した上で、LLVM の CSE が重複呼び出しをまとめることで漸化式が <code>fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)</code> に変換されます。計算量は <code>O(1.618^n) → O(1.466^n)</code> へ削減され、<code>1.2745s → 0.0070s</code>（Rust 比 <strong>36.93×</strong>）に短縮しました。',
      'Verified not to be constant folding via runtime CLI argument input. Pure 1-argument integer self-recursion is inlined by 1 level, <code>--release</code> skips frame-trace hooks on pure leaf and self-recursive functions (PR #195), and LLVM CSE merges duplicate calls into <code>fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)</code>. Time complexity drops from <code>O(1.618^n)</code> to <code>O(1.466^n)</code>, cutting runtime from <code>1.2745s</code> to <code>0.0070s</code> (<strong>36.93×</strong> vs Rust).',
    ),
  },
  {
    title: l(
      '2. structs — TBAA + LICM/SIMD',
      '2. structs — TBAA + LICM/SIMD',
    ),
    body: l(
      'v1.3.0 時点では Rust 比 <code>0.39×</code>（2.55× 低速）でした。配列要素アクセスへの TBAA メタデータ付与で LLVM の非エイリアス証明が効き、LICM と SLP ベクトル化（<code>structs</code> <strong>191 SIMD ops</strong> / <code>std_simd</code> <strong>136 SIMD ops</strong>）により <strong>1.77× vs Rust</strong>、C と同等（<code>0.99×</code>）を維持しています。',
      'At v1.3.0 this was <code>0.39×</code> vs Rust (2.55× slower). TBAA metadata on array element accesses enables LLVM non-aliasing proof, LICM, and SLP vectorization (<strong>191 SIMD ops</strong> in <code>structs</code> / <strong>136 SIMD ops</strong> in <code>std_simd</code>), achieving <strong>1.77× vs Rust</strong> and matching C (<code>0.99×</code>).',
    ),
  },
  {
    title: l('3. intloop — urem vs srem', '3. intloop — urem vs srem'),
    body: l(
      'ErisScript の <code>--release</code> は非負時に符号なし剰余 <code>urem</code> の高速経路を使います。Rust は符号付き <code>srem</code> を生成するため、命令数に差が出ます（<code>0.3205s</code> vs Rust <code>0.4199s</code> / C <code>0.3648s</code>）。',
      'ErisScript <code>--release</code> takes an unsigned remainder <code>urem</code> fast path for non-negative values. Rust emits signed <code>srem</code>, creating a difference in instruction count (<code>0.3205s</code> vs Rust <code>0.4199s</code> / C <code>0.3648s</code>).',
    ),
  },
  {
    title: l('4. strings — 遅延分割ビュー', '4. strings — Lazy split view'),
    body: l(
      'ErisScript の <code>s.split(...)</code> は <code>FLAG_LAZY_SPLIT</code> による遅延分割ビューです。Rust の <code>split().collect::&lt;Vec&lt;_&gt;&gt;()</code> のように全スライスを即時構築する実装とはデータ構造戦略が異なります。最終的な出力結果は一致しています（<code>0.1733s</code> vs Rust <code>0.3336s</code> / C <code>0.2184s</code>）。',
      'ErisScript <code>s.split(...)</code> uses a lazy split view via <code>FLAG_LAZY_SPLIT</code>. This differs from eagerly building all slices like Rust\'s <code>split().collect::&lt;Vec&lt;_&gt;&gt;()</code>. Final output matches identically (<code>0.1733s</code> vs Rust <code>0.3336s</code> / C <code>0.2184s</code>).',
    ),
  },
  {
    title: l('5. sieve — 本ランナーではわずかに優勢', '5. sieve — Slightly ahead on this runner'),
    body: l(
      'ErisScript <code>0.2990 ± 0.0006s</code> vs Rust <code>0.3121 ± 0.0005s</code> vs C <code>0.3171 ± 0.0002s</code>（Rust 比 <strong>1.04×</strong> / C 比 <strong>1.06×</strong>）。',
      'ErisScript <code>0.2990 ± 0.0006s</code> vs Rust <code>0.3121 ± 0.0005s</code> vs C <code>0.3171 ± 0.0002s</code> (<strong>1.04×</strong> vs Rust / <strong>1.06×</strong> vs C).',
    ),
  },
  {
    title: l('6. hello — 性能比較ではなく参考値', '6. hello — Reference value, not a comparison'),
    body: l(
      '実行時間が 1 ms 未満の起動遅延のみのため、性能比較ではなくバイナリサイズと起動コストの参考値として扱っています（<code>strip</code> 後 <code>108,704 B</code>、非 strip <code>123,456 B</code>、warm cache hit <code>29.8–32.8 ms</code>）。再現: <code>ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib &amp;&amp; /tmp/fib 40</code>',
      'Sub-millisecond startup latency, treated as a binary-size and startup reference (<code>108,704 B</code> stripped, <code>123,456 B</code> unstripped, warm cache hit <code>29.8–32.8 ms</code>). Reproduce: <code>ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib &amp;&amp; /tmp/fib 40</code>',
    ),
  },
]
