<script setup lang="ts">
import { REPO } from '~~/content/site'
import data from '~/data/docs.generated.json'

const index = data.pages.findIndex(p => p.slug === useRoute().params.slug)
const page = data.pages[index]
if (!page) throw createError({ statusCode: 404 })
const next = data.pages[index + 1]
useSeo(`/docs/${page.slug}`, `${page.title} · Rowbook docs`, page.description)
</script>

<template>
  <DocsPage :slug="page.slug" :toc="page.toc">
    <!-- The HTML comes from docs/guide in this repository. -->
    <div v-html="page.html" />
    <p class="after">
      <a v-if="next" class="next" :href="`/docs/${next.slug}`">Next: {{ next.title }}</a>
      <a :href="`${REPO}/edit/main/docs/guide/${page.slug}.md`">Edit this page</a>
    </p>
  </DocsPage>
</template>
