// Makes HTML from docs/guide and CHANGELOG.md. The files stay in one place, so GitHub and the site agree.
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import hljs from 'highlight.js'
import MarkdownIt from 'markdown-it'
import { REPO, guide } from '../content/site.ts'

const site = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const repo = path.resolve(site, '..')
const md = new MarkdownIt({
  highlight: (code, language) => (hljs.getLanguage(language) ? hljs.highlight(code, { language }).value : ''),
})
const plain = text => text.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/[`*]/g, '')
const slugOf = text => plain(text).toLowerCase().replace(/[^\w\s-]/g, '').trim().replace(/\s+/g, '-')

// A link to another guide goes to its page. A link to a different file goes to GitHub.
function linkOf(href, from) {
  if (/^(https?:|#|mailto:)/.test(href)) return href
  const [file, hash] = href.split('#')
  const full = path.join(path.dirname(from), file)
  const target = path.relative(repo, full)
  if (!fs.existsSync(full)) throw new Error(`${path.relative(repo, from)} links to ${href}, which does not exist.`)
  const slug = target.match(/^docs\/guide\/([\w-]+)\.md$/)?.[1]
  return (guide.includes(slug) ? `/docs/${slug}` : `${REPO}/blob/main/${target}`) + (hash ? `#${hash}` : '')
}

function render(source, file) {
  const tokens = md.parse(source, {})
  const toc = []
  tokens.forEach((token, i) => {
    if (token.type === 'heading_open') {
      const text = plain(tokens[i + 1].content)
      const id = slugOf(text)
      token.attrSet('id', id)
      if (token.tag === 'h2') toc.push({ id, text })
    }
    for (const child of token.children ?? []) {
      if (child.type === 'link_open') child.attrSet('href', linkOf(child.attrGet('href'), file))
    }
  })
  let heading = ''
  const html = md.renderer.render(tokens, md.options, {})
    .replace(/<p>CAUTION: /g, '<p class="caution"><strong>Caution:</strong> ')
    // A table can scroll on a phone, so the keyboard must reach it. The heading before it gives its name.
    .replace(/<h[23] id="([^"]+)"|<table>/g, (match, id) => {
      if (id) heading = id
      return id ? match : `<div class="scroll" tabindex="0" role="region" aria-labelledby="${heading}"><table>`
    })
    .replace(/<\/table>/g, '</table></div>')
    .replace(/<pre>/g, '<pre tabindex="0">')
  return { html, toc }
}

const pages = guide.map((slug) => {
  const file = path.join(repo, `docs/guide/${slug}.md`)
  const source = fs.readFileSync(file, 'utf8')
  const [, title, lead] = source.match(/^# (.+)\n\n(.+)\n/) ?? []
  if (!lead) throw new Error(`${slug}.md must start with a title and one paragraph.`)
  return { slug, title, description: plain(lead), source, ...render(source, file) }
})
const log = path.join(repo, 'CHANGELOG.md')
const source = fs.readFileSync(log, 'utf8')
// The site does not need the title or the links at the end of the file.
const changelog = render(source, log).html.replace(/<h1[\s\S]*?<\/h1>/, '')

fs.mkdirSync(path.join(site, 'app/data'), { recursive: true })
fs.writeFileSync(path.join(site, 'app/data/docs.generated.json'), JSON.stringify({ pages, changelog, changelogSource: source }))
console.log(`docs: ${pages.length} pages`)
