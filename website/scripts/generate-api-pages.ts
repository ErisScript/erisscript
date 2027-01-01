// Generates the thin VitePress markdown pages for:
//   - language top pages (/ja/, /en/)
//   - docs home pages (/ja/docs/, /en/docs/, and archived /docs/v1.3.x/)
//   - API module / ecosystem / core / explorer pages (including usage examples)
//   - examples, benchmarks, and registry pages
// Run from website/: pnpm gen:pages
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { STD_MODULES, modulesForVersion } from '../docs/.vitepress/theme/data/api-std.ts'
import { CORE_REFERENCE } from '../docs/.vitepress/theme/data/api-core.ts'
import { ECOSYSTEM_APIS } from '../docs/.vitepress/theme/data/api-ecosystem.ts'
import { VERSIONS } from '../docs/.vitepress/theme/data/versions.ts'
import { CORE_USAGE, STD_USAGE } from '../docs/.vitepress/theme/data/api-usage.ts'
import { pick, sinceAllows, type UsageExample } from '../docs/.vitepress/theme/data/api-types.ts'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const DOCS = path.resolve(__dirname, '../docs')
const USAGE_DIR = path.resolve(__dirname, '../docs/.vitepress/theme/data/usage')

type Lang = 'ja' | 'en'
const LOCALES: { prefix: Lang; lang: Lang }[] = [
  { prefix: 'ja', lang: 'ja' },
  { prefix: 'en', lang: 'en' },
]

const LANG_BY_EXT: Record<string, string> = {
  '.ers': 'ers',
  '.ersx': 'ersx',
  '.bash': 'bash',
  '.sh': 'bash',
  '.json': 'json',
  '.toml': 'toml',
  '.c': 'c',
  '.txt': 'text',
}

function docsPathFor(versionId: string): string {
  return versionId === 'v1.3.x' ? 'docs/v1.3.x' : 'docs'
}

function write(relPath: string, content: string): void {
  const full = path.join(DOCS, relPath)
  fs.mkdirSync(path.dirname(full), { recursive: true })
  fs.writeFileSync(full, content.endsWith('\n') ? content : `${content}\n`, 'utf8')
}

function frontmatter(title: string, description: string, extra = ''): string {
  return `---\ntitle: ${JSON.stringify(title)}\ndescription: ${JSON.stringify(description)}\n${extra}---\n`
}

