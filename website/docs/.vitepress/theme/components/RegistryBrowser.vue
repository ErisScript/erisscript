<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useUiLang } from '../composables/useSite'
import { REGISTRY_RAW_INDEX, REGISTRY_RAW_SEARCH, REGISTRY_REPO_URL } from '../data/ecosystem'

interface RegistryVersion {
  tag?: string
  tarball?: string
  sha256?: string
  eris?: string
}

interface RegistryItem {
  name: string
  description?: string
  repository?: string
  license?: string
  authors?: string[]
  keywords?: string[]
  latest?: string
  versions?: Record<string, RegistryVersion>
}

const { isJa } = useUiLang()

const items = ref<RegistryItem[]>([])
const source = ref<'loading' | 'snapshot' | 'live-search' | 'live-index' | 'offline'>('loading')
const query = ref('')
const selected = ref<RegistryItem | null>(null)
const copiedField = ref('')

const sourceLabel = computed(() => {
  switch (source.value) {
    case 'snapshot':
      return `snapshot · ${items.value.length} pkg`
    case 'live-search':
      return 'live · eris-registry'
    case 'live-index':
      return 'live · index.json'
    case 'offline':
      return 'offline snapshot'
    default:
      return 'index: loading…'
  }
})

function scoreMatch(pkg: RegistryItem, q: string): number {
  if (!q) return 1
  const hayName = (pkg.name || '').toLowerCase()
  const hayDesc = (pkg.description || '').toLowerCase()
  const hayKw = (pkg.keywords || []).join(' ').toLowerCase()
  let score = 0
  for (const term of q.split(/\s+/).filter(Boolean)) {
    if (hayName === term) score += 100
    else if (hayName.startsWith(term)) score += 60
    else if (hayName.includes(term)) score += 40
    else if (hayKw.includes(term)) score += 25
    else if (hayDesc.includes(term)) score += 15
    else {
      let ti = 0
      for (let i = 0; i < hayName.length && ti < term.length; i++) {
        if (hayName[i] === term[ti]) ti++
      }
      if (ti === term.length) score += 5
      else return 0
    }
  }
  return score
}

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase()
  return items.value
    .map((pkg) => ({ pkg, score: scoreMatch(pkg, q) }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score || a.pkg.name.localeCompare(b.pkg.name))
    .map((x) => x.pkg)
})

const selectedVersions = computed(() => {
  if (!selected.value?.versions) return []
  return Object.entries(selected.value.versions).sort((a, b) => b[0].localeCompare(a[0]))
})

async function loadRegistry() {
  try {
    const localRes = await fetch('/data/registry-search.json')
    if (localRes.ok) {
      const localData = await localRes.json()
      items.value = localData.items || []
      source.value = 'snapshot'
    }
  } catch {
    // ignore
  }

  try {
    const res = await fetch(REGISTRY_RAW_SEARCH, { cache: 'no-store' })
    if (res.ok) {
      const data = await res.json()
      items.value = data.items || []
      source.value = 'live-search'
      return
    }
  } catch {
    // ignore
  }

  try {
    const res2 = await fetch(REGISTRY_RAW_INDEX, { cache: 'no-store' })
    if (res2.ok) {
      const data2 = await res2.json()
      items.value = data2.packages || []
      source.value = 'live-index'
      return
    }
  } catch {
    // ignore
  }

  if (source.value === 'loading') {
    source.value = 'offline'
  }
}

async function copy(text: string, field: string) {
  try {
    await navigator.clipboard.writeText(text)
    copiedField.value = field
    setTimeout(() => {
      if (copiedField.value === field) copiedField.value = ''
    }, 1400)
  } catch {
    // clipboard unavailable
  }
}

function closeModal() {
  selected.value = null
}

function onKey(event: KeyboardEvent) {
  if (event.key === 'Escape') closeModal()
}

onMounted(() => {
  window.addEventListener('keydown', onKey)
  loadRegistry()
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey)
})
</script>

