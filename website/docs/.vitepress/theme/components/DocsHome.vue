<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vitepress'
import { useUiLang, pageHref, docsBaseFor, langFromPath } from '../composables/useSite'
import { pick } from '../data/api-types'
import { VERSIONS, findVersion, LATEST_VERSION } from '../data/versions'
import { modulesForVersion } from '../data/api-std'

const props = defineProps<{ version: string }>()

const { lang, isJa } = useUiLang()
const route = useRoute()
const isEn = computed(() => langFromPath(route.path) === 'en')
const prefix = computed(() => docsBaseFor(props.version, isEn.value ? '/en' : '/ja'))
const version = computed(() => findVersion(props.version) ?? LATEST_VERSION)

const cards = computed(() => {
  const base = prefix.value
  return [
    {
      title: isJa.value ? 'ガイド' : 'Guide',
      body: isJa.value
        ? 'インストール、CLI、言語仕様・JSX、パッケージ、C / Wasm 相互運用。'
        : 'Installation, CLI, language & JSX, packages, and C / Wasm interop.',
      href: pageHref(`${base}/guide/getting-started`),
    },
    {
      title: isJa.value ? 'API リファレンス' : 'API Reference',
      body: isJa.value
        ? 'std:* 標準ライブラリ、組み込みグローバル、エコシステムライブラリを横断検索。'
        : 'Cross-search the std:* library, built-in globals, and ecosystem library APIs.',
      href: pageHref(`${base}/api/`),
    },
    {
      title: isJa.value ? '作例' : 'Examples',
      body: isJa.value
        ? 'std:ui + eris-wgpu の描画キャプチャ、HTTP、async、Wasm 連携のサンプル。'
        : 'std:ui + eris-wgpu captures, HTTP, async, and Wasm samples.',
      href: pageHref(`${base}/examples`),
    },
    {
      title: isJa.value ? 'ベンチマーク' : 'Benchmarks',
      body: isJa.value
        ? 'Linux x64 マイクロベンチマークと技術検証メモ。'
        : 'Linux x64 microbenchmarks and technical audit notes.',
      href: pageHref(`${base}/benchmarks`),
    },
    {
      title: isJa.value ? 'レジストリ' : 'Registry',
      body: isJa.value
        ? '公式パッケージレジストリを検索して eris install で導入。'
        : 'Search the official package registry and install with eris install.',
      href: pageHref(`${base}/registry`),
    },
    {
      title: isJa.value ? 'リリースノート' : 'Release notes',
      body: isJa.value
        ? 'CHANGELOG.md から自動生成した全バージョンの変更履歴。'
        : 'All versions, generated automatically from CHANGELOG.md.',
      href: pageHref(`${isEn.value ? '/en' : '/ja'}/releases`),
    },
  ]
})

const modules = computed(() =>
  modulesForVersion(props.version).map((m) => ({
    title: m.title,
    summary: pick(m.summary, lang.value),
    href: pageHref(`${prefix.value}/api/std/${m.id}`),
  })),
)

const otherVersions = computed(() =>
  VERSIONS.filter((v) => v.id !== props.version).map((v) => ({
    id: v.id,
    label: isJa.value ? `${v.label}（${v.statusLabel}）` : `${v.label} (${v.status === 'current' ? 'latest' : 'archived'})`,
    href: pageHref(`${docsBaseFor(v.id, isEn.value ? '/en' : '/ja')}/`),
  })),
)
</script>

<template>
  <div class="docs-home">
    <p class="docs-home-lead">
      {{ isJa
        ? `${version.label}（${version.tag}）のドキュメントです。ガイド、CLI、言語仕様、標準ライブラリ API リファレンスを収録しています。`
        : `Documentation for ${version.label} (${version.tag}): guides, CLI, language reference, and the standard library API reference.` }}
    </p>

    <div class="docs-home-grid">
      <a v-for="card in cards" :key="card.title" class="docs-home-card" :href="card.href">
        <span class="docs-home-card-title">{{ card.title }}</span>
        <span class="docs-home-card-body">{{ card.body }}</span>
      </a>
    </div>

    <h2>{{ isJa ? '標準ライブラリ (std:*)' : 'Standard library (std:*)' }}</h2>
    <div class="docs-home-modules">
      <a v-for="mod in modules" :key="mod.title" class="docs-home-module" :href="mod.href">
        <span class="docs-home-module-title">{{ mod.title }}</span>
        <span class="docs-home-module-body">{{ mod.summary }}</span>
      </a>
    </div>

    <h2>{{ isJa ? '他のバージョンのドキュメント' : 'Other documentation versions' }}</h2>
    <ul class="docs-home-versions">
      <li v-for="v in otherVersions" :key="v.id">
        <a :href="v.href">{{ v.label }}</a>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.docs-home-lead {
  font-size: 15px;
  line-height: 1.8;
}

.docs-home-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(230px, 1fr));
  gap: 12px;
  margin: 20px 0 8px;
}

.docs-home-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  text-decoration: none;
  transition: border-color 0.2s, transform 0.2s;
}

.docs-home-card:hover {
  border-color: var(--vp-c-brand-1);
  transform: translateY(-1px);
}

.docs-home-card-title {
  font-size: 14px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.docs-home-card-body {
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

.docs-home-modules {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 8px;
  margin-bottom: 8px;
}

.docs-home-module {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 10px 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 9px;
  background: var(--vp-c-bg-soft);
  text-decoration: none;
}

.docs-home-module:hover {
  border-color: var(--vp-c-brand-1);
}

.docs-home-module-title {
  font-family: var(--vp-font-family-mono);
  font-size: 12.5px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.docs-home-module-body {
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--vp-c-text-2);
}

.docs-home-versions a {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}
</style>
