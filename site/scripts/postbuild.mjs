// Adds the Markdown copies, llms.txt, sitemap.xml, and robots.txt to the build.
import fs from 'node:fs'
import path from 'node:path'
import { DEFINITION, ORIGIN, REPO, asks, tasks } from '../content/site.ts'

const root = new URL('..', import.meta.url).pathname
const out = path.join(root, '.output/public')
const { pages, changelogSource } = JSON.parse(fs.readFileSync(path.join(root, 'app/data/docs.generated.json'), 'utf8'))
const write = (name, text) => {
  fs.mkdirSync(path.dirname(path.join(out, name)), { recursive: true })
  fs.writeFileSync(path.join(out, name), text)
}

// Nuxt adds these pages for other hosts. The Worker serves /not-found.
for (const name of ['200.html', '404.html']) fs.rmSync(path.join(out, name), { force: true })

const list = pages.map(p => `- [${p.title}](${ORIGIN}/docs/${p.slug}.md): ${p.description}`).join('\n')
const intro = `# Rowbook\n\n> ${DEFINITION}\n\nSource code: ${REPO} (Apache-2.0)\n`
write('index.md', `${intro}\n## Ask an agent\n\n${asks.map(([ask, result]) => `- **"${ask}"** ${result}`).join('\n')}\n\n## Daily tasks\n\n${tasks.map(([what, how, key]) => `- **${what}** (\`${key}\`): ${how}`).join('\n')}\n\n## Docs\n\n${list}\n`)
write('docs.md', `# Rowbook docs\n\n${list}\n`)
write('changelog.md', changelogSource)
for (const p of pages) write(`docs/${p.slug}.md`, p.source.replace(/\]\(([\w-]+)\.md/g, `](${ORIGIN}/docs/$1.md`))
write('llms.txt', `${intro}\n## Docs\n\n${list}\n\n## More\n\n- [Changelog](${ORIGIN}/changelog.md)\n- [All the docs in one file](${ORIGIN}/llms-full.txt)\n`)
write('llms-full.txt', [intro, ...pages.map(p => p.source)].join('\n---\n\n'))

const urls = ['/', '/docs', ...pages.map(p => `/docs/${p.slug}`), '/changelog']
write('sitemap.xml', `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.map(u => `<url><loc>${ORIGIN}${u}</loc></url>`).join('\n')}\n</urlset>\n`)
write('robots.txt', `User-agent: *\nAllow: /\n\nSitemap: ${ORIGIN}/sitemap.xml\n`)