function readUsageCode(file: string): { code: string; lang: string; fence: string } {
  const full = path.join(USAGE_DIR, file)
  const code = fs.readFileSync(full, 'utf8').trimEnd()
  const lang = LANG_BY_EXT[path.extname(file)] ?? 'ers'
  const backticks = [...code.matchAll(/`+/g)].map((m) => m[0].length)
  const fenceLen = Math.max(3, ...backticks.map((n) => n + 1))
  return { code, lang, fence: '`'.repeat(fenceLen) }
}

function renderUsage(items: UsageExample[] | undefined, lang: Lang, versionId: string): string {
  const filtered = (items ?? []).filter((item) => sinceAllows(item.since, versionId))
  if (filtered.length === 0) return ''
  const lines: string[] = [`## ${lang === 'ja' ? '使い方' : 'Usage'}`]
  for (const item of filtered) {
    lines.push('', `### ${pick(item.title, lang)}`)
    if (item.intro) lines.push('', pick(item.intro, lang))
    const { code, lang: codeLang, fence } = readUsageCode(item.code)
    lines.push('', `${fence}${codeLang}`, code, fence)
    if (item.after) lines.push('', pick(item.after, lang))
  }
  return lines.join('\n')
}

for (const version of VERSIONS) {
  const modules = modulesForVersion(version.id)
  for (const locale of LOCALES) {
    const ja = locale.lang === 'ja'
    const root = `${locale.prefix}/${docsPathFor(version.id)}`

    // API overview
    write(
      `${root}/api/index.md`,
      `${frontmatter(
        ja ? 'API リファレンス' : 'API Reference',
        ja
          ? 'ErisScript の組み込み API（std:* 標準ライブラリ、組み込みグローバル、公式エコシステムライブラリ）の一覧と横断検索。'
          : 'Index and cross-search for ErisScript built-in APIs: std:* standard library, built-in globals, and official ecosystem libraries.',
      )}\n# ${ja ? 'API リファレンス' : 'API Reference'}\n\n${
        ja
          ? 'ErisScript に同梱される標準ライブラリ（`std:*`）、追加 import なしで使える組み込みグローバル、公式エコシステムライブラリの API を横断検索できます。各モジュールのページには具体的な使用例があります。'
          : 'Cross-search the bundled standard library (`std:*`), built-in globals available without imports, and official ecosystem library APIs. Each module page includes concrete usage examples.'
      }\n\n<ApiExplorer version="${version.id}" />\n`,
    )

    // Core globals
    write(
      `${root}/api/core.md`,
      `${frontmatter(
        ja ? '組み込みグローバル' : 'Built-in Globals',
        ja
          ? 'console、Math、JSON、parseInt/parseFloat、String/Array/Map/Set、Promise、atomic、Error など追加 import なしで使える組み込み API。'
          : 'Built-in APIs available without imports: console, Math, JSON, parseInt/parseFloat, String/Array/Map/Set, Promise, atomic, Error.',
      )}\n# ${ja ? '組み込みグローバル' : 'Built-in Globals'}\n\n${
        ja
          ? '追加の `import` なしで使える言語組み込みの型・オブジェクト・メソッドです。'
          : 'Language built-in types, objects, and methods available without any import.'
      }\n\n<ApiCore version="${version.id}" />\n\n${renderUsage(CORE_USAGE, locale.lang, version.id)}\n`,
    )

    // std modules (with concrete usage)
    for (const mod of modules) {
      const usage = renderUsage(STD_USAGE[mod.id], locale.lang, version.id)
      write(
        `${root}/api/std/${mod.id}.md`,
        `${frontmatter(mod.title, pick(mod.summary, locale.lang))}\n# ${mod.title}\n\n<ApiModule id="${mod.id}" version="${version.id}" />\n\n${usage}\n`,
      )
    }

    // ecosystem APIs
    for (const api of ECOSYSTEM_APIS) {
      write(
        `${root}/api/ecosystem/${api.id}.md`,
        `${frontmatter(api.title, pick(api.summary, locale.lang))}\n# ${api.title}\n\n<ApiEcosystem id="${api.id}" />\n`,
      )
    }

    // Examples page
    write(
      `${root}/examples.md`,
      `${frontmatter(
        ja ? '作例・GUI ショーケース' : 'Examples & GUI showcase',
        ja
          ? 'std:ui + eris-wgpu の描画キャプチャ、JSX / チェーンメソッド両対応コード、HTTP サーバー、async/sync、Wasm 連携、v1.4 の新機能サンプル。'
          : 'std:ui + eris-wgpu capture, identical JSX and chained-method trees, HTTP server, async/sync, Wasm embedding, and v1.4 feature samples.',
      )}\n# ${ja ? '作例・GUI ショーケース' : 'Examples & GUI Showcase'}\n\n${
        ja
          ? '実機 eris-wgpu 描画キャプチャ、JSX / チェーンメソッド両対応コード、HTTP サーバー、非同期同期プリミティブ、Wasm 連携の例です。'
          : 'Real eris-wgpu captures, JSX / chained-method code, an HTTP server, async synchronization primitives, and Wasm embedding.'
      }\n\n<ExamplesPage version="${version.id}" />\n`,
    )

    // Benchmarks page
    write(
      `${root}/benchmarks.md`,
      `${frontmatter(
        ja ? 'マイクロベンチマーク' : 'Microbenchmarks',
        ja
          ? 'ErisScript の Linux x64 マイクロベンチマーク結果（v1.3.3 計測）。structs、intloop、sieve、strings、fib、hello を Rust / C と比較。'
          : 'ErisScript Linux x64 microbenchmark results (measured on v1.3.3): structs, intloop, sieve, strings, fib, and hello vs Rust and C.',
      )}\n# ${ja ? 'マイクロベンチマーク' : 'Microbenchmarks'}\n\n<BenchmarksPage version="${version.id}" />\n`,
    )

    // Registry page
    write(
      `${root}/registry.md`,
      `${frontmatter(
        ja ? 'パッケージレジストリ' : 'Package Registry',
        ja
          ? '公式 ErisScript パッケージレジストリを検索。SHA-256 で検証されたパッケージを eris install で導入。'
          : 'Search the official ErisScript package registry and install SHA-256 verified packages with eris install.',
      )}\n# ${ja ? 'パッケージレジストリ' : 'Package Registry'}\n\n${
        ja
          ? '公式レジストリ [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry) を公式サイト内に統合。GitHub Releases と SHA-256 で検証されたパッケージを `eris install <name>` で導入できます。'
          : 'The official [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry) is integrated here. Install SHA-256 verified packages with `eris install <name>`.'
      }\n\n<RegistryBrowser />\n`,
    )

    // Docs home page
    const docsTitle = ja
      ? version.id === 'v1.3.x'
        ? 'ドキュメント（v1.3.x アーカイブ）'
        : 'ドキュメント'
      : version.id === 'v1.3.x'
        ? 'Documentation (v1.3.x archive)'
        : 'Documentation'
    write(
      `${root}/index.md`,
      `${frontmatter(
        docsTitle,
        ja
          ? `ErisScript ${version.id}（${version.tag}）のドキュメント一覧。ガイド、CLI、言語仕様、std:* API リファレンス、作例、ベンチマーク。`
          : `ErisScript ${version.id} (${version.tag}) documentation: guides, CLI, language reference, std:* API reference, examples, and benchmarks.`,
      )}\n# ${docsTitle}\n\n<DocsHome version="${version.id}" />\n`,
    )
  }
}

// Language top pages (unified across versions)
for (const locale of LOCALES) {
  const ja = locale.lang === 'ja'
  write(
    `${locale.prefix}/index.md`,
    `---\nlayout: home\nmarkdownStyles: false\nsidebar: false\naside: false\ntitle: "ErisScript"\ntitleTemplate: false\ndescription: ${JSON.stringify(
      ja
        ? 'ErisScript 公式サイト。静的型付け・LLVM 18 AOT コンパイル・完全セルフホスト言語。JavaScript の書き味を捨てずにネイティブ性能と予測可能性を手に入れる。'
        : 'Official ErisScript website. A statically typed, fully self-hosted language compiled AOT through LLVM 18.',
    )}\n---\n\n<HomePage />\n`,
  )
}

console.log('Generated top/docs/API pages into', DOCS, `(${STD_MODULES.length} std modules)`)
