import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vitepress'
import { STD_MODULES, modulesForVersion } from './theme/data/api-std.ts'
import { CORE_REFERENCE } from './theme/data/api-core.ts'
import { ECOSYSTEM_APIS, findEcosystemApi } from './theme/data/api-ecosystem.ts'
import { BENCH_ROWS, BENCH_AUDIT_NOTES, BENCH_MEASURED_TAG } from './theme/data/benchmarks.ts'
import { HERO, FEATURES, ECOSYSTEM_REPOS } from './theme/data/ecosystem.ts'
import { pick, sinceAllows, type ApiGroup } from './theme/data/api-types.ts'
import { VERSIONS } from './theme/data/versions.ts'
import { eriscriptGrammar, eriscriptJsxGrammar } from './shiki/eriscript.ts'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const DOCS_DIR = path.resolve(__dirname, '..')
const SITE_URL = (process.env.SITE_URL || 'https://erisscript.pages.dev').replace(/\/+$/, '')

const JA_DESCRIPTION =
  'ErisScript 公式サイト。静的型付け・LLVM 18 AOT コンパイル・完全セルフホスト言語。JavaScript の書き味を捨てずにネイティブ性能と予測可能性を手に入れる。WebAssembly、JSX、C 相互運用、標準ライブラリ API リファレンス。'
const EN_DESCRIPTION =
  'Official ErisScript website. A statically typed, fully self-hosted language compiled AOT through LLVM 18. Keep JavaScript ergonomics with native performance and predictability. WebAssembly, JSX, C interop, and standard library API reference.'

function normalizeRoute(p: string): string {
  let x = p.replace(/\.md$/, '')
  if (x === 'index') return '/'
  if (x.endsWith('/index')) x = x.slice(0, -'index'.length)
  x = `/${x}`.replace(/\/+$/, '')
  return x || '/'
}

function collectRoutes(dir: string, base = ''): string[] {
  const out: string[] = []
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.') || entry.name === 'public' || entry.name === 'node_modules') continue
    const full = path.join(dir, entry.name)
    const rel = base ? `${base}/${entry.name}` : entry.name
    if (entry.isDirectory()) {
      out.push(...collectRoutes(full, rel))
    } else if (entry.name.endsWith('.md')) {
      out.push(normalizeRoute(rel))
    }
  }
  return out
}

const ROUTES = collectRoutes(DOCS_DIR).sort()

function pageUrl(relativePath: string): string {
  let p = relativePath.replace(/(^|\/)index\.md$/, '$1').replace(/\.md$/, '.html')
  if (p === '') return `${SITE_URL}/`
  return `${SITE_URL}/${p}`
}

interface SidebarItem {
  text: string
  link?: string
  collapsed?: boolean
  items?: SidebarItem[]
}

function guideSidebar(prefix: string, lang: 'ja' | 'en', versionId: string): SidebarItem[] {
  const ja = lang === 'ja'
  const items: SidebarItem[] = [
    { text: ja ? 'はじめる' : 'Getting started', link: `${prefix}/guide/getting-started` },
    { text: ja ? 'CLI & オプション' : 'CLI & flags', link: `${prefix}/guide/cli` },
    { text: ja ? '言語仕様・JSX' : 'Language & JSX', link: `${prefix}/guide/language` },
    { text: ja ? 'パッケージと eris.toml' : 'Packages & eris.toml', link: `${prefix}/guide/packages` },
    { text: ja ? 'C / Wasm 相互運用' : 'C / Wasm interop', link: `${prefix}/guide/interop` },
  ]
  if (versionId !== 'v1.3.x') {
    items.push({ text: ja ? 'エディタサポート' : 'Editors', link: `${prefix}/guide/editors` })
  }
  items.push({ text: ja ? 'パッケージ公開' : 'Publishing packages', link: `${prefix}/guide/publishing` })
  return items
}

