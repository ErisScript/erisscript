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

export const BENCH_MEASURED_TAG = 'v1.3.3'
export const BENCH_ENVIRONMENT = 'Linux x64 / Ubuntu 24.04 VM'

export const BENCH_ROWS: BenchRow[] = [
  {
    name: 'structs (Vec3[10]×50M)',
    eris: 0.1845,
    sd: 0.0075,
    min: 0.1779,
    max: 0.2037,
    rust: 0.3193,
    c: 0.1859,
    vsRust: '1.73×',
    vsC: '1.01×',
    compile: '0.142s',
    size: '113,912 / 100,496 B',
    tone: 'success',
    note: l('1.73× vs Rust（TBAA LICM/SIMD）', '1.73× vs Rust (TBAA LICM/SIMD)'),
  },
  {
    name: 'intloop (10⁸)',
    eris: 0.5564,
    sd: 0.0158,
    min: 0.5287,
    max: 0.5708,
    rust: 0.6199,
    c: 0.6425,
    vsRust: '1.11×',
    vsC: '1.15×',
    compile: '0.101s',
    size: '113,912 / 100,496 B',
    tone: 'success',
    note: l('1.11× vs Rust（urem 高速経路）', '1.11× vs Rust (urem fast path)'),
  },
  {
    name: 'sieve (10×10⁷)',
    eris: 0.5292,
    sd: 0.0471,
    min: 0.515,
    max: 0.6249,
    rust: 0.5479,
    c: 0.5491,
    vsRust: '1.04×',
    vsC: '1.04×',
    compile: '0.105s',
    size: '113,912 / 100,496 B',
    tone: 'muted',
    note: l('1.04×（誤差範囲・同等）', '1.04× (within noise)'),
  },
  {
    name: 'strings (300×800KB)',
    eris: 0.2977,
    sd: 0.0727,
    min: 0.2876,
    max: 0.4255,
    rust: 0.8915,
    c: 0.6257,
    vsRust: '2.99×',
    vsC: '2.10×',
    compile: '0.117s',
    size: '118,008 / 104,592 B',
    tone: 'success',
    note: l('2.99× vs Rust（遅延分割ビュー）', '2.99× vs Rust (lazy split view)'),
  },
  {
    name: 'fib(40) [CLI arg]',
    eris: 0.0143,
    sd: 0.0003,
    min: 0.0139,
    max: 0.0147,
    rust: 0.422,
    c: 0.3503,
    vsRust: '29.50×',
    vsC: '24.49×',
    compile: '0.231s',
    size: '134,608 / 116,952 B',
    tone: 'info',
    note: l('29.50× vs Rust（漸化式変換）', '29.50× vs Rust (recurrence opt)'),
  },
  {
    name: 'hello (startup only)',
    eris: 0.0025,
    sd: 0.0003,
    min: 0.0023,
    max: 0.0031,
    rust: 0.0027,
    c: 0.0022,
    vsRust: '—',
    vsC: '—',
    compile: '0.090s',
    size: '113,912 / 100,496 B',
    tone: 'muted',
    note: l('起動遅延のみ（98.1 KB strip）', 'Startup only (98.1 KB stripped)'),
  },
]

export interface BenchAuditNote {
  title: L
  body: L
}

