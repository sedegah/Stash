# Stash landing page

Static landing page for Stash, built from the "Stash logo - Landing page" design export.

- **Live:** <https://stash.obliquesuite.com/>
- **Hosting:** Cloudflare Workers static assets (`stash-site`) bound to the custom domain
  `stash.obliquesuite.com` on the `obliquesuite.com` zone.
- **Mirror:** Cloudflare Pages project `stash-desktop` → <https://stash-desktop.pages.dev/>
- **Dependencies:** none at runtime. The React/DC runtime and CDN font loader from the
  original export were removed; the page is plain HTML + CSS with self-hosted Plus Jakarta
  Sans fonts.

## Files

| File | Purpose |
| --- | --- |
| `index.html` | Page markup and metadata |
| `assets/site.css` | All styling, including the responsive hero and sections |
| `assets/fonts/` | Self-hosted Plus Jakarta Sans (latin, latin-ext, vietnamese) |
| `assets/favicon.svg` | Site icon |
| `assets/og-card.png` | 1200×630 social preview image |
| `_headers` | Cache + security headers |
| `robots.txt`, `sitemap.xml` | Crawler hints |
| `wrangler.jsonc`, `.assetsignore` | Workers static-assets config for the live domain |

## Deploy

From the repository root:

```powershell
# Live custom domain
wrangler deploy --config landing/wrangler.jsonc

# Pages mirror (optional)
wrangler pages deploy landing --project-name stash-desktop --branch main
```

Both rewrite to Cloudflare. The Worker is what serves `stash.obliquesuite.com`.

## Design notes

- Hero: **SAVE VIDEOS. NOT YOUR TIME.** with the copy
  "Stash is the desktop YouTube video downloader that makes saving videos simple.
  Download, organize and watch your videos offline." The last line (TIME.) keeps the
  brand-green accent.
- Typography, icon sizes, buttons, cards, paddings and radii are the design values
  scaled to **90%** (`×0.9`) across the page; the default body font size is 14.4px.
  The typeface is Plus Jakarta Sans.
- There is no top-right nav button and the old hero app-preview mock has been removed;
  the three "how it works" cards are custom UI vignettes.
- On screens below 1024px the hero switches to a single column. 280px–1023px were
  checked for horizontal overflow.

## Responsive fit

The desktop hero (1024px wide and up) uses a height- and width-aware type scale.
The headline is sized to its longest new line ("NOT YOUR") so it never wraps, and it
fits on one screen from 1024px through 3840px wide and 560px through 2160px tall.

The hero was verified with Playwright across 1,403 width/height combinations:

- widths: `1024, 1040, 1056, … 1920, 2048, 2560, 3440, 3840`
- heights: `560, 600, 620, 640, 650, 660, 680, 700, 720, 740, 768, 800, 840, 864, 900, 960, 1000, 1050, 1080, 1152, 1200, 1440, 2160`

Checks: hero height ≤ viewport, section heights ≤ viewport, no horizontal overflow,
four-line headline, and no gaps between the headline, lede and CTA.
