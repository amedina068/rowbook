<script setup lang="ts">
import data from '~/data/docs.generated.json'
useSeo('/changelog', 'Rowbook changelog', 'What is new in each version of Rowbook, the open source database client for Mac.')
</script>

<template>
  <main id="main" class="prose single">
    <h1>Changelog</h1>
    <!-- The HTML comes from CHANGELOG.md in this repository. -->
    <div v-html="data.changelog" />
  </main>
</template>