function sidebarFor(prefix: string, lang: 'ja' | 'en', versionId: string): SidebarItem[] {
  const ja = lang === 'ja'
  const locale = prefix.startsWith('/en') ? '/en' : '/ja'
  const modules: SidebarItem[] = modulesForVersion(versionId).map((m) => ({
    text: m.title,
    link: `${prefix}/api/std/${m.id}`,
  }))
  return [
    {
      text: ja ? 'ガイド' : 'Guide',
      items: guideSidebar(prefix, lang, versionId),
    },
    {
      text: ja ? 'API リファレンス' : 'API reference',
      items: [
        { text: ja ? 'API 概要・横断検索' : 'API overview & search', link: `${prefix}/api/` },
        { text: ja ? '組み込みグローバル' : 'Built-in globals', link: `${prefix}/api/core` },
        {
          text: ja ? '標準ライブラリ (std:*)' : 'Standard library (std:*)',
          collapsed: false,
          items: modules,
        },
        {
          text: ja ? 'エコシステム API' : 'Ecosystem APIs',
          collapsed: false,
          items: [
            { text: 'eris-wgpu', link: `${prefix}/api/ecosystem/eris-wgpu` },
            { text: 'wgpui-kit', link: `${prefix}/api/ecosystem/wgpui-kit` },
            { text: 'eriten', link: `${prefix}/api/ecosystem/eriten` },
          ],
        },
      ],
    },
    {
      text: ja ? 'リファレンス' : 'Reference',
      items: [
        { text: ja ? '作例' : 'Examples', link: `${prefix}/examples` },
        { text: ja ? 'ベンチマーク' : 'Benchmarks', link: `${prefix}/benchmarks` },
        { text: ja ? 'レジストリ' : 'Registry', link: `${prefix}/registry` },
        { text: ja ? 'リリースノート' : 'Release notes', link: `${locale}/releases` },
      ],
    },
  ]
}

function buildSidebar(lang: 'ja' | 'en'): Record<string, SidebarItem[]> {
  const map: Record<string, SidebarItem[]> = {}
  const locale = lang === 'en' ? '/en' : '/ja'
  for (const version of VERSIONS) {
    const prefix = `${locale}/docs${version.id === 'v1.3.x' ? '/v1.3.x' : ''}`
    map[`${prefix}/`] = sidebarFor(prefix, lang, version.id)
  }
  // Keep the docs sidebar on the release-notes page too.
  map[`${locale}/releases`] = sidebarFor(`${locale}/docs`, lang, 'v1.5.x')
  return map
}

const JA_SEARCH = {
  button: { buttonText: '検索', buttonAriaLabel: '検索' },
  modal: {
    displayDetails: '詳細リストを表示',
    resetButtonTitle: '検索をリセット',
    backButtonTitle: '検索を閉じる',
    noResultsText: '一致する結果がありません:',
    footer: {
      selectText: '選択',
      selectKeyAriaLabel: 'Enter',
      navigateText: '移動',
      navigateUpKeyAriaLabel: '上矢印',
      navigateDownKeyAriaLabel: '下矢印',
      closeText: '閉じる',
      closeKeyAriaLabel: 'Escape',
    },
  },
}

const EN_SEARCH = {
  button: { buttonText: 'Search', buttonAriaLabel: 'Search' },
  modal: {
    displayDetails: 'Display detailed list',
    resetButtonTitle: 'Reset search',
    backButtonTitle: 'Close search',
    noResultsText: 'No results for',
    footer: {
      selectText: 'to select',
      selectKeyAriaLabel: 'enter',
      navigateText: 'to navigate',
      navigateUpKeyAriaLabel: 'up arrow',
      navigateDownKeyAriaLabel: 'down arrow',
      closeText: 'to close',
      closeKeyAriaLabel: 'escape',
    },
  },
}

function japaneseTokenizer(text: string): string[] {
  const tokens: string[] = []
  const segments = text.toLowerCase().split(/[\s\p{P}\p{S}]+/u)
  for (const seg of segments) {
    if (!seg) continue
    for (const latin of seg.matchAll(/[a-z0-9_$.<>/-]+/g)) {
      tokens.push(latin[0])
    }
    const cjk = seg.match(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]+/gu) ?? []
    for (const part of cjk) {
      if (part.length <= 2) {
        tokens.push(part)
      } else {
        for (let i = 0; i < part.length - 1; i++) {
          tokens.push(part.slice(i, i + 2))
        }
      }
    }
  }
  return tokens
}

interface PageSplitSection {
  anchor?: string
  titles: string[]
  text: string
}

