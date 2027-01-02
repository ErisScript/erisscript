import { l } from './api-types.ts'

export interface RepoCard {
  name: string
  version: string
  desc: ReturnType<typeof l>
  href: string
  internal?: string
}

export const ECOSYSTEM_REPOS: RepoCard[] = [
  {
    name: 'erisscript',
    version: 'v1.5.1',
    desc: l(
      'セルフホストコンパイラ・C11 ランタイム・40 標準モジュール',
      'Self-hosted compiler, C11 runtime, and 40 standard modules',
    ),
    href: 'https://github.com/ErisScript/erisscript',
  },
  {
    name: 'eris-wgpu',
    version: 'v0.8.0',
    desc: l(
      'wgpu-native 2D GPU 描画ライブラリ（事前コンパイル済みブリッジ同梱）',
      'wgpu-native 2D GPU renderer with a precompiled bridge',
    ),
    href: 'https://github.com/ErisScript/eris-wgpu',
  },
  {
    name: 'wgpui-kit',
    version: 'v0.2.0',
    desc: l(
      'ハイブリッド即時／保持型 GPU UI ツールキット（30+ コンポーネント・JSX 対応）',
      'Hybrid immediate/retained GPU UI toolkit (30+ components, JSX)',
    ),
    href: 'https://github.com/ErisScript/wgpui-kit',
  },
  {
    name: 'eriten',
    version: 'v0.3.0',
    desc: l(
      'Ebiten v2 互換 2D ゲームエンジン（テキスト・ベクタ・オーディオ）',
      'Ebiten v2-compatible 2D game engine (text, vector, audio)',
    ),
    href: 'https://github.com/ErisScript/eriten',
  },
  {
    name: 'eris-editors',
    version: 'v1.3.3',
    desc: l(
      'VS Code / Open VSX / Zed / Neovim 公式拡張（Wasm コア搭載）',
      'VS Code / Open VSX / Zed / Neovim extensions (Wasm core)',
    ),
    href: 'https://github.com/ErisScript/eris-editors',
  },
  {
    name: 'eris-registry',
    version: 'index',
    desc: l(
      'SHA-256 検証付き公式パッケージインデックス',
      'SHA-256 verified official package index',
    ),
    href: 'https://github.com/ErisScript/eris-registry',
    internal: '/registry',
  },
]

export interface FeatureCard {
  idx: string
  title: ReturnType<typeof l>
  body: ReturnType<typeof l>
}

export const FEATURES: FeatureCard[] = [
  {
    idx: '01',
    title: l('ネイティブ AOT & Wasm 出力', 'Native AOT & Wasm output'),
    body: l(
      'LLVM 18 で直接機械語を生成（VM・JIT・JS エンジンなし）。--target wasm32 や wasm32-wasip2（Wasm Component / WIT）出力にも対応しています。',
      'Generates machine code directly via LLVM 18 (no VM, JIT, or JS engine). Also targets wasm32 and wasm32-wasip2 (Wasm Component / WIT).',
    ),
  },
  {
    idx: '02',
    title: l('厳密な静的型付け', 'Strict static typing'),
    body: l(
      'any / unknown / undefined を排除。number = float64、int = int64、null は T? と ?. / ?? で安全に扱います。',
      'No any, unknown, or undefined. number = float64, int = int64, and null is handled safely via T?, ?., and ??.',
    ),
  },
  {
    idx: '03',
    title: l('仮想 DOM なし JSX', 'Zero-VDOM JSX'),
    body: l(
      '構文はほぼ JavaScript のまま（ASI 準拠）。JSX は仮想 DOM なしでチェーンメソッドへ直接展開します。',
      'Syntax stays nearly identical to JavaScript (ASI-compliant). JSX lowers directly to chained methods without a virtual DOM.',
    ),
  },
  {
    idx: '04',
    title: l('値型 struct & 自動メモリ管理', 'Value structs & automatic memory'),
    body: l(
      'struct は C レイアウト互換の値型（インライン格納・コピー意味論）。参照カウント＋適応的循環参照回収でメモリを管理します。',
      'struct is a C-layout-compatible value type (inline storage, copy semantics). Memory is managed via reference counting plus adaptive cycle collection.',
    ),
  },
  {
    idx: '05',
    title: l('C ヘッダ直接 import', 'Direct C header import'),
    body: l(
      'import { ... } from "c:header.h" で C ヘッダを直接読込。生ポインタ操作と C 呼び出しは unsafe {} 内のみに制限されます。',
      'Directly import C headers via c:header.h. Raw pointer operations and C calls are allowed only inside unsafe {}.',
    ),
  },
  {
    idx: '06',
    title: l('並列実行 & 完全セルフホスト', 'Multicore async & self-hosted'),
    body: l(
      'async / await を複数コアで実行。コンパイラ自身が ErisScript で書かれており、eris.toml・共有ストア・eris update を標準装備しています。',
      'async / await runs across multiple cores. The compiler is written in ErisScript itself with eris.toml, a shared store, and eris update.',
    ),
  },
]

export const HERO = {
  title: l(
    'JavaScript の書き味を捨てずに、ネイティブの性能と予測可能性を手に入れる。',
    'Keep the feel of JavaScript, get native performance and predictability.',
  ),
  lead: l(
    'JavaScript / TypeScript の構文と書き味はそのままに、VM・JIT なしでネイティブバイナリや WebAssembly へ AOT コンパイル。Node / Deno / Bun より高速に動作します（Node 資産 / npm は使用不可）。',
    'Keep JavaScript / TypeScript syntax and ergonomics while compiling AOT via LLVM 18 to native binaries and WebAssembly with no VM or JIT. Faster than Node, Deno, and Bun — the npm ecosystem is not supported.',
  ),
  meta: l(
    '静的型付け · LLVM 18 AOT · 完全セルフホスト · Apache-2.0',
    'Statically typed · LLVM 18 AOT · Fully self-hosted · Apache-2.0',
  ),
}

export const GITHUB_URL = 'https://github.com/ErisScript/erisscript'
export const ORG_URL = 'https://github.com/ErisScript'
export const RELEASES_URL = 'https://github.com/ErisScript/erisscript/releases'
export const REGISTRY_REPO_URL = 'https://github.com/ErisScript/eris-registry'
export const REGISTRY_RAW_INDEX = 'https://raw.githubusercontent.com/ErisScript/eris-registry/main/index.json'
export const REGISTRY_RAW_SEARCH = 'https://raw.githubusercontent.com/ErisScript/eris-registry/main/site/data/search.json'
