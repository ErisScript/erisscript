<script setup lang="ts">
import { computed } from 'vue'
import { useSite, pageHref, switchVersionPath, LATEST_VERSION, isDocsPath } from '../composables/useSite'

const { isJa, route, version } = useSite()

const show = computed(() => version.value.status === 'archived' && isDocsPath(route.path))
const latestLink = computed(() => pageHref(switchVersionPath(route.path, LATEST_VERSION.id)))
</script>

<template>
  <div v-if="show" class="version-banner" role="note">
    <span class="version-banner-badge">{{ isJa ? 'アーカイブ' : 'Archived' }}</span>
    <span v-if="isJa">
      このページは <strong>{{ version.label }}</strong>（{{ version.tag }}）のアーカイブです。
      <a class="version-banner-link" :href="latestLink">最新の {{ LATEST_VERSION.label }} ドキュメントを見る →</a>
    </span>
    <span v-else>
      This page documents <strong>{{ version.label }}</strong> ({{ version.tag }}), which is archived.
      <a class="version-banner-link" :href="latestLink">View the latest {{ LATEST_VERSION.label }} docs →</a>
    </span>
  </div>
</template>

<style scoped>
.version-banner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin: 0 0 20px;
  padding: 10px 14px;
  border: 1px solid var(--vp-c-warning-1, #b45309);
  border-radius: 10px;
  background: var(--vp-c-warning-soft, rgba(234, 179, 8, 0.14));
  color: var(--vp-c-text-1);
  font-size: 13px;
  line-height: 1.5;
}

.version-banner-badge {
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--vp-c-warning-3, #d97706);
  color: #fff;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.02em;
}

.version-banner-link {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}

.version-banner-link:hover {
  text-decoration: underline;
}
</style>
