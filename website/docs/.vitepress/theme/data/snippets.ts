import hello from './snippets/hello.ers?raw'
import cli from './snippets/cli.txt?raw'
import wasmBuild from './snippets/wasm-build.txt?raw'
import wasmBuildV13 from './snippets/wasm-build-v13.txt?raw'
import jsxDashboard from './snippets/jsx-dashboard.txt?raw'
import chainDashboard from './snippets/chain-dashboard.txt?raw'
import wgpuBuildV14 from './snippets/wgpu-build-v14.txt?raw'
import wgpuBuildV13 from './snippets/wgpu-build-v13.txt?raw'
import http from './snippets/http.txt?raw'
import sync from './snippets/sync.txt?raw'
import wasmInstance from './snippets/wasm-instance.txt?raw'
import wgpui from './snippets/wgpui.txt?raw'
import tuple from './snippets/tuple.ers?raw'
import datetime from './snippets/datetime.ers?raw'
import cliLib from './snippets/cli-lib.ers?raw'
import logTrace from './snippets/log-trace.ers?raw'
import wasmComponent from './snippets/wasm-component.txt?raw'
import libc from './snippets/libc.ers?raw'
import jsxLang from './snippets/jsx-lang.ers?raw'
import publishJson from './snippets/publish-json.txt?raw'
import wgpuMin from './snippets/wgpu-min.ers?raw'
import eriten from './snippets/eriten.ers?raw'
import wasmBrowser from './snippets/wasm-browser.ers?raw'
import highlighted from './snippets-highlighted.json'
import { SNIPPET_LANGS } from './snippet-langs.ts'

export interface Snippet {
  code: string
  lang: string
}

export const SNIPPETS: Record<string, Snippet> = {
  hello: { code: hello, lang: SNIPPET_LANGS.hello },
  cli: { code: cli, lang: SNIPPET_LANGS.cli },
  'wasm-build': { code: wasmBuild, lang: SNIPPET_LANGS['wasm-build'] },
  'wasm-build-v13': { code: wasmBuildV13, lang: SNIPPET_LANGS['wasm-build-v13'] },
  'jsx-dashboard': { code: jsxDashboard, lang: SNIPPET_LANGS['jsx-dashboard'] },
  'chain-dashboard': { code: chainDashboard, lang: SNIPPET_LANGS['chain-dashboard'] },
  'wgpu-build-v14': { code: wgpuBuildV14, lang: SNIPPET_LANGS['wgpu-build-v14'] },
  'wgpu-build-v13': { code: wgpuBuildV13, lang: SNIPPET_LANGS['wgpu-build-v13'] },
  http: { code: http, lang: SNIPPET_LANGS.http },
  sync: { code: sync, lang: SNIPPET_LANGS.sync },
  'wasm-instance': { code: wasmInstance, lang: SNIPPET_LANGS['wasm-instance'] },
  wgpui: { code: wgpui, lang: SNIPPET_LANGS.wgpui },
  tuple: { code: tuple, lang: SNIPPET_LANGS.tuple },
  datetime: { code: datetime, lang: SNIPPET_LANGS.datetime },
  'cli-lib': { code: cliLib, lang: SNIPPET_LANGS['cli-lib'] },
  'log-trace': { code: logTrace, lang: SNIPPET_LANGS['log-trace'] },
  'wasm-component': { code: wasmComponent, lang: SNIPPET_LANGS['wasm-component'] },
  libc: { code: libc, lang: SNIPPET_LANGS.libc },
  'jsx-lang': { code: jsxLang, lang: SNIPPET_LANGS['jsx-lang'] },
  'publish-json': { code: publishJson, lang: SNIPPET_LANGS['publish-json'] },
  'wgpu-min': { code: wgpuMin, lang: SNIPPET_LANGS['wgpu-min'] },
  eriten: { code: eriten, lang: SNIPPET_LANGS.eriten },
  'wasm-browser': { code: wasmBrowser, lang: SNIPPET_LANGS['wasm-browser'] },
}

function normalizeKey(key: string): string {
  const dot = key.lastIndexOf('.')
  return dot > 0 ? key.slice(0, dot) : key
}

export function snippetText(key: string, versionTag = ''): string {
  const s = SNIPPETS[key] ?? SNIPPETS[normalizeKey(key)]
  if (!s) return ''
  return versionTag ? s.code.replaceAll('{{VERSION}}', versionTag) : s.code
}

const HIGHLIGHTED = highlighted as Record<string, string>

export function snippetHtml(key: string, versionTag = ''): string {
  const html = HIGHLIGHTED[key] ?? HIGHLIGHTED[normalizeKey(key)] ?? ''
  return versionTag ? html.replaceAll('{{VERSION}}', versionTag) : html
}
