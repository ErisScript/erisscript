<script setup lang="ts">
import { computed } from 'vue'
import { useSite, pageHref, switchVersionPath, VERSIONS } from '../composables/useSite'

const props = defineProps<{ screenMenu?: boolean }>()
const { isJa, route, version, isDocs } = useSite()

const options = computed(() =>
  VERSIONS.map((v) => ({
    id: v.id,
    label: isJa.value ? `${v.label}（${v.statusLabel}）` : `${v.label} (${v.status === 'current' ? 'latest' : 'archived'})`,
  })),
)

function onChange(event: Event) {
  const target = event.target as HTMLSelectElement | null
  if (!target) return
  const next = switchVersionPath(route.path, target.value)
  window.location.assign(pageHref(next))
}
</script>

<template>
  <div v-if="isDocs" class="version-switcher" :class="{ 'version-switcher--screen': screenMenu }">
    <select
      id="version-select"
      class="version-switcher-select"
      :aria-label="isJa ? 'バージョン' : 'Version'"
      :value="version.id"
      @change="onChange"
    >
      <option v-for="opt in options" :key="opt.id" :value="opt.id" :selected="opt.id === version.id">
        {{ opt.label }}
      </option>
    </select>
  </div>
</template>

<style scoped>
.version-switcher {
  display: flex;
  align-items: center;
  height: var(--vp-nav-height);
  padding: 0 6px;
  line-height: 1;
}

.version-switcher-select {
  height: 28px;
  margin: 0;
  padding: 0 8px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 8px;
  background-color: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
}

.version-switcher-select:hover {
  border-color: var(--vp-c-brand-1);
}

.version-switcher--screen {
  flex-direction: column;
  align-items: stretch;
  height: auto;
  padding: 12px 0 0;
}

.version-switcher--screen .version-switcher-select {
  width: 100%;
  height: 36px;
  font-size: 14px;
}

@media (max-width: 767px) {
  .version-switcher:not(.version-switcher--screen) {
    display: none;
  }
}
</style>
