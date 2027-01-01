<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute } from 'vitepress'
import { useUiLang, pageHref } from '../composables/useSite'
import { pick, sinceAllows, itemAnchor } from '../data/api-types'
import { modulesForVersion } from '../data/api-std'
import { CORE_REFERENCE } from '../data/api-core'
import { ECOSYSTEM_APIS } from '../data/api-ecosystem'

const props = defineProps<{ version: string }>()
const { lang, isJa } = useUiLang()
const route = useRoute()
const isEn = computed(() => route.path === '/en' || route.path.startsWith('/en/'))
const base = computed(() => `${isEn.value ? '/en' : '/ja'}/docs${props.version === 'v1.3.x' ? '/v1.3.x' : ''}`)
const query = ref('')

const modules = computed(() =>
  modulesForVersion(props.version).map((mod) => {
    const items = mod.groups.flatMap((g) => g.items.filter((it) => sinceAllows(it.since, props.version)))
    return {
      id: mod.id,
      title: mod.title,
      summary: pick(mod.summary, lang.value),
      count: items.length,
      href: pageHref(`${base.value}/api/std/${mod.id}`),
    }
  }),
)

interface SearchEntry {
  scope: string
  scopeHref: string
  sig: string
  desc: string
  anchor: string
  href: string
  search: string
}

const entries = computed<SearchEntry[]>(() => {
  const out: SearchEntry[] = []
  for (const mod of modulesForVersion(props.version)) {
    const modHref = pageHref(`${base.value}/api/std/${mod.id}`)
    for (const group of mod.groups) {
      for (const item of group.items) {
        if (!sinceAllows(item.since, props.version)) continue
        const desc = pick(item.d, lang.value)
        const anchor = itemAnchor(mod.id, item.name)
        out.push({
          scope: mod.title,
          scopeHref: modHref,
          sig: item.sig,
          desc,
          anchor,
          href: `${modHref}#${anchor}`,
          search: `${mod.title} ${item.name} ${item.sig} ${desc}`.toLowerCase(),
        })
      }
    }
  }
  const coreHref = pageHref(`${base.value}/api/core`)
  for (const group of CORE_REFERENCE.groups) {
    for (const item of group.items) {
      const desc = pick(item.d, lang.value)
      const anchor = itemAnchor('core', item.name)
      out.push({
        scope: isJa.value ? '組み込みグローバル' : 'Built-ins',
        scopeHref: coreHref,
        sig: item.sig,
        desc,
        anchor,
        href: `${coreHref}#${anchor}`,
        search: `${item.name} ${item.sig} ${desc}`.toLowerCase(),
      })
    }
  }
  for (const api of ECOSYSTEM_APIS) {
    const apiHref = pageHref(`${base.value}/api/ecosystem/${api.id}`)
    for (const group of api.groups) {
      for (const item of group.items) {
        const desc = pick(item.d, lang.value)
        const anchor = itemAnchor(api.id, item.name)
        out.push({
          scope: api.title,
          scopeHref: apiHref,
          sig: item.sig,
          desc,
          anchor,
          href: `${apiHref}#${anchor}`,
          search: `${api.title} ${item.name} ${item.sig} ${desc}`.toLowerCase(),
        })
      }
    }
  }
  return out
})

const terms = computed(() =>
  query.value
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean),
)

const results = computed(() => {
  if (terms.value.length === 0) return []
  return entries.value
    .filter((e) => terms.value.every((t) => e.search.includes(t)))
    .slice(0, 120)
})

const totalCount = computed(() => entries.value.length)
</script>

<template>
  <div class="api-explorer">
    <div class="api-search-bar">
      <input
        v-model="query"
        class="api-search-input"
        type="search"
        :placeholder="isJa ? '全 API（std:*・組み込み・エコシステム）を横断検索…' : 'Search all APIs (std:*, built-ins, ecosystem)…'"
        autocomplete="off"
      />
      <span class="api-search-count">{{ totalCount }} symbols</span>
    </div>

    <div v-if="terms.length > 0" class="api-search-results">
      <h2 class="api-results-title">
        {{ isJa ? `検索結果（${results.length} 件）` : `Results (${results.length})` }}
      </h2>
      <p v-if="results.length === 0" class="api-empty">
        {{ isJa ? '一致する API がありません。' : 'No matching APIs.' }}
      </p>
      <ul v-else class="api-result-list">
        <li v-for="r in results" :key="r.href" class="api-result-item">
          <a class="api-result-link" :href="r.href">
            <span class="api-result-scope">{{ r.scope }}</span>
            <code class="api-result-sig">{{ r.sig }}</code>
          </a>
          <p class="api-result-desc">{{ r.desc }}</p>
        </li>
      </ul>
    </div>

    <template v-else>
      <div class="api-card-grid">
        <a class="api-card" :href="pageHref(`${base}/api/core`)">
          <span class="api-card-title">{{ isJa ? '組み込みグローバル' : 'Built-in globals' }}</span>
          <span class="api-card-desc">{{ pick(CORE_REFERENCE.summary, lang) }}</span>
        </a>
        <a
          v-for="api in ECOSYSTEM_APIS"
          :key="api.id"
          class="api-card"
          :href="pageHref(`${base}/api/ecosystem/${api.id}`)"
        >
          <span class="api-card-title">{{ api.title }} <em>v{{ api.version }}</em></span>
          <span class="api-card-desc">{{ pick(api.summary, lang) }}</span>
        </a>
      </div>

      <h2 class="api-section-title">std:*</h2>
      <div class="api-card-grid">
        <a v-for="mod in modules" :key="mod.id" class="api-card" :href="mod.href">
          <span class="api-card-head">
            <span class="api-card-title">{{ mod.title }}</span>
            <span class="api-card-count">{{ mod.count }}</span>
          </span>
          <span class="api-card-desc">{{ mod.summary }}</span>
        </a>
      </div>
    </template>
  </div>
</template>

<style scoped>
.api-search-bar {
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 16px 0 24px;
}

.api-search-input {
  flex: 1;
  height: 42px;
  padding: 0 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 14px;
  outline: none;
}

.api-search-input:focus {
  border-color: var(--vp-c-brand-1);
}

.api-search-count {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  color: var(--vp-c-text-2);
  white-space: nowrap;
}

.api-section-title {
  margin: 28px 0 12px;
  border-top: 0;
  font-family: var(--vp-font-family-mono);
  font-size: 15px;
  font-weight: 700;
}

.api-card-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
  gap: 12px;
}

.api-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 14px 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  text-decoration: none;
  transition: border-color 0.2s, transform 0.2s;
}

.api-card:hover {
  border-color: var(--vp-c-brand-1);
  transform: translateY(-1px);
}

.api-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.api-card-title {
  font-family: var(--vp-font-family-mono);
  font-size: 13.5px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.api-card-title em {
  font-style: normal;
  font-weight: 500;
  color: var(--vp-c-text-2);
  font-size: 11px;
}

.api-card-count {
  padding: 1px 7px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.api-card-desc {
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--vp-c-text-2);
}

.api-results-title {
  margin: 0 0 12px;
  border-top: 0;
  font-size: 15px;
}

.api-result-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.api-result-item {
  padding: 10px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
}

.api-result-link {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 8px;
  text-decoration: none;
}

.api-result-scope {
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--vp-c-brand-1);
}

.api-result-sig {
  background: transparent;
  padding: 0;
  font-size: 12.5px;
  color: var(--vp-c-text-1);
}

.api-result-desc {
  margin: 4px 0 0;
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.api-empty {
  font-size: 13px;
  color: var(--vp-c-text-2);
}
</style>