const HEADING_RE = /<h(\d*).*?>(.*?<a.*? href="#.*?".*?>.*?<\/a>)<\/h\1>/gi
const HEADING_CONTENT_RE = /(.*?)<a.*? href="#(.*?)".*?>.*?<\/a>/i

function stripTags(html: string): string {
  return html.replace(/<[^>]*>/g, '').replace(/\s+/g, ' ').trim()
}

function* defaultSections(html: string): Generator<PageSplitSection> {
  const result = html.split(HEADING_RE)
  result.shift()
  let parentTitles: string[] = []
  for (let i = 0; i < result.length; i += 3) {
    const level = parseInt(result[i]) - 1
    const heading = result[i + 1]
    const headingResult = HEADING_CONTENT_RE.exec(heading)
    const title = stripTags(headingResult?.[1] ?? '')
    const anchor = headingResult?.[2] ?? ''
    const text = stripTags(result[i + 2] ?? '')
    if (!title) continue
    let titles = parentTitles.slice(0, level)
    titles[level] = title
    titles = titles.filter(Boolean)
    if (text) {
      yield { anchor, titles, text }
    }
    if (level === 0) {
      parentTitles = [title]
    } else {
      parentTitles[level] = title
    }
  }
}

function itemText(groups: ApiGroup[], lang: 'ja' | 'en', versionId: string): string {
  const out: string[] = []
  for (const group of groups) {
    out.push(pick(group.title, lang))
    for (const item of group.items) {
      if (!sinceAllows(item.since, versionId)) continue
      out.push(`${item.sig} ${pick(item.d, lang)}`)
    }
  }
  return out.join('\n')
}

