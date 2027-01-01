<script setup lang="ts">
import { computed } from 'vue'
import { useUiLang } from '../composables/useSite'
import { pick } from '../data/api-types'
import { STD_MODULES } from '../data/api-std'
import ApiGroups from './ApiGroups.vue'

const props = defineProps<{
  id: string
  version: string
}>()

const { lang } = useUiLang()
const mod = computed(() => STD_MODULES.find((m) => m.id === props.id))
const summary = computed(() => (mod.value ? pick(mod.value.summary, lang.value) : ''))
const notes = computed(() => (mod.value?.notes ?? []).map((n) => pick(n, lang.value)))
</script>

<template>
  <div v-if="mod" class="api-module">
    <p class="api-module-summary">{{ summary }}</p>
    <div v-if="notes.length" class="api-notes">
      <p v-for="note in notes" :key="note">{{ note }}</p>
    </div>
    <ApiGroups :groups="mod.groups" :version="version" :scope="mod.id" />
  </div>
</template>

<style scoped>
.api-module-summary {
  font-size: 15px;
  line-height: 1.75;
  color: var(--vp-c-text-1);
}

.api-notes {
  margin: 12px 0 4px;
  padding: 12px 14px;
  border: 1px solid var(--vp-c-divider);
  border-left: 3px solid var(--vp-c-brand-1);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
}

.api-notes p {
  margin: 0;
  font-size: 13px;
  line-height: 1.7;
  color: var(--vp-c-text-2);
}

.api-notes p + p {
  margin-top: 8px;
}
</style>
