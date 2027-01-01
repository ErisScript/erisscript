<script setup lang="ts">
import { useUiLang } from '../composables/useSite'
import { pick } from '../data/api-types'
import { CORE_REFERENCE } from '../data/api-core'
import ApiGroups from './ApiGroups.vue'

const props = defineProps<{ version: string }>()
const { lang, isJa } = useUiLang()
</script>

<template>
  <div class="api-core">
    <p>{{ pick(CORE_REFERENCE.summary, lang) }}</p>
    <ApiGroups :groups="CORE_REFERENCE.groups" :version="version" scope="core" />
  </div>
</template>
