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

The site is at [rowbook.amedina.me](https://rowbook.amedina.me). To deploy it from your computer, sign in with `cf auth login`, and run:

```sh
scripts/deploy.sh --dry-run    # Try it without an upload
scripts/deploy.sh
```

`site.yml` can also deploy each change of `main`. This is off. To turn it on, add the secrets `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` to the repository, and set the variable `SITE_DEPLOY` to `true`.
