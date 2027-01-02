export function detectPreferredLanguage(): 'ja' | 'en' {
  try {
    if (localStorage.getItem('eris_lang') === 'en') return 'en'
  } catch {
    // storage unavailable
  }
  return 'ja'
}

export function rememberLanguage(lang: 'ja' | 'en'): void {
  try {
    localStorage.setItem('eris_lang', lang)
  } catch {
    // storage unavailable
  }
}

export function languageRedirectTarget(pathname: string, lang: 'ja' | 'en'): string | null {
  let p = pathname || '/'
  if (/^\/(ja|en)(\/|$)/.test(p)) return null
  if (p === '/') return `/${lang}/`
  if (p === '/v1.5.x' || p.startsWith('/v1.5.x/')) {
    p = '/docs' + (p.slice('/v1.5.x'.length) || '/')
  } else if (p === '/v1.4.x' || p.startsWith('/v1.4.x/')) {
    p = '/docs' + (p.slice('/v1.4.x'.length) || '/')
  } else if (p === '/v1.3.x' || p.startsWith('/v1.3.x/')) {
    p = '/docs/v1.3.x' + (p.slice('/v1.3.x'.length) || '/')
  }
  // Do not redirect asset-like paths (except .html routes).
  if (/\.[a-z0-9]+$/i.test(p) && !/\.html$/i.test(p)) return null
  return `/${lang}${p.startsWith('/') ? p : `/${p}`}`
}
