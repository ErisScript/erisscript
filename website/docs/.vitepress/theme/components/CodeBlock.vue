<script setup lang="ts">
import { computed, ref } from 'vue'
import { useUiLang } from '../composables/useSite'

const props = defineProps<{
  code: string
  html?: string
  lang?: string
  filename?: string
  copyable?: boolean
}>()

const { isJa } = useUiLang()
const copied = ref(false)

const copyLabel = computed(() => {
  if (copied.value) return isJa.value ? 'コピー済み' : 'Copied'
  return isJa.value ? 'コピー' : 'Copy'
})

async function copy() {
  try {
    await navigator.clipboard.writeText(props.code)
    copied.value = true
    setTimeout(() => {
      copied.value = false
    }, 1400)
  } catch {
    // clipboard unavailable
  }
}
</script>

<template>
  <div class="code-card">
    <div v-if="filename || copyable !== false" class="code-card-head">
      <span class="code-card-filename">{{ filename || lang || 'text' }}</span>
      <button v-if="copyable !== false" class="code-card-copy" type="button" @click="copy">
        {{ copyLabel }}
      </button>
    </div>
    <div
      v-if="html"
      class="code-card-pre code-pre"
      :data-lang="lang || 'text'"
      v-html="html"
    />
    <pre v-else class="code-card-pre" :data-lang="lang || 'text'"><code>{{ code }}</code></pre>
  </div>
</template>

<style scoped>
.code-card {
  overflow: hidden;
  margin: 16px 0;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.code-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-alt);
}

.code-card-filename {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.code-card-copy {
  padding: 3px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 7px;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition: color 0.2s, border-color 0.2s;
}

.code-card-copy:hover {
  color: var(--vp-c-brand-1);
  border-color: var(--vp-c-brand-1);
}

.code-card-pre {
  margin: 0;
  padding: 16px;
  overflow-x: auto;
  font-family: var(--vp-font-family-mono);
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-1);
  tab-size: 2;
}

.code-card-pre code {
  font-family: inherit;
}
</style>
