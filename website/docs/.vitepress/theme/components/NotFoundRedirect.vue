<script setup lang="ts">
import { computed, onMounted, watch } from 'vue'
import { useRoute } from 'vitepress'
import { useUiLang, pageHref, langFromPath } from '../composables/useSite'
import { detectPreferredLanguage, languageRedirectTarget } from '../composables/redirect'

const route = useRoute()
const { isJa } = useUiLang()

function attemptRedirect() {
  if (typeof window === 'undefined') return
  if (/^\/(ja|en)(\/|$)/.test(route.path)) return
  const target = languageRedirectTarget(route.path, detectPreferredLanguage())
  if (target && target !== route.path) {
    window.location.replace(`${target}${window.location.search}${window.location.hash}`)
  }
}

onMounted(attemptRedirect)
watch(() => route.path, attemptRedirect)

const isEn = computed(() => langFromPath(route.path) === 'en')
const localePrefix = computed(() => (isEn.value ? '/en' : '/ja'))
const homeHref = computed(() => pageHref(`${localePrefix.value}/`))
const docsHref = computed(() => pageHref(`${localePrefix.value}/docs/`))
</script>

<template>
  <div class="not-found-redirect">
    <p class="nf-code">404</p>
    <h1 class="nf-title">{{ isJa ? 'ページが見つかりません' : 'PAGE NOT FOUND' }}</h1>
    <p class="nf-text">
      {{ isJa ? 'お探しのページは存在しないか、移動しました。' : 'The page you are looking for does not exist or has moved.' }}
    </p>
    <p class="nf-links">
      <a :href="homeHref">{{ isJa ? 'ホームへ戻る' : 'Go to home' }}</a>
      <span> · </span>
      <a :href="docsHref">{{ isJa ? 'ドキュメント' : 'Documentation' }}</a>
    </p>
  </div>
</template>

<style scoped>
.not-found-redirect {
  padding: 80px 24px 120px;
  text-align: center;
}

.nf-code {
  margin: 0;
  font-family: var(--vp-font-family-mono);
  font-size: 56px;
  font-weight: 700;
  color: var(--vp-c-brand-1);
  line-height: 1;
}

.nf-title {
  margin: 16px 0 10px;
  border-top: 0;
  font-size: 24px;
  font-weight: 700;
}

.nf-text {
  margin: 0 0 18px;
  color: var(--vp-c-text-2);
  font-size: 14px;
}

.nf-links {
  font-size: 14px;
}

.nf-links a {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}
</style>
