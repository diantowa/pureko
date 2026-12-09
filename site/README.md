# pureko.diantowa.com

The landing page: plain files in `public/`, served by a Cloudflare Worker with static assets only.

```sh
bunx wrangler dev        # http://localhost:8787
bunx wrangler deploy     # publishes to pureko.diantowa.com
```

Files with `-v1` in their name are cached for a year: change one, and give it a new name.
