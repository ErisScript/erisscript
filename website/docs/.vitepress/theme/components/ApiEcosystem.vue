<script setup lang="ts">
import { computed } from 'vue'
import { useUiLang } from '../composables/useSite'
import { pick } from '../data/api-types'
import { findEcosystemApi } from '../data/api-ecosystem'
import { snippetHtml, snippetText } from '../data/snippets'
import ApiGroups from './ApiGroups.vue'
import CodeBlock from './CodeBlock.vue'

const props = defineProps<{ id: string }>()
const { lang, isJa } = useUiLang()

const api = computed(() => findEcosystemApi(props.id))
const summary = computed(() => (api.value ? pick(api.value.summary, lang.value) : ''))
const install = computed(() => (api.value ? pick(api.value.install, lang.value) : ''))
const example = computed(() => (api.value ? snippetText(api.value.example) : ''))
const exampleHtml = computed(() => (api.value ? snippetHtml(api.value.example) : ''))
const exampleLabel = computed(() => (api.value ? pick(api.value.exampleLabel, lang.value) : ''))
const notes = computed(() => (api.value?.notes ?? []).map((n) => pick(n, lang.value)))
</script>

<template>
  <div v-if="api" class="api-ecosystem">
    <p class="api-eco-meta">
      <span class="api-eco-badge">v{{ api.version }}</span>
      <a class="api-eco-link" :href="api.repo" target="_blank" rel="noreferrer">GitHub ↗</a>
    </p>
    <p class="api-summary">{{ summary }}</p>
    <div v-if="notes.length" class="api-notes">
      <p v-for="note in notes" :key="note">{{ note }}</p>
    </div>
    <h3>{{ isJa ? 'インストール' : 'Install' }}</h3>
    <CodeBlock :code="install" filename="eris.toml / shell" />
    <ApiGroups :groups="api.groups" :scope="api.id" />
    <h3>{{ exampleLabel }}</h3>
    <CodeBlock :code="example" :html="exampleHtml" filename="example.ers" />
  </div>
</template>

<style scoped>
.api-eco-meta {
  display: flex;
  align-items: center;
  gap: 10px;
  margin: 0 0 8px;
}

.api-eco-badge {
  padding: 2px 9px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.api-eco-link {
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-brand-1);
  text-decoration: none;
}

.api-summary {
  font-size: 15px;
  line-height: 1.75;
}

.api-notes {
  margin: 12px 0;
  padding: 12px 14px;
  border: 1px solid var(--vp-c-divider);
  border-left: 3px solid var(--vp-c-brand-1);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
}

.api-notes p {
  margin: 0;
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.api-notes p + p {
  margin-top: 8px;
}
</style>
