# commonshell.com

The static marketing site for Commonshell (Cloudflare Pages project `commonshell`): the home page, the memory research page, icons, robots.txt and sitemap.xml. No build step.

Deploy from the repo root with `npx wrangler pages deploy site --project-name commonshell --branch main`.

After adding, editing or regenerating a page, run `python3 -I scripts/site-seo.py` from the repo root. It writes the SEO head (title, description, canonical, Open Graph, Twitter card, JSON-LD) of the subpages listed in it and checks every page in sitemap.xml. A new page needs an entry in its PAGES list and in sitemap.xml.
