# The Rowbook site

Nuxt makes static HTML, and a Cloudflare Worker serves it. The pages work without JavaScript.

The docs come from [`docs/guide`](../docs/guide), and the changelog comes from [`CHANGELOG.md`](../CHANGELOG.md). Change the text there, not here. To add a page, add its name to `guide` in `content/site.ts`.

```sh
npm ci
npm run dev        # Work on the site
npm run build      # Build it, and examine links, metadata, and sizes
npm test           # Test the Worker
npm run preview    # Serve the build with the Worker
```

## Pictures

The pictures of the app are in `public/img`. They show the demo database of `qa/demo.py`, on Linux, without the window buttons. Do not use real data in a picture. Each picture has a light and a dark file.

## Deploy

`site.yml` deploys `main` only if the variable `SITE_DEPLOY` of the repository is `true`. It also needs the secrets `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`. The first deploy makes the DNS record of `rowbook.amedina.me`.
