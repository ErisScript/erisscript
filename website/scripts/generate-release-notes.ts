// Generates docs/{ja,en}/releases.md from the repository's CHANGELOG.md.
// Run from website/: pnpm gen:release
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { l, pick } from '../docs/.vitepress/theme/data/api-types.ts'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const ROOT = path.resolve(__dirname, '../..')
const CHANGELOG = path.join(ROOT, 'CHANGELOG.md')
const DOCS = path.resolve(__dirname, '../docs')

type Lang = 'ja' | 'en'

interface ReleaseItem {
  type?: string
  text: string
}

interface ReleaseCategory {
  name: string
  items: ReleaseItem[]
}

interface Release {
  version: string
  categories: ReleaseCategory[]
  compareFrom?: string
  compareUrl?: string
}

const CATEGORY_LABELS: Record<string, ReturnType<typeof l>> = {
  General: l('一般', 'General'),
  Compiler: l('コンパイラ', 'Compiler'),
  'Standard library': l('標準ライブラリ', 'Standard library'),
  Tools: l('ツール', 'Tools'),
  Docs: l('ドキュメント', 'Docs'),
  Note: l('注意', 'Note'),
  CI: l('CI', 'CI'),
  Examples: l('作例', 'Examples'),
  'Editor extensions': l('エディタ拡張', 'Editor extensions'),
}

const TYPE_LABELS: Record<string, ReturnType<typeof l>> = {
  Feat: l('新機能', 'Feat'),
  Add: l('追加', 'Add'),
  Fix: l('修正', 'Fix'),
  Perf: l('性能', 'Perf'),
  Chg: l('変更', 'Chg'),
  Docs: l('ドキュメント', 'Docs'),
  CI: l('CI', 'CI'),
  Dev: l('開発', 'Dev'),
  Test: l('テスト', 'Test'),
  Examples: l('作例', 'Examples'),
  'Security fix': l('セキュリティ修正', 'Security fix'),
  'Security enhance': l('セキュリティ改善', 'Security enhance'),
}

const TYPE_BADGES: Record<string, string> = {
  Feat: 'feat',
  Add: 'feat',
  Fix: 'fix',
  Perf: 'perf',
  Chg: 'change',
  Docs: 'docs',
  CI: 'ci',
  Dev: 'dev',
  Test: 'test',
  Examples: 'examples',
  'Security fix': 'fix',
  'Security enhance': 'feat',
}

function parseChangelog(source: string): Release[] {
  const releases: Release[] = []
  let release: Release | null = null
  let category: ReleaseCategory | null = null

  for (const rawLine of source.split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line) continue

    const versionMatch = line.match(/^#\s+(v\d+(?:\.\d+)*(?:[-+][\w.]+)?)\s*$/)
    if (versionMatch) {
      release = { version: versionMatch[1], categories: [] }
      releases.push(release)
      category = null
      continue
    }

    if (!release) continue

    const categoryMatch = line.match(/^##\s+(.+)$/)
    if (categoryMatch) {
      category = { name: categoryMatch[1].trim(), items: [] }
      release.categories.push(category)
      continue
    }

    const compareMatch = line.match(/^(v[\d.]+)からの全ての変更は\[こちら\]\((https?:\/\/[^)]+)\)/)
    if (compareMatch) {
      release.compareFrom = compareMatch[1]
      release.compareUrl = compareMatch[2]
      continue
    }
    const compareFallback = line.match(/\[こちら\]\((https?:\/\/github\.com\/[^)]+\/compare\/[^)]+)\)/)
    if (compareFallback) {
      release.compareUrl = compareFallback[1]
      const fromMatch = compareFallback[1].match(/compare\/(v[\d.]+)\.\.\./)
      if (fromMatch) release.compareFrom = fromMatch[1]
      continue
    }

    const bulletMatch = line.match(/^[-*]\s+(.+)$/)
    if (bulletMatch && category) {
      const body = bulletMatch[1]
      const typedMatch = body.match(/^([A-Z][A-Za-z0-9 -]{0,24}):\s+(.+)$/)
      if (typedMatch) {
        category.items.push({ type: typedMatch[1], text: typedMatch[2] })
      } else {
        category.items.push({ text: body })
      }
      continue
    }
  }

  return releases
}

function renderCategory(name: string, lang: Lang): string {
  const label = CATEGORY_LABELS[name]
  return label ? pick(label, lang) : name
}

function renderRelease(release: Release, index: number, lang: Lang): string {
  const ja = lang === 'ja'
  const latestBadge = index === 0 ? ` <Badge type="latest" text="${ja ? '最新' : 'Latest'}" />` : ''
  const lines: string[] = [`## ${release.version}${latestBadge}`]

  for (const category of release.categories) {
    lines.push('', `### ${renderCategory(category.name, lang)}`, '')
    for (const item of category.items) {
      if (item.type) {
        const badge = TYPE_BADGES[item.type] ?? 'info'
        const typeLabel = TYPE_LABELS[item.type]
        const label = typeLabel ? pick(typeLabel, lang) : item.type
        lines.push(`- <Badge type="${badge}" text="${label}" /> ${item.text}`)
      } else {
        lines.push(`- ${item.text}`)
      }
    }
  }

  if (release.compareUrl) {
    const linkText = release.compareFrom
      ? ja
        ? `${release.compareFrom} → ${release.version} の全変更を GitHub で見る ↗`
        : `View all changes from ${release.compareFrom} to ${release.version} on GitHub ↗`
      : ja
        ? `${release.version} の変更を GitHub で見る ↗`
        : `View changes in ${release.version} on GitHub ↗`
    lines.push('', `[${linkText}](${release.compareUrl})`)
  }

  return lines.join('\n')
}

function renderPage(releases: Release[], lang: Lang): string {
  const ja = lang === 'ja'
  const latest = releases[0]?.version ?? 'v1.5.0'
  const repoUrl = 'https://github.com/ErisScript/erisscript'
  const changelogUrl = `${repoUrl}/blob/dev/CHANGELOG.md`

  const title = ja ? 'リリースノート' : 'Release notes'
  const description = ja
    ? 'ErisScript の公式リリースノート。リポジトリの CHANGELOG.md から自動生成しています。'
    : 'Official ErisScript release notes, generated automatically from CHANGELOG.md in the repository.'

  const intro = ja
    ? `リポジトリの [CHANGELOG.md](${changelogUrl}) から自動生成しています。最新バージョンは **${latest}** です。`
    : `Generated automatically from [CHANGELOG.md](${changelogUrl}) in the repository. The latest version is **${latest}**. Entry text follows the repository changelog (Japanese).`

  const body = releases.map((release, index) => renderRelease(release, index, lang)).join('\n\n')

  return `---\ntitle: ${JSON.stringify(title)}\ndescription: ${JSON.stringify(description)}\noutline: [2, 2]\n---\n\n# ${title}\n\n${intro}\n\n${body}\n`
}

const releases = parseChangelog(fs.readFileSync(CHANGELOG, 'utf8'))
if (releases.length === 0) {
  throw new Error(`No releases parsed from ${CHANGELOG}`)
}

for (const lang of ['ja', 'en'] as Lang[]) {
  const out = path.join(DOCS, lang, 'releases.md')
  fs.mkdirSync(path.dirname(out), { recursive: true })
  fs.writeFileSync(out, renderPage(releases, lang), 'utf8')
}

console.log(
  `Generated release notes for ${releases.length} versions (${releases[0].version} … ${releases[releases.length - 1].version})`,
)
