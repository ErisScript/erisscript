// Pre-highlights the snippet files in theme/data/snippets with Shiki using the
// ErisScript grammar, producing theme/data/snippets-highlighted.json.
// Run from website/: pnpm gen:highlight
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { createHighlighter } from 'shiki'
import { eriscriptGrammar, eriscriptJsxGrammar } from '../docs/.vitepress/shiki/eriscript.ts'
import { SNIPPET_LANGS } from '../docs/.vitepress/theme/data/snippet-langs.ts'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const SNIPPETS_DIR = path.resolve(__dirname, '../docs/.vitepress/theme/data/snippets')
const OUT = path.resolve(__dirname, '../docs/.vitepress/theme/data/snippets-highlighted.json')

const highlighter = await createHighlighter({
  themes: ['github-light', 'github-dark'],
  langs: ['typescript', 'tsx', 'bash', 'json', 'toml', 'c', eriscriptGrammar, eriscriptJsxGrammar],
})

const files = fs.readdirSync(SNIPPETS_DIR)
const byKey = new Map(files.map((file) => [path.parse(file).name, file]))

const out: Record<string, string> = {}
for (const [key, lang] of Object.entries(SNIPPET_LANGS)) {
  const file = byKey.get(key)
  if (!file) {
    throw new Error(`snippet file not found for key '${key}' in ${SNIPPETS_DIR}`)
  }
  const code = fs.readFileSync(path.join(SNIPPETS_DIR, file), 'utf8').trimEnd()
  out[key] = await highlighter.codeToHtml(code, {
    lang,
    themes: { light: 'github-light', dark: 'github-dark' },
    defaultColor: false,
  })
}

fs.writeFileSync(OUT, `${JSON.stringify(out, null, 2)}\n`, 'utf8')
console.log(`Highlighted ${Object.keys(out).length} snippets -> ${path.relative(process.cwd(), OUT)}`)
