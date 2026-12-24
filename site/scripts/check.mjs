// Examines the build. It fails if a link is broken, or if a page has no metadata or is too large.
import fs from 'node:fs'
import path from 'node:path'
import { gzipSync } from 'node:zlib'
import { ORIGIN, guide } from '../content/site.ts'

const out = new URL('../.output/public', import.meta.url).pathname
const errors = []
const files = fs.readdirSync(out, { recursive: true, withFileTypes: true })
  .filter(f => f.isFile()).map(f => '/' + path.relative(out, path.join(f.parentPath, f.name)))
const urlOf = file => file.replace(/\.html$/, '').replace(/^\/index$/, '/')
const pages = new Map(files.filter(f => f.endsWith('.html')).map(f => [urlOf(f), fs.readFileSync(out + f, 'utf8')]))
const idsOf = html => new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(m => m[1]))

for (const url of ['/', '/docs', '/changelog', '/not-found', ...guide.map(s => `/docs/${s}`)]) {
  const html = pages.get(url)
  if (!html) { errors.push(`${url}: the page is missing`); continue }
  if (html.match(/<h1[\s>]/g)?.length !== 1) errors.push(`${url}: it must have one H1`)
  if (!/<meta name="description" content="[^"]{40,170}"/.test(html)) errors.push(`${url}: the description must have 40 to 170 characters`)
  if (url === '/not-found') continue
  if (!html.includes(`<link rel="canonical" href="${ORIGIN}${url}">`)) errors.push(`${url}: no canonical link`)
  if (!files.includes(url === '/' ? '/index.md' : `${url}.md`)) errors.push(`${url}: no Markdown copy`)
}
for (const [url, html] of pages) {
  for (const [, link] of html.matchAll(/\b(?:href|src)="([^"]+)"/g)) {
    if (/^(https?:|data:|mailto:)/.test(link)) continue
    const [target, id] = link.split('#')
    const page = target || url
    if (!pages.has(page) && !files.includes(page)) errors.push(`${url}: broken link ${link}`)
    else if (id && !idsOf(pages.get(page) ?? '').has(id)) errors.push(`${url}: no id for ${link}`)
  }
  for (const [tag] of html.matchAll(/<script\b[^>]*>/g)) {
    if (!/src="\/js\/site\.js"|type="application\/ld\+json"|type="speculationrules"/.test(tag)) errors.push(`${url}: this script is not permitted: ${tag}`)
  }
  for (const [tag] of html.matchAll(/<img\b[^>]*>/g)) {
    if (!/\balt="/.test(tag) || !/\bwidth="/.test(tag)) errors.push(`${url}: an image has no alt text or no size`)
  }
  const css = [...html.matchAll(/<link rel="stylesheet" href="([^"]+)"/g)].map(m => fs.readFileSync(out + m[1]))
  const size = gzipSync(html).length + css.reduce((sum, file) => sum + gzipSync(file).length, 0)
  if (size > 40_000) errors.push(`${url}: ${size} bytes of HTML and CSS, more than 40,000`)
}
for (const file of files.filter(f => f.endsWith('.webp'))) {
  const { size } = fs.statSync(out + file)
  if (size > 160_000) errors.push(`${file}: ${size} bytes, more than 160,000`)
}
if (errors.length) {
  console.error(errors.join('\n'))
  process.exit(1)
}
console.log(`check: ${pages.size} pages, OK`)
