<script setup lang="ts">
import { computed, ref } from 'vue'
import { useUiLang } from '../composables/useSite'

export interface CodeTab {
  label: string
  code: string
  html?: string
  filename?: string
}

const props = defineProps<{
  tabs: CodeTab[]
}>()

const { isJa } = useUiLang()
const activeIndex = ref(0)
const copied = ref(false)

const active = computed(() => props.tabs[activeIndex.value] ?? props.tabs[0])
const copyLabel = computed(() => {
  if (copied.value) return isJa.value ? 'コピー済み' : 'Copied'
  return isJa.value ? 'コピー' : 'Copy'
})

function select(index: number) {
  activeIndex.value = index
  copied.value = false
}

async function copy() {
  if (!active.value) return
  try {
    await navigator.clipboard.writeText(active.value.code)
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
  <div class="code-tabs">
    <div class="code-tabs-head">
      <div class="code-tabs-list" role="tablist">
        <button
          v-for="(tab, i) in tabs"
          :key="tab.label"
          class="code-tabs-trigger"
          :class="{ active: i === activeIndex }"
          type="button"
          role="tab"
          :aria-selected="i === activeIndex"
          @click="select(i)"
        >
          {{ tab.label }}
        </button>
      </div>
      <button class="code-tabs-copy" type="button" @click="copy">{{ copyLabel }}</button>
    </div>
    <div
      v-if="active && active.html"
      class="code-tabs-pre code-pre"
      v-html="active.html"
    />
    <pre v-else-if="active" class="code-tabs-pre"><code>{{ active.code }}</code></pre>
  </div>
</template>

<style scoped>
.code-tabs {
  overflow: hidden;
  margin: 16px 0;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.code-tabs-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 10px;
  border-bottom: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-alt);
}

.code-tabs-list {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.code-tabs-trigger {
  padding: 4px 10px;
  border: 1px solid transparent;
  border-radius: 7px;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}

.code-tabs-trigger:hover {
  color: var(--vp-c-text-1);
}

.code-tabs-trigger.active {
  border-color: var(--vp-c-divider);
  background: var(--vp-c-bg);
  color: var(--vp-c-text-1);
}

.code-tabs-copy {
  padding: 3px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 7px;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
}

.code-tabs-copy:hover {
  color: var(--vp-c-brand-1);
  border-color: var(--vp-c-brand-1);
}

.code-tabs-pre {
  margin: 0;
  padding: 16px;
  overflow-x: auto;
  font-family: var(--vp-font-family-mono);
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-1);
  tab-size: 2;
}

.code-tabs-pre code {
  font-family: inherit;
}
</style>