export const BENCH_AUDIT_NOTES: BenchAuditNote[] = [
  {
    title: l(
      '1. fib — 「関数呼び出しが 20〜30 倍速い」のではない',
      '1. fib — NOT "20–30× faster function calls"',
    ),
    body: l(
      '定数畳み込みではないことを実行時 CLI 引数で確認済み。純粋な 1 引数・整数自己再帰関数を 1 段インライン化し、LLVM の CSE が重複呼び出しをまとめることで漸化式が <code>fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)</code> に変換されます。計算量は <code>O(1.618^n) → O(1.466^n)</code> へ削減されています。これは最適化の結果であり、生の関数呼び出し性能ではありません。',
      'Verified not to be constant folding via runtime CLI argument input. Pure 1-argument integer self-recursion is inlined by 1 level and LLVM CSE merges duplicate calls, rewriting the recurrence to <code>fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)</code>. Time complexity drops from <code>O(1.618^n)</code> to <code>O(1.466^n)</code>. This reflects an optimization, not raw call speed.',
    ),
  },
  {
    title: l(
      '2. structs — v1.3.3 で大幅改善',
      '2. structs — Major improvement in v1.3.3',
    ),
    body: l(
      'v1.3.0 時点では Rust 比 <code>0.39×</code>（2.55× 低速）でした。v1.3.3 で配列要素アクセスに TBAA メタデータを付与し、LLVM が非エイリアスを証明できるようになった結果、LICM と SLP ベクトル化が有効になり <strong>4.36× 高速化</strong>（Rust 比 <strong>1.73×</strong>、C と同等）しています。',
      'At v1.3.0 this was <code>0.39×</code> vs Rust (2.55× slower). In v1.3.3, attaching TBAA metadata to array element accesses let LLVM prove non-aliasing, enabling LICM and SLP vectorization for a <strong>4.36× speedup</strong> (<strong>1.73×</strong> vs Rust, matching C).',
    ),
  },
  {
    title: l('3. intloop — urem vs srem', '3. intloop — urem vs srem'),
    body: l(
      'ErisScript の <code>--release</code> は非負時に符号なし剰余 <code>urem</code> の高速経路を使います。Rust は符号付き <code>srem</code> を生成するため、命令数に差が出ます（<code>0.5564s</code> vs Rust <code>0.6199s</code> / C <code>0.6425s</code>）。',
      'ErisScript <code>--release</code> takes an unsigned remainder <code>urem</code> fast path for non-negative values. Rust emits signed <code>srem</code>, creating a difference in instruction count (<code>0.5564s</code> vs Rust <code>0.6199s</code> / C <code>0.6425s</code>).',
    ),
  },
  {
    title: l('4. strings — 遅延分割ビュー', '4. strings — Lazy split view'),
    body: l(
      'ErisScript の <code>s.split(...)</code> は <code>FLAG_LAZY_SPLIT</code> による遅延分割ビューです。Rust の <code>split().collect::&lt;Vec&lt;_&gt;&gt;()</code> のように全スライスを即時構築する実装とはデータ構造戦略が異なります。最終的な出力結果は一致しています。',
      'ErisScript <code>s.split(...)</code> uses a lazy split view via <code>FLAG_LAZY_SPLIT</code>. This differs from eagerly building all slices like Rust\'s <code>split().collect::&lt;Vec&lt;_&gt;&gt;()</code>. Final output matches identically.',
    ),
  },
  {
    title: l('5. sieve — 誤差範囲で同等', '5. sieve — Tied within noise'),
    body: l(
      'ErisScript <code>0.5292 ± 0.0471s</code> vs Rust <code>0.5479 ± 0.0303s</code> vs C <code>0.5491 ± 0.0401s</code>。分布が重なっており、Rust / C と実質同等です。',
      'ErisScript <code>0.5292 ± 0.0471s</code> vs Rust <code>0.5479 ± 0.0303s</code> vs C <code>0.5491 ± 0.0401s</code>. Distributions overlap, making it effectively equal to Rust and C.',
    ),
  },
  {
    title: l('6. hello — 性能比較ではなく参考値', '6. hello — Reference value, not a comparison'),
    body: l(
      '実行時間が数 ms の起動遅延のみのため、性能比較ではなくバイナリサイズと起動コストの参考値として扱っています（<code>strip</code> 後 <code>100,496 B / 98.1 KB</code>、非 strip <code>113,912 B</code>）。再現: <code>ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib &amp;&amp; /tmp/fib 40</code>',
      'Only a few milliseconds of startup latency, so treated as a binary-size and startup reference (<code>100,496 B / 98.1 KB</code> stripped, <code>113,912 B</code> unstripped). Reproduce: <code>ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib &amp;&amp; /tmp/fib 40</code>',
    ),
  },
]
