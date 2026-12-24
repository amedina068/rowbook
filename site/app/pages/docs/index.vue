<script setup lang="ts">
import data from '~/data/docs.generated.json'
useSeo('/docs', 'Rowbook docs', 'Set up Rowbook, connect over SSH or TLS, edit rows safely, and give an AI agent read-only access.')
</script>

<template>
  <DocsPage>
    <h1>Docs</h1>
    <ul class="index">
      <li v-for="p in data.pages" :key="p.slug"><a :href="`/docs/${p.slug}`">{{ p.title }}</a><span>{{ p.description }}</span></li>
    </ul>
  </DocsPage>
</template>