<template>
  <div class="registry">
    <div class="registry-controls">
      <div class="registry-search-wrap">
        <input
          v-model="query"
          class="registry-input"
          type="search"
          :placeholder="isJa ? 'パッケージ名・説明・キーワードで検索…' : 'Search packages by name, description, or keyword…'"
          autocomplete="off"
        />
        <span class="registry-count">
          {{ filtered.length }} package{{ filtered.length === 1 ? '' : 's' }}
        </span>
      </div>
      <span class="registry-source">{{ sourceLabel }}</span>
      <a class="registry-btn registry-btn-primary" :href="`${REGISTRY_REPO_URL}/blob/main/CONTRIBUTING.md`" target="_blank" rel="noreferrer">
        {{ isJa ? 'パッケージを公開' : 'Publish a package' }}
      </a>
    </div>

    <div v-if="filtered.length > 0" class="registry-grid">
      <article
        v-for="pkg in filtered"
        :key="pkg.name"
        class="pkg-card"
        role="button"
        tabindex="0"
        @click="selected = pkg"
        @keydown.enter="selected = pkg"
      >
        <div class="pkg-card-top">
          <span class="pkg-title">{{ pkg.name }}</span>
          <span class="pkg-badge">v{{ pkg.latest }}</span>
        </div>
        <p class="pkg-desc">{{ pkg.description }}</p>
        <div class="pkg-tags">
          <span v-for="k in (pkg.keywords || []).slice(0, 4)" :key="k" class="pkg-tag">{{ k }}</span>
        </div>
        <div class="pkg-foot">
          <span>{{ pkg.license || '' }}</span>
          <code>eris install {{ pkg.name }}</code>
        </div>
      </article>
    </div>

    <div v-else-if="source !== 'loading'" class="registry-empty">
      <h2>{{ isJa ? '該当するパッケージがまだありません' : 'No matching packages yet' }}</h2>
      <p>
        {{ isJa ? ' ' : ' ' }}
        <a :href="REGISTRY_REPO_URL" target="_blank" rel="noreferrer">ErisScript/eris-registry</a>
        {{ isJa
          ? ' へ Pull Request を送ることでパッケージを公開できます。'
          : ' accepts package submissions via Pull Request.' }}
      </p>
      <pre><code>packages/&lt;first-char&gt;/&lt;name&gt;.json</code></pre>
      <a class="registry-btn" :href="`${REGISTRY_REPO_URL}/blob/main/CONTRIBUTING.md`" target="_blank" rel="noreferrer">
        {{ isJa ? '公開ガイド（CONTRIBUTING.md）' : 'Publishing guide (CONTRIBUTING.md)' }}
      </a>
    </div>

    <div v-if="selected" class="registry-modal-backdrop" role="dialog" aria-modal="true" @click.self="closeModal">
      <div class="registry-modal">
        <div class="registry-modal-head">
          <div>
            <h2>{{ selected.name }}</h2>
            <span class="pkg-badge">v{{ selected.latest }}</span>
          </div>
          <button class="registry-modal-close" type="button" aria-label="Close" @click="closeModal">×</button>
        </div>
        <p class="registry-modal-desc">{{ selected.description }}</p>
        <div class="registry-install">
          <code>eris install {{ selected.name }}</code>
          <button class="registry-btn registry-btn-primary registry-btn-sm" type="button" @click="copy(`eris install ${selected.name}`, 'install')">
            {{ copiedField === 'install' ? (isJa ? 'コピー済み' : 'Copied') : isJa ? 'コピー' : 'Copy' }}
          </button>
        </div>
        <p class="registry-modal-meta">
          License: <strong>{{ selected.license || '-' }}</strong> ·
          Authors: {{ (selected.authors || []).join(', ') || '-' }} ·
          <a :href="selected.repository || 'https://github.com/ErisScript'" target="_blank" rel="noreferrer">GitHub Repository ↗</a>
        </p>
        <div class="pkg-tags">
          <span v-for="k in selected.keywords || []" :key="k" class="pkg-tag">{{ k }}</span>
        </div>
        <h3>{{ isJa ? 'バージョン' : 'Versions' }}</h3>
        <div class="registry-versions">
          <div v-for="[ver, info] in selectedVersions" :key="ver" class="registry-version-row">
            <code>{{ ver }}</code>
            <span>{{ info.tag || '' }} · eris {{ info.eris || '' }}</span>
          </div>
          <div v-if="selectedVersions.length === 0" class="registry-version-row">
            <code>{{ selected.latest }}</code><span>latest</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.registry-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  margin-bottom: 20px;
}