function extraSections(rel: string, lang: 'ja' | 'en', versionId: string): PageSplitSection[] {
  const isJa = lang === 'ja'
  const sections: PageSplitSection[] = []

  if (!/^(ja|en)\//.test(rel)) {
    return sections
  }

  const stdMatch = rel.match(/\/api\/std\/([a-z]+)\.md$/)
  if (stdMatch) {
    const mod = STD_MODULES.find((m) => m.id === stdMatch[1])
    if (mod) {
      const summary = pick(mod.summary, lang)
      const notes = (mod.notes ?? []).map((n) => pick(n, lang)).join('\n')
      const text = `${summary}\n${notes}\n${itemText(mod.groups, lang, versionId)}`
      sections.push({ anchor: '', titles: [`${mod.title} — ${summary}`], text })
    }
    return sections
  }

  if (rel.endsWith('/api/core.md')) {
    const core = CORE_REFERENCE
    const text = `${pick(core.summary, lang)}\n${itemText(core.groups, lang, versionId)}`
    sections.push({ anchor: '', titles: [isJa ? '組み込みグローバル' : 'Built-in globals'], text })
    return sections
  }

  const ecoMatch = rel.match(/\/api\/ecosystem\/([a-z-]+)\.md$/)
  if (ecoMatch) {
    const api = findEcosystemApi(ecoMatch[1])
    if (api) {
      const summary = pick(api.summary, lang)
      const text = `${summary}\n${itemText(api.groups, lang, versionId)}`
      sections.push({ anchor: '', titles: [`${api.title} v${api.version} — ${summary}`], text })
    }
    return sections
  }

  if (rel.endsWith('/api/index.md')) {
    const mods = modulesForVersion(versionId)
      .map((m) => `${m.title} ${pick(m.summary, lang)}`)
      .join('\n')
    const eco = ECOSYSTEM_APIS.map((a) => `${a.title} v${a.version} ${pick(a.summary, lang)}`).join('\n')
    const core = pick(CORE_REFERENCE.summary, lang)
    sections.push({
      anchor: '',
      titles: [isJa ? 'API リファレンス' : 'API Reference'],
      text: `${isJa ? '標準ライブラリ std:* 組み込みグローバル 横断検索' : 'Standard library std:* built-in globals cross-search'}\n${core}\n${mods}\n${eco}`,
    })
    return sections
  }

  if (rel.endsWith('/examples.md')) {
    const topics = isJa
      ? '作例 GUI ショーケース std:ui eris-wgpu JSX チェーンメソッド wgpu_ui_app.ers wgpui-kit std:http HttpRouter async await std:sync Mutex atomic std:wasm WasmInstance'
      : 'Examples GUI showcase std:ui eris-wgpu JSX chained methods wgpu_ui_app.ers wgpui-kit std:http HttpRouter async await std:sync Mutex atomic std:wasm WasmInstance'
    const extra = versionId === 'v1.3.x'
      ? ''
      : isJa
        ? 'タプル 分割代入 tuple destructuring std:datetime タイムゾーン ISO 8601 std:cli CLI ビルダー std:log std:trace 構造化ログ スパン計測'
        : 'Tuple destructuring std:datetime time zones ISO 8601 std:cli CLI builder std:log std:trace structured logging span timing'
    sections.push({
      anchor: '',
      titles: [isJa ? '作例・GUI ショーケース' : 'Examples & GUI showcase'],
      text: `${topics}\n${extra}`,
    })
    return sections
  }

  if (rel.endsWith('/benchmarks.md')) {
    const rows = BENCH_ROWS.map((r) => `${r.name} ${pick(r.note, lang)}`).join('\n')
    const audit = BENCH_AUDIT_NOTES.map((n) => `${pick(n.title, lang)} ${stripTags(pick(n.body, lang))}`).join('\n')
    sections.push({
      anchor: '',
      titles: [isJa ? 'マイクロベンチマーク' : 'Microbenchmarks'],
      text: `${BENCH_MEASURED_TAG} ${BENCH_ROWS.length} benchmarks Rust C gcc rustc\n${rows}\n${audit}`,
    })
    return sections
  }

  if (rel.endsWith('/registry.md')) {
    sections.push({
      anchor: '',
      titles: [isJa ? 'パッケージレジストリ' : 'Package Registry'],
      text: isJa
        ? 'パッケージレジストリ eris install eris-wgpu eriten wgpui-kit eris-registry 検索 SHA-256'
        : 'Package registry eris install eris-wgpu eriten wgpui-kit eris-registry search SHA-256',
    })
    return sections
  }

  const catalog = isJa ? 'ガイド CLI 言語仕様 パッケージ 相互運用 API 作例 ベンチマーク レジストリ' : 'Guide CLI language packages interop API examples benchmarks registry'

  if (/^(ja|en)\/index\.md$/.test(rel)) {
    const text = `${pick(HERO.title, lang)}\n${pick(HERO.lead, lang)}\n${FEATURES.map((f) => `${pick(f.title, lang)} ${pick(f.body, lang)}`).join('\n')}\n${ECOSYSTEM_REPOS.map((r) => `${r.name} ${pick(r.desc, lang)}`).join('\n')}\n${catalog}`
    sections.push({ anchor: '', titles: ['ErisScript'], text })
    return sections
  }

  if (/^(ja|en)\/docs(\/v1\.3\.x)?\/index\.md$/.test(rel)) {
    const mods = modulesForVersion(versionId)
      .map((m) => `${m.title} ${pick(m.summary, lang)}`)
      .join('\n')
    const text = `${isJa ? 'ドキュメント ガイド API リファレンス 作例 ベンチマーク レジストリ' : 'Documentation guide API reference examples benchmarks registry'}\n${catalog}\n${mods}`
    sections.push({ anchor: '', titles: [`${versionId} ${isJa ? 'ドキュメント' : 'Documentation'}`], text })
    return sections
  }

  return sections
}

function createSplitter() {
  return function* split(file: string, html: string): Generator<PageSplitSection> {
    yield* defaultSections(html)
    const rel = path.relative(DOCS_DIR, file).split(path.sep).join('/')
    const lang: 'ja' | 'en' = rel.startsWith('en/') ? 'en' : 'ja'
    const versionId = /\/docs\/v1\.3\.x(?:\/|$)/.test(rel) ? 'v1.3.x' : 'v1.5.x'
    yield* extraSections(rel, lang, versionId)
  }
}

const JSON_LD = {
  '@context': 'https://schema.org',
  '@type': 'SoftwareSourceCode',
  name: 'ErisScript',
  description: JA_DESCRIPTION,
  url: `${SITE_URL}/`,
  codeRepository: 'https://github.com/ErisScript/erisscript',
  programmingLanguage: 'ErisScript',
  license: 'https://www.apache.org/licenses/LICENSE-2.0',
  author: {
    '@type': 'Organization',
    name: 'ErisScript Organization',
    url: 'https://github.com/ErisScript',
  },
  sameAs: ['https://github.com/ErisScript/erisscript'],
}

