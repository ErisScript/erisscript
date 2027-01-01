<script setup lang="ts">
import DefaultTheme from 'vitepress/theme'
import VersionBanner from './components/VersionBanner.vue'
import NotFoundRedirect from './components/NotFoundRedirect.vue'

const { Layout } = DefaultTheme
</script>

<template>
  <Layout>
    <template #doc-before>
      <VersionBanner />
    </template>
    <template #not-found>
      <NotFoundRedirect />
    </template>
  </Layout>
</template>
