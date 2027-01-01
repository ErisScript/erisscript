<script setup lang="ts">
import { computed, watchEffect } from 'vue'
import { useSite, pageHref, normalizeRoutePath, langFromPath } from '../composables/useSite'
import { rememberLanguage } from '../composables/redirect'

const props = defineProps<{ screenMenu?: boolean }>()
const { isJa, route, localePrefix, docsBase } = useSite()

const links = computed(() => [
  { text: isJa.value ? 'ホーム' : 'Home', path: `${localePrefix.value}/`, match: localePrefix.value, exact: true },
  { text: isJa.value ? 'ガイド' : 'Guide', path: `${docsBase.value}/guide/getting-started`, match: `${docsBase.value}/guide` },
  { text: 'API', path: `${docsBase.value}/api/`, match: `${docsBase.value}/api` },
  { text: isJa.value ? '作例' : 'Examples', path: `${docsBase.value}/examples`, match: `${docsBase.value}/examples` },
  { text: isJa.value ? 'ベンチマーク' : 'Benchmarks', path: `${docsBase.value}/benchmarks`, match: `${docsBase.value}/benchmarks` },
  { text: isJa.value ? 'レジストリ' : 'Registry', path: `${docsBase.value}/registry`, match: `${docsBase.value}/registry` },
  { text: isJa.value ? 'リリースノート' : 'Release notes', path: `${localePrefix.value}/releases`, match: `${localePrefix.value}/releases` },
])

const activeMatch = computed(() => normalizeRoutePath(route.path))

function isActive(item: { match: string; exact?: boolean }): boolean {
  const p = activeMatch.value
  if (item.exact) return p === item.match
  return p === item.match || p.startsWith(`${item.match}/`)
}

watchEffect(() => {
  if (typeof window === 'undefined') return
  const p = normalizeRoutePath(route.path)
  if (/^\/(ja|en)(\/|$)/.test(p)) {
    rememberLanguage(langFromPath(route.path))
  }
})
</script>

<template>
  <nav class="version-nav" :class="{ 'version-nav--screen': screenMenu }" aria-label="Site navigation">
    <a
      v-for="item in links"
      :key="item.path"
      class="version-nav-link"
      :class="{ active: isActive(item) }"
      :href="pageHref(item.path)"
    >
      {{ item.text }}
    </a>
  </nav>
</template>

<style scoped>
.version-nav {
  display: flex;
  align-items: center;
}

.version-nav-link {
  display: block;
  padding: 0 12px;
  line-height: var(--vp-nav-height);
  font-size: 14px;
  font-weight: 500;
  color: var(--vp-c-text-1);
  text-decoration: none;
  white-space: nowrap;
  transition: color 0.25s;
}

.version-nav-link:hover,
.version-nav-link.active {
  color: var(--vp-c-brand-1);
}

.version-nav--screen {
  flex-direction: column;
  align-items: flex-start;
  padding: 4px 0;
}

.version-nav--screen .version-nav-link {
  width: 100%;
  padding: 4px 0;
  line-height: 32px;
  font-size: 16px;
  font-weight: 600;
}

@media (max-width: 767px) {
  .version-nav:not(.version-nav--screen) {
    display: none;
  }
}
</style>
