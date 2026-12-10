# pureko.diantowa.com

The landing page: plain files in `public/`, served by a Cloudflare Worker with static assets only.

```sh
bunx wrangler dev        # http://localhost:8787
bunx wrangler deploy     # publishes to pureko.diantowa.com
```

Files with `-vN` in their name (`site-v3.css`, `glass-a-v1.webp`, …) are cached for a year: change one, and give it the next number, in `index.html`, `404.html` and `_headers`.

The terminal screens in the showcase are generated. After changing `demo.py`, run it to rewrite them in `public/index.html`:

```sh
python3 demo.py
```
