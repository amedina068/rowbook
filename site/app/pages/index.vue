<script setup lang="ts">
import { DEFINITION, ORIGIN, REPO, asks, tasks } from '~~/content/site'

useSeo('/', 'Rowbook: the AI-first database GUI for Mac', DEFINITION, {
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
      <h1>A database app for you and your agent.</h1>
      <p class="lead">Simple, beautiful, and secure. Claude and ChatGPT can read the databases you share, and only you can change them.</p>
      <p class="actions">
        <a class="button" href="/docs/install">Get Rowbook</a>
        <a class="button plain" :href="REPO">View on GitHub</a>
      </p>
      <p class="small">PostgreSQL, MySQL, MariaDB, and SQLite. Free and open source, for Macs with Apple silicon.</p>
    </section>
    <AppShot name="edit" :width="2200" :height="1430" first alt="The orders table in Rowbook. Two cells have an amber color, and the bar shows 2 changes and a Save button." />

    <section class="agents">
      <h2>Ask your database a question</h2>
      <p>Connect Claude or ChatGPT with one click, and choose which databases it can see. It already knows your tables, so you can skip pasting the schema into a chat.</p>
      <dl>
        <div v-for="[ask, result] in asks" :key="ask"><dt>“{{ ask }}”</dt><dd>{{ result }}</dd></div>
      </dl>
      <p>In Claude Code, it is one line:</p>
      <pre tabindex="0"><code>claude mcp add --scope user rowbook -- /Applications/Rowbook.app/Contents/MacOS/rowbook mcp</code></pre>
      <p class="small">Rows that an agent reads go to its provider. <a href="/docs/agents#what-the-agent-can-read">See what it can reach</a> before you share a database.</p>
    </section>

    <section class="ledger">
      <h2>One sidebar, one table, no settings page</h2>
      <p class="intro">These eight shortcuts cover most of a day.</p>
      <table>
        <thead class="sr"><tr><th>Task</th><th>How it works</th><th>Keys</th></tr></thead>
        <tbody>
          <tr v-for="[what, how, key] in tasks" :key="what"><th scope="row">{{ what }}</th><td>{{ how }}</td><td><kbd>{{ key }}</kbd></td></tr>
        </tbody>
      </table>
      <p><a href="/docs/shortcuts">All shortcuts</a></p>
    </section>

    <section class="split">
      <div>
        <h2>Hard to break production by accident</h2>
        <p>Your edits are drafts. <kbd>⌘S</kbd> shows the exact SQL, and one transaction runs it. An <code>UPDATE</code> without <code>WHERE</code> always gets a warning.</p>
        <p>Agents work in read-only sessions and never see a password. Yours stay in the Keychain.</p>
        <p><a href="/docs/safety">What Rowbook protects, and how</a></p>
      </div>
      <AppShot name="review" :width="1500" :height="980" alt="A dialog with the question Save 2 changes to orders, and the two UPDATE statements." />
    </section>

    <section class="split flip">
      <div>
        <h2>No more untitled query tabs</h2>
        <p>Every query saves itself as a plain <code>.sql</code> file. Name the ones you want to keep. The rest are in the history.</p>
        <p>Autocomplete knows your tables, your columns, and the alias you made up two lines ago.</p>
        <p><a href="/docs/queries">More about queries</a></p>
      </div>
      <AppShot name="query" :width="1500" :height="980" alt="A saved query with the name Best countries, and its five rows of results." />
    </section>

    <section class="facts">
      <h2>Before you download</h2>
      <dl>
        <div><dt>No account, no telemetry</dt><dd>Rowbook talks to your databases and to nothing else.</dd></div>
        <div><dt>SSH uses your setup</dt><dd>It reads your keys and your <code>~/.ssh/config</code>, so there is no second place to configure.</dd></div>
        <div><dt>Import and export included</dt><dd>Full tables to CSV, JSON, or SQL. CSV files and dumps back in.</dd></div>
        <div><dt>Rust, not a browser</dt><dd>The whole app is a 16 MB download.</dd></div>
        <div><dt>It is version 0.1</dt><dd>Keep your current client installed while Rowbook earns your trust.</dd></div>
        <div><dt>Apple has not signed it</dt><dd>macOS blocks the first launch. <a href="/docs/install">Here is how to open it</a>.</dd></div>
      </dl>
      <p class="actions"><a class="button" href="/docs/install">Get Rowbook</a></p>
    </section>
  </main>
</template>
