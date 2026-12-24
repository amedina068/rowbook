// Serves the static files. It adds the security headers, the 404 page, and the Markdown copies for agents.
const HOST = 'rowbook.amedina.me'
const LOCAL = new Set(['localhost', '127.0.0.1'])
const HEADERS = {
  'Content-Security-Policy': "default-src 'none'; script-src 'self' 'inline-speculation-rules'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  'Permissions-Policy': 'camera=(), geolocation=(), microphone=()',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'Strict-Transport-Security': 'max-age=31536000',
  'X-Content-Type-Options': 'nosniff',
}

function cacheOf(path) {
  if (path.startsWith('/_nuxt/')) return 'public, max-age=31536000, immutable'
  if (path.startsWith('/img/')) return 'public, max-age=86400'
  return 'public, max-age=0, must-revalidate'
}

async function serve(request, env, url) {
  const get = path => env.ASSETS.fetch(new Request(new URL(path, url), { method: request.method }))
  const { pathname } = url
  if (pathname.length > 1 && pathname.endsWith('/')) {
    // The new path comes from the request, so it must not start with two slashes.
    return Response.redirect(new URL(`/${pathname.replace(/^\/+|\/+$/g, '')}${url.search}`, url), 301)
  }
  const accept = request.headers.get('Accept') ?? ''
  const isPage = !/\.\w+$/.test(pathname)
  if (isPage && accept.includes('text/markdown') && !accept.includes('text/html')) {
    const copy = await get(pathname === '/' ? '/index.md' : `${pathname}.md`)
    if (copy.ok) return new Response(copy.body, { headers: { 'Content-Type': 'text/markdown; charset=utf-8', 'Vary': 'Accept' } })
  }
  const file = pathname === '/not-found' ? null : await get(pathname + url.search)
  if (file && file.status !== 404) return file
  const page = await get('/not-found')
  return new Response(page.body, { status: 404, headers: { 'Content-Type': 'text/html; charset=utf-8' } })
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url)
    if (url.protocol === 'http:' && !LOCAL.has(url.hostname)) {
      url.protocol = 'https:'
      return Response.redirect(url, 301)
    }
    if (!['GET', 'HEAD'].includes(request.method)) return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } })
    const file = await serve(request, env, url)
    const response = new Response(file.body, file)
    for (const [name, value] of Object.entries(HEADERS)) response.headers.set(name, value)
    response.headers.set('Cache-Control', response.status === 404 ? 'no-store' : cacheOf(url.pathname))
    if (/\.(md|txt)$/.test(url.pathname) && response.ok) {
      response.headers.set('Content-Type', `text/${url.pathname.endsWith('.md') ? 'markdown' : 'plain'}; charset=utf-8`)
    }
    // Search engines must index only the pages of the real host, not the previews or the Markdown copies.
    const isCopy = response.headers.get('Content-Type')?.startsWith('text/markdown')
    if (url.hostname !== HOST || isCopy) response.headers.set('X-Robots-Tag', 'noindex')
    return response
  },
}
