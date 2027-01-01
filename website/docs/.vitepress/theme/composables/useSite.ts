import { computed } from 'vue'
import { useData, useRoute } from 'vitepress'
import { LATEST_VERSION, VERSIONS, findVersion, versionFromPath } from '../data/versions'
import type { Lang } from '../data/api-types'

export function useUiLang() {
  const { lang: siteLang } = useData()
  const lang = computed<Lang>(() => ((siteLang.value || 'ja').toLowerCase().startsWith('ja') ? 'ja' : 'en'))
  const isJa = computed(() => lang.value === 'ja')
  return { lang, isJa }
}

export function normalizeRoutePath(p: string): string {
  let x = (p.split('#')[0] ?? '').split('?')[0]
  x = x.replace(/\.html$/, '')
  if (x.endsWith('/index')) x = x.slice(0, -'index'.length)
  x = x.replace(/\/+$/, '')
  return x || '/'
}

export function pageHref(path: string): string {
  const clean = path.replace(/\.html$/, '')
  if (clean === '/' || clean.endsWith('/')) return clean
  return `${clean}.html`
}

export function hasRoute(path: string): boolean {
  const target = normalizeRoutePath(path)
  const routes = typeof __VERSION_ROUTES__ !== 'undefined' ? __VERSION_ROUTES__ : []
  return routes.includes(target)
}

export function langFromPath(path: string): 'ja' | 'en' {
  const p = normalizeRoutePath(path)
  return p === '/en' || p.startsWith('/en/') ? 'en' : 'ja'
}

export function isDocsPath(path: string): boolean {
  const p = normalizeRoutePath(path)
  return /^\/(ja|en)\/docs(\/|$)/.test(p)
}

export function isArchivePath(path: string): boolean {
  const p = normalizeRoutePath(path)
  return /^\/(ja|en)\/docs\/v1\.3\.x(\/|$)/.test(p)
}

export function docsBaseFor(versionId: string, localePrefix: string): string {
  return `${localePrefix}/docs${versionId === 'v1.3.x' ? '/v1.3.x' : ''}`
}

export function useSite() {
  const { lang, isJa } = useUiLang()
  const route = useRoute()
  const langCode = computed(() => langFromPath(route.path))
  const isEn = computed(() => langCode.value === 'en')
  const localePrefix = computed(() => (isEn.value ? '/en' : '/ja'))
  const version = computed(() => versionFromPath(route.path))
  const docsBase = computed(() => docsBaseFor(version.value.id, localePrefix.value))
  const isDocs = computed(() => isDocsPath(route.path))
  return { lang, isJa, route, isEn, localePrefix, version, docsBase, isDocs }
}

export function versionPath(versionId: string, rest: string, localePrefix: string): string {
  const normalizedRest = rest === '/' || rest === '' ? '/' : rest.startsWith('/') ? rest : `/${rest}`
  return `${docsBaseFor(versionId, localePrefix)}${normalizedRest}`
}

export function switchVersionPath(currentPath: string, targetVersionId: string): string {
  const norm = normalizeRoutePath(currentPath)
  const lang = langFromPath(norm)
  const locale = `/${lang}`
  const docsMatch = norm.match(/^\/(?:ja|en)\/docs(?:\/v1\.3\.x)?(\/.*)?$/)
  if (!docsMatch) {
    return `${docsBaseFor(targetVersionId, locale)}/`
  }
  const rest = docsMatch[1] || '/'
  const candidate = versionPath(targetVersionId, rest, locale)
  if (hasRoute(candidate)) return candidate
  return `${docsBaseFor(targetVersionId, locale)}/`
}

export function switchLocalePath(currentPath: string): string {
  const norm = normalizeRoutePath(currentPath)
  const isEn = norm === '/en' || norm.startsWith('/en/')
  let candidate: string
  if (isEn) {
    candidate = norm === '/en' ? '/' : norm.slice(3)
    if (candidate === '') candidate = '/'
  } else if (norm === '/ja') {
    candidate = '/en/'
  } else if (norm.startsWith('/ja/')) {
    candidate = `/en${norm.slice(3)}`
  } else if (norm === '/') {
    candidate = '/en/'
  } else {
    candidate = `/en${norm}`
  }
  if (hasRoute(candidate)) return candidate
  const targetEn = candidate === '/en' || candidate.startsWith('/en/')
  return targetEn ? '/en/' : '/ja/'
}

export { VERSIONS, LATEST_VERSION, findVersion }