const JA_THEME_LABELS = {
  outline: { level: [2, 3] as [number, number], label: 'このページの内容' },
  docFooter: { prev: '前へ', next: '次へ' },
  darkModeSwitchLabel: '外観',
  darkModeSwitchTitle: 'ダークモードに切り替える',
  lightModeSwitchTitle: 'ライトモードに切り替える',
  sidebarMenuLabel: 'メニュー',
  returnToTopLabel: 'トップへ戻る',
  langMenuLabel: '言語',
  skipToContentLabel: '本文へスキップ',
  editLink: {
    pattern: 'https://github.com/ErisScript/erisscript/edit/dev/website/docs/:path',
    text: 'GitHub でこのページを編集',
  },
  footer: {
    message: 'Apache License 2.0 の下で公開されています。',
    copyright: 'Copyright © 2026 ErisScript Organization',
  },
  notFound: {
    title: 'ページが見つかりません',
    quote: '見つからないページもありますが、進む方向を変えずに探し続ければ、たどり着くべき場所へたどり着くでしょう。',
    linkText: 'ホームへ戻る',
    linkLabel: 'ホームへ戻る',
  },
}

const EN_THEME_LABELS = {
  outline: { level: [2, 3] as [number, number], label: 'On this page' },
  docFooter: { prev: 'Previous page', next: 'Next page' },
  darkModeSwitchLabel: 'Appearance',
  darkModeSwitchTitle: 'Switch to dark mode',
  lightModeSwitchTitle: 'Switch to light mode',
  sidebarMenuLabel: 'Menu',
  returnToTopLabel: 'Return to top',
  langMenuLabel: 'Language',
  skipToContentLabel: 'Skip to content',
  editLink: {
    pattern: 'https://github.com/ErisScript/erisscript/edit/dev/website/docs/:path',
    text: 'Edit this page on GitHub',
  },
  footer: {
    message: 'Released under the Apache License 2.0.',
    copyright: 'Copyright © 2026 ErisScript Organization',
  },
  notFound: {
    title: 'PAGE NOT FOUND',
    quote: "But if you don't change your direction, and if you keep looking, you may end up where you are heading.",
    linkText: 'Take me home',
    linkLabel: 'go to home',
  },
}

