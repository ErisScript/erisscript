export type Lang = 'ja' | 'en'

export interface L {
  ja: string
  en: string
}

export function l(ja: string, en: string): L {
  return { ja, en }
}

export interface ApiItem {
  name: string
  sig: string
  d: L
  since?: string
}

export interface ApiGroup {
  title: L | string
  items: ApiItem[]
}

export interface UsageExample {
  title: L
  intro?: L
  /** File name under `theme/data/usage/` (language inferred from extension). */
  code: string
  since?: string
  after?: L
}

export interface ApiModule {
  id: string
  title: string
  since: string
  summary: L
  notes?: L[]
  example?: string
  exampleLabel?: L
  groups: ApiGroup[]
}

export interface EcosystemApi {
  id: string
  title: string
  version: string
  repo: string
  summary: L
  install: L
  example: string
  exampleLabel: L
  notes?: L[]
  groups: ApiGroup[]
}

export function pick(value: L | string | undefined, lang: Lang): string {
  if (!value) return ''
  if (typeof value === 'string') return value
  return value[lang] ?? value.ja
}

export function versionLine(versionId: string): string {
  // "v1.4.x" -> "1.4"
  const m = versionId.match(/^v(\d+\.\d+)/)
  return m ? m[1] : '0.0'
}

export function sinceAllows(since: string | undefined, versionId: string): boolean {
  if (!since) return true
  const target = versionLine(versionId)
  const a = since.split('.').map((n) => Number(n))
  const b = target.split('.').map((n) => Number(n))
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const x = a[i] ?? 0
    const y = b[i] ?? 0
    if (x !== y) return x < y
  }
  return true
}

export function slugify(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
}

export function itemAnchor(scope: string, name: string): string {
  return `api-${slugify(`${scope}-${name}`)}`
}
