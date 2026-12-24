<script setup lang="ts">
import data from '~/data/docs.generated.json'
useSeo('/changelog', 'Rowbook changelog', 'The changes in each version of Rowbook, the open source database client for macOS.')
</script>

<template>
  <main id="main" class="prose single">
    <h1>Changelog</h1>
    <!-- The HTML comes from CHANGELOG.md in this repository. -->
    <div v-html="data.changelog" />
  </main>
</template>
