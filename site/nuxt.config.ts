import { guide } from './content/site'

// Nuxt makes one HTML file for each page. The browser gets no Vue code.
export default defineNuxtConfig({
  compatibilityDate: '2026-12-01',
  devtools: { enabled: false },
  telemetry: false,
  css: ['~/assets/main.css'],
  app: {
    head: {
      htmlAttrs: { lang: 'en' },
      charset: 'utf-8',
      viewport: 'width=device-width, initial-scale=1',
      meta: [
        { name: 'theme-color', content: '#ffffff', media: '(prefers-color-scheme: light)' },
        { name: 'theme-color', content: '#0e1312', media: '(prefers-color-scheme: dark)' },
      ],
      link: [
        { rel: 'icon', type: 'image/svg+xml', href: '/favicon.svg' },
        { rel: 'apple-touch-icon', href: '/apple-touch-icon.png' },
      ],
      script: [{ src: '/js/site.js', defer: true }],
    },
  },
  routeRules: { '/**': { prerender: true, noScripts: true } },
  nitro: {
    preset: 'static',
    prerender: {
      crawlLinks: false,
      autoSubfolderIndex: false,
      failOnError: true,
      routes: ['/', '/docs', '/changelog', '/not-found', ...guide.map(slug => `/docs/${slug}`)],
    },
  },
  experimental: { payloadExtraction: false },
})
