export type VersionStatus = 'current' | 'archived'

export interface SiteVersion {
  id: string
  label: string
  tag: string
  status: VersionStatus
  statusLabel: string
  released: string
  description: string
}

export const VERSIONS: SiteVersion[] = [
  {
    id: 'v1.4.x',
    label: 'v1.4.x',
    tag: 'v1.4.3',
    status: 'current',
    statusLabel: '最新',
    released: '2026-12-31',
    description:
      '最新の ErisScript ドキュメント。std:datetime / std:cli / std:log / std:trace、タプルと分割代入、Wasm Component Model（WASI Preview 2）に対応。',
  },
  {
    id: 'v1.3.x',
    label: 'v1.3.x',
    tag: 'v1.3.3',
    status: 'archived',
    statusLabel: 'アーカイブ',
    released: '2026-12-30',
    description:
      '旧公式サイトの v1.3.3 ドキュメントをアーカイブ。当時の CLI・言語仕様・標準ライブラリ 21 モジュールを収録。',
  },
]

export const LATEST_VERSION: SiteVersion = VERSIONS[0]

export function findVersion(id: string | null | undefined): SiteVersion | undefined {
  if (!id) return undefined
  return VERSIONS.find((v) => v.id === id)
}

export function versionFromPath(path: string): SiteVersion {
  const p = (path.split('#')[0] ?? '').split('?')[0].replace(/\.html$/, '')
  if (/(^|\/)docs\/v1\.3\.x(\/|$)/.test(p) || /(^|\/)v1\.3\.x(\/|$)/.test(p)) {
    return findVersion('v1.3.x') ?? LATEST_VERSION
  }
  return LATEST_VERSION
}

export function isArchivedPath(path: string): boolean {
  return versionFromPath(path).status === 'archived'
}
