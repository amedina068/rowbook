<script setup lang="ts">
import { REPO } from '~~/content/site'
const { path } = useRoute()
const current = (to: string) => (path === to || path.startsWith(`${to}/`) ? 'page' : undefined)
</script>

<template>
  <header class="top">
    <a class="brand" href="/"><img src="/favicon.svg" alt="" width="28" height="28">Rowbook</a>
    <nav aria-label="Main">
      <a href="/docs" :aria-current="current('/docs')">Docs</a>
      <a class="wide" href="/changelog" :aria-current="current('/changelog')">Changelog</a>
      <a :href="REPO">GitHub</a>
      <a class="button small" href="/docs/install">Install</a>
    </nav>
  </header>
</template>