.registry-search-wrap {
  position: relative;
  flex: 1;
  min-width: 240px;
}

.registry-input {
  width: 100%;
  height: 40px;
  padding: 0 110px 0 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 13px;
  outline: none;
}

.registry-input:focus {
  border-color: var(--vp-c-brand-1);
}

.registry-count {
  position: absolute;
  right: 12px;
  top: 50%;
  transform: translateY(-50%);
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.registry-source {
  padding: 4px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.registry-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 8px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 9px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 13px;
  font-weight: 600;
  text-decoration: none;
  cursor: pointer;
}

.registry-btn:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.registry-btn-primary {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-1);
  color: #fff;
}

.registry-btn-primary:hover {
  background: var(--vp-c-brand-2);
  color: #fff;
}

.registry-btn-sm {
  padding: 4px 10px;
  font-size: 12px;
}

.registry-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
  gap: 14px;
}

.pkg-card {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  cursor: pointer;
  transition: border-color 0.2s, transform 0.2s;
}

.pkg-card:hover {
  border-color: var(--vp-c-brand-1);
  transform: translateY(-1px);
}

.pkg-card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.pkg-title {
  font-family: var(--vp-font-family-mono);
  font-size: 14px;
  font-weight: 700;
}

.pkg-badge {
  padding: 1px 8px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.pkg-desc {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

.pkg-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.pkg-tag {
  padding: 1px 8px;
  border-radius: 999px;
  background: var(--vp-c-bg-alt);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.pkg-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-top: auto;
  padding-top: 8px;
  border-top: 1px solid var(--vp-c-divider);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.pkg-foot code {
  background: transparent;
  padding: 0;
  font-size: 11px;
  color: var(--vp-c-text-1);
}

.registry-empty {
  padding: 28px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  text-align: center;
}

.registry-empty h2 {
  margin: 0 0 8px;
  border-top: 0;
  font-size: 16px;
}

.registry-empty p {
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.registry-empty a {
  color: var(--vp-c-brand-1);
}

.registry-empty pre {
  display: inline-block;
  padding: 8px 14px;
  border-radius: 8px;
  background: var(--vp-c-bg-alt);
  font-size: 12px;
}

.registry-modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 90;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(0, 0, 0, 0.6);
}

.registry-modal {
  width: min(560px, 100%);
  max-height: 85vh;
  overflow-y: auto;
  padding: 22px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 14px;
  background: var(--vp-c-bg);
  box-shadow: 0 24px 60px -12px rgba(0, 0, 0, 0.5);
}

.registry-modal-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}

.registry-modal-head h2 {
  display: inline-block;
  margin: 0 8px 0 0;
  border-top: 0;
  font-family: var(--vp-font-family-mono);
  font-size: 18px;
}

.registry-modal-close {
  width: 30px;
  height: 30px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 8px;
  background: transparent;
  color: var(--vp-c-text-1);
  font-size: 18px;
  cursor: pointer;
}

.registry-modal-desc {
  margin: 12px 0;
  font-size: 13.5px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
}

.registry-install {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
}

.registry-install code {
  background: transparent;
  padding: 0;
  font-size: 12.5px;
}

.registry-modal-meta {
  margin: 12px 0;
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.registry-modal-meta a {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}

.registry-modal h3 {
  margin: 18px 0 8px;
  border-top: 0;
  font-size: 13px;
}

.registry-versions {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.registry-version-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 7px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 8px;
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.registry-version-row code {
  background: transparent;
  padding: 0;
  color: var(--vp-c-text-1);
}
</style>