export default defineConfig({
  lang: 'ja-JP',
  title: 'ErisScript',
  titleTemplate: ':title | ErisScript',
  description: JA_DESCRIPTION,
  appearance: true,
  cleanUrls: false,

  markdown: {
    languages: ['typescript', 'tsx', eriscriptGrammar, eriscriptJsxGrammar],
  },

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/icon.svg' }],
    ['link', { rel: 'icon', type: 'image/png', href: '/icon.png' }],
    ['link', { rel: 'apple-touch-icon', href: '/icon.png' }],
    ['link', { rel: 'manifest', href: '/site.webmanifest' }],
    ['meta', { name: 'theme-color', content: '#e11d48' }],
    ['meta', { name: 'theme-color', content: '#09090b', media: '(prefers-color-scheme: dark)' }],
    ['meta', { name: 'author', content: 'ErisScript Organization' }],
    [
      'meta',
      {
        name: 'keywords',
        content:
          'ErisScript, programming language, LLVM 18, AOT compiler, WebAssembly, Wasm, self-hosted, JavaScript syntax, TypeScript types, static typing, プログラミング言語, コンパイラ',
      },
    ],
    ['meta', { name: 'robots', content: 'index, follow, max-image-preview:large' }],
    ['meta', { property: 'og:site_name', content: 'ErisScript' }],
    ['meta', { property: 'og:image', content: `${SITE_URL}/ogp.png` }],
    ['meta', { property: 'og:image:type', content: 'image/png' }],
    ['meta', { property: 'og:image:width', content: '1200' }],
    ['meta', { property: 'og:image:height', content: '630' }],
    ['meta', { property: 'og:image:alt', content: 'ErisScript — JavaScript ergonomics, native performance' }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
    ['meta', { name: 'twitter:image', content: `${SITE_URL}/ogp.png` }],
    ['meta', { name: 'twitter:image:alt', content: 'ErisScript' }],
    ['script', { type: 'application/ld+json' }, JSON.stringify(JSON_LD)],
  ],

  sitemap: {
    hostname: SITE_URL,
    transformItems(items) {
      return items.filter((item) => {
        const url = (item as { url?: string }).url ?? ''
        return url !== '' && url !== '/' && url !== 'index.html'
      })
    },
  },

  transformHead({ pageData }) {
    const rel = pageData.relativePath
    const locMatch = rel.match(/^(ja|en)\/(.+)$/)

    // Language-less redirect page (docs/index.md): noindex, canonical to /ja/.
    if (!locMatch) {
      return [
        ['meta', { name: 'robots', content: 'noindex, follow' }],
        ['link', { rel: 'canonical', href: `${SITE_URL}/ja/` }],
      ]
    }

    const lang = locMatch[1] as 'ja' | 'en'
    const rest = locMatch[2]
    const jaUrl = pageUrl(`ja/${rest}`)
    const enUrl = pageUrl(`en/${rest}`)
    const canonical = lang === 'en' ? enUrl : jaUrl
    const title = pageData.title ? `${pageData.title} | ErisScript` : 'ErisScript'
    const description = pageData.description || (lang === 'en' ? EN_DESCRIPTION : JA_DESCRIPTION)
    const type = /(^|\/)index\.md$/.test(rel) ? 'website' : 'article'

    return [
      ['link', { rel: 'canonical', href: canonical }],
      ['link', { rel: 'alternate', hreflang: 'ja', href: jaUrl }],
      ['link', { rel: 'alternate', hreflang: 'en', href: enUrl }],
      ['link', { rel: 'alternate', hreflang: 'x-default', href: jaUrl }],
      ['meta', { property: 'og:title', content: title }],
      ['meta', { property: 'og:description', content: description }],
      ['meta', { property: 'og:url', content: canonical }],
      ['meta', { property: 'og:type', content: type }],
      ['meta', { property: 'og:locale', content: lang === 'en' ? 'en_US' : 'ja_JP' }],
      ['meta', { property: 'og:locale:alternate', content: lang === 'en' ? 'ja_JP' : 'en_US' }],
      ['meta', { name: 'twitter:title', content: title }],
      ['meta', { name: 'twitter:description', content: description }],
    ]
  },

  locales: {
    ja: {
      label: '日本語',
      lang: 'ja-JP',
      title: 'ErisScript',
      description: JA_DESCRIPTION,
      themeConfig: JA_THEME_LABELS,
    },
    en: {
      label: 'English',
      lang: 'en-US',
      title: 'ErisScript',
      description: EN_DESCRIPTION,
      themeConfig: EN_THEME_LABELS,
    },
  },

  themeConfig: {
    ...JA_THEME_LABELS,
    logo: '/icon.svg',
    siteTitle: 'ErisScript',
    nav: [
      { component: 'VersionNav' },
      { component: 'VersionSwitcher' },
    ],
    sidebar: {
      ...buildSidebar('ja'),
      ...buildSidebar('en'),
    },
    socialLinks: [
      { icon: 'github', link: 'https://github.com/ErisScript/erisscript' },
    ],
    search: {
      provider: 'local',
      options: {
        detailedView: true,
        translations: EN_SEARCH,
        locales: {
          ja: { translations: JA_SEARCH },
          en: { translations: EN_SEARCH },
        },
        miniSearch: {
          options: {
            tokenize: japaneseTokenizer,
          },
          _splitIntoSections: createSplitter(),
          searchOptions: {
            combineWith: 'AND',
            fuzzy: 0.1,
            prefix: true,
            boost: { title: 4, titles: 2, text: 1 },
          },
        },
      },
    },
  },

  vite: {
    define: {
      __VERSION_ROUTES__: JSON.stringify(ROUTES),
      __SITE_URL__: JSON.stringify(SITE_URL),
    },
  },

  buildEnd(siteConfig) {
    const robots = `User-agent: *\nAllow: /\n\nSitemap: ${SITE_URL}/sitemap.xml\n`
    fs.writeFileSync(path.join(siteConfig.outDir, 'robots.txt'), robots, 'utf8')
  },
})
