import assert from 'node:assert/strict'
import test from 'node:test'
import worker from '../worker/index.mjs'

const files = { '/': 'home', '/docs': 'docs', '/docs.md': '# Docs', '/index.md': '# Home', '/not-found': 'lost', '/_nuxt/a.css': 'css' }
const ASSETS = { fetch: async (request) => {
  const body = files[new URL(request.url).pathname]
  return new Response(body ?? '', { status: body ? 200 : 404, headers: { 'Content-Type': 'text/html' } })
} }
const get = (url, init) => worker.fetch(new Request(new URL(url, 'https://rowbook.amedina.me'), init), { ASSETS })

test('a page has the security headers', async () => {
  const response = await get('/docs')
  assert.equal(response.status, 200)
  assert.match(response.headers.get('Content-Security-Policy'), /default-src 'none'/)
  assert.equal(response.headers.get('X-Robots-Tag'), null)
})
test('an agent gets Markdown, and a browser gets HTML', async () => {
  assert.equal(await (await get('/docs', { headers: { Accept: 'text/markdown' } })).text(), '# Docs')
  assert.equal(await (await get('/', { headers: { Accept: 'text/markdown' } })).text(), '# Home')
  assert.equal(await (await get('/docs', { headers: { Accept: 'text/html, text/markdown' } })).text(), 'docs')
})
test('search engines do not index a copy or a preview', async () => {
  assert.equal((await get('/docs.md')).headers.get('X-Robots-Tag'), 'noindex')
  assert.equal((await get('https://x.workers.dev/')).headers.get('X-Robots-Tag'), 'noindex')
})
test('a missing page has the status 404', async () => {
  for (const path of ['/nothing', '/not-found']) {
    const response = await get(path)
    assert.equal(response.status, 404)
    assert.equal(await response.text(), 'lost')
  }
})
test('redirects stay on the site', async () => {
  assert.equal((await get('/docs/')).headers.get('Location'), 'https://rowbook.amedina.me/docs')
  assert.equal((await get('https://rowbook.amedina.me//evil.example/')).headers.get('Location'), 'https://rowbook.amedina.me/evil.example')
  assert.equal((await get('http://rowbook.amedina.me/docs')).headers.get('Location'), 'https://rowbook.amedina.me/docs')
})
test('only built files stay in the cache, and a form is refused', async () => {
  assert.match((await get('/_nuxt/a.css')).headers.get('Cache-Control'), /immutable/)
  assert.equal((await get('/', { method: 'POST' })).status, 405)
})
