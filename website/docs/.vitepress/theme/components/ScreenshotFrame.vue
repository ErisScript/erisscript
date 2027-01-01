<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'

const props = defineProps<{
  src: string
  alt: string
  captionTitle?: string
  captionMeta?: string
  zoomable?: boolean
}>()

const open = ref(false)

function show() {
  if (props.zoomable === false) return
  open.value = true
}

function hide() {
  open.value = false
}

function onKey(event: KeyboardEvent) {
  if (event.key === 'Escape') hide()
}

onMounted(() => window.addEventListener('keydown', onKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <figure class="screenshot-frame" :class="{ zoomable: zoomable !== false }">
    <button
      v-if="zoomable !== false"
      class="screenshot-button"
      type="button"
      :aria-label="alt"
      @click="show"
    >
      <img :src="src" :alt="alt" loading="lazy" />
    </button>
    <img v-else :src="src" :alt="alt" loading="lazy" />
    <figcaption v-if="captionTitle || captionMeta" class="screenshot-caption">
      <span v-if="captionTitle">{{ captionTitle }}</span>
      <span v-if="captionMeta">{{ captionMeta }}</span>
    </figcaption>
    <div v-if="open" class="screenshot-overlay" role="dialog" aria-modal="true" @click="hide">
      <img :src="src" :alt="alt" />
    </div>
  </figure>
</template>

<style scoped>
.screenshot-frame {
  margin: 0;
  overflow: hidden;
  border: 1px solid var(--vp-c-divider);
  border-radius: 14px;
  background: var(--vp-c-bg-soft);
}

.screenshot-button {
  display: block;
  width: 100%;
  padding: 0;
  border: 0;
  background: transparent;
  cursor: zoom-in;
}

.screenshot-frame img {
  display: block;
  width: 100%;
  height: auto;
}

.screenshot-caption {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 14px;
  border-top: 1px solid var(--vp-c-divider);
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-family: var(--vp-font-family-mono);
}

.screenshot-overlay {
  position: fixed;
  inset: 0;
  z-index: 100;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(0, 0, 0, 0.82);
  cursor: zoom-out;
}

.screenshot-overlay img {
  max-width: min(1200px, 94vw);
  max-height: 92vh;
  width: auto;
  height: auto;
  border-radius: 12px;
  box-shadow: 0 24px 60px -12px rgba(0, 0, 0, 0.6);
}
</style>
