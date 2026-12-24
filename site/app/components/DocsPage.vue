<script setup lang="ts">
import data from '~/data/docs.generated.json'
defineProps<{ slug?: string, toc?: { id: string, text: string }[] }>()
</script>

<template>
  <div class="docs">
    <nav class="pages" aria-label="Docs">
      <a v-for="p in data.pages" :key="p.slug" :href="`/docs/${p.slug}`" :aria-current="p.slug === slug ? 'page' : undefined">{{ p.title }}</a>
    </nav>
    <main id="main" class="prose"><slot /></main>
    <nav v-if="toc && toc.length > 1" class="toc" aria-label="On this page">
      <p>On this page</p>
      <a v-for="item in toc" :key="item.id" :href="`#${item.id}`">{{ item.text }}</a>
    </nav>
  </div>
</template>
