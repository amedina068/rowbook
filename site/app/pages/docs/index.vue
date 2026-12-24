<script setup lang="ts">
import data from '~/data/docs.generated.json'
useSeo('/docs', 'Rowbook docs', 'Install Rowbook, connect to a database, change rows, write SQL, and share a database with an AI agent.')
</script>

<template>
  <DocsPage>
    <h1>Docs</h1>
    <ul class="index">
      <li v-for="p in data.pages" :key="p.slug"><a :href="`/docs/${p.slug}`">{{ p.title }}</a><span>{{ p.description }}</span></li>
    </ul>
  </DocsPage>
</template>
