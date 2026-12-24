<script setup lang="ts">
// The picture of the app has the same light or dark mode as the page.
defineProps<{ name: string, alt: string, width: number, height: number, first?: boolean }>()
</script>

<template>
  <picture>
    <source :srcset="`/img/${name}-dark.webp`" media="(prefers-color-scheme: dark)">
    <img class="shot" :src="`/img/${name}.webp`" :width="width" :height="height" :alt="alt" :loading="first ? undefined : 'lazy'" :fetchpriority="first ? 'high' : undefined">
  </picture>
</template>
