<script setup lang="ts">
import { DEFINITION, ORIGIN, REPO, tasks } from '~~/content/site'

useSeo('/', 'Rowbook: a small database client for macOS', DEFINITION, {
  '@context': 'https://schema.org',
  '@type': 'SoftwareApplication',
  'name': 'Rowbook',
  'description': DEFINITION,
  'url': ORIGIN,
  'applicationCategory': 'DeveloperApplication',
  'operatingSystem': 'macOS 12 or later',
  'license': 'https://www.apache.org/licenses/LICENSE-2.0',
  'offers': { '@type': 'Offer', 'price': '0', 'priceCurrency': 'USD' },
})
</script>

<template>
  <main id="main" class="home">
    <section class="hero">
      <h1>Open the table. <br>Fix the row. <br>Close the book.</h1>
      <p class="lead">{{ DEFINITION }}</p>
      <p class="actions">
        <a class="button" href="/docs/install">Install Rowbook</a>
        <a class="button plain" :href="REPO">Read the source</a>
      </p>
      <p class="small">Free. For Macs with Apple silicon, macOS 12 or later.</p>
    </section>
    <AppShot name="edit" :width="2200" :height="1430" first alt="The orders table in Rowbook. Two cells have an amber color, and the bar shows 2 changes and a Save button." />

    <section class="ledger">
      <h2>A normal day, line by line</h2>
      <table>
        <thead class="sr"><tr><th>Task</th><th>How it works</th><th>Keys</th></tr></thead>
        <tbody>
          <tr v-for="[what, how, key] in tasks" :key="what"><th scope="row">{{ what }}</th><td>{{ how }}</td><td><kbd>{{ key }}</kbd></td></tr>
        </tbody>
      </table>
      <p><a href="/docs/shortcuts">See all the shortcuts</a></p>
    </section>

    <section class="split">
      <div>
        <h2>Nothing changes until you say so</h2>
        <p>Your edits wait on your Mac. When you save, Rowbook shows the exact SQL first. Then one transaction runs it.</p>
        <p>If a row is not the one you edited, everything stops and nothing is saved.</p>
        <p><a href="/docs/safety">How Rowbook protects your data</a></p>
      </div>
      <AppShot name="review" :width="1500" :height="980" alt="A dialog with the question Save 2 changes to orders, and the two UPDATE statements." />
    </section>

    <section class="split flip">
      <div>
        <h2>SQL that is still there tomorrow</h2>
        <p>Write a query and leave. It saves itself as a plain <code>.sql</code> file. Give it a name, or find it later by a word that you remember.</p>
        <p>Suggestions know your tables, your columns, and your aliases.</p>
        <p><a href="/docs/queries">Write SQL</a></p>
      </div>
      <AppShot name="query" :width="1500" :height="980" alt="A saved query with the name Best countries, and its five rows of results." />
    </section>

    <section class="agents">
      <h2>Claude can read the book. You keep the pen.</h2>
      <p>Rowbook has an MCP server for Claude, ChatGPT, and other agents. You choose which databases to share. The agent can look things up and suggest a query, but it cannot change your data.</p>
      <pre tabindex="0"><code>claude mcp add --scope user rowbook -- /Applications/Rowbook.app/Contents/MacOS/rowbook mcp</code></pre>
      <p class="small">The agent sends the rows that it reads to its own service. <a href="/docs/agents#what-the-agent-can-read">Read this before you share a database</a>.</p>
    </section>

    <section class="facts">
      <h2>Good to know</h2>
      <dl>
        <div><dt>It is private</dt><dd>No account and no telemetry. Rowbook connects only to your databases. Passwords are in the Keychain.</dd></div>
        <div><dt>It reaches your servers</dt><dd>Paste a URL, or connect through SSH with the keys and the hosts that you already have.</dd></div>
        <div><dt>It moves files</dt><dd>Export to CSV, JSON, or SQL. Import a CSV file or a dump.</dd></div>
        <div><dt>It is native</dt><dd>Written in Rust, with no browser inside.</dd></div>
        <div><dt>It is young</dt><dd>Version 0.1. Do not make it your only tool for important data yet.</dd></div>
        <div><dt>It has no Apple signature yet</dt><dd>macOS blocks the first start. <a href="/docs/install">The install page</a> shows the two clicks that open it.</dd></div>
      </dl>
    </section>
  </main>
</template>
