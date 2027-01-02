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
    id: 'v1.5.x',
    label: 'v1.5.x',
    tag: 'v1.5.0',
    status: 'current',
    statusLabel: '最新',
    released: '2027-01-02',
    description:
      '最新の ErisScript ドキュメント。新標準ライブラリ 14 モジュール（std:compress / std:arena / std:concurrency / std:ffi / std:iter / std:math / std:simd / std:unicode / std:web / std:redis / std:mcp / std:ws / std:result / std:gc）、値構造体演算子オーバーロード、eris derive / eris dap、増分 GC ペーシング、--target js|ejs|ts|jsx に対応。',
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
