<script setup lang="ts">
import { REPO } from '~~/content/site'
</script>

<template>
  <footer class="bottom">
    <p>Rowbook is open source under Apache-2.0.</p>
    <nav aria-label="Footer">
      <a href="/docs/safety">Safety</a>
      <a href="/changelog">Changelog</a>
      <a :href="`${REPO}/blob/main/CONTRIBUTING.md`">Contribute</a>
      <a :href="`${REPO}/issues`">Issues</a>
    </nav>
  </footer>
</template>
