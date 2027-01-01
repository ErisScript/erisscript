<script setup lang="ts">
import { onMounted } from 'vue'
import { detectPreferredLanguage } from '../composables/redirect'

onMounted(() => {
  const lang = detectPreferredLanguage()
  window.location.replace(`/${lang}/${window.location.search}${window.location.hash}`)
})
</script>

<template>
  <div class="redirect-page">
    <p>リダイレクト中… / Redirecting…</p>
    <p class="redirect-links">
      <a href="/ja/">日本語</a>
      <span> · </span>
      <a href="/en/">English</a>
    </p>
  </div>
</template>

<style scoped>
.redirect-page {
  padding: 80px 24px;
  text-align: center;
  color: var(--vp-c-text-2);
  font-size: 14px;
}

.redirect-links a {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}
</style>
