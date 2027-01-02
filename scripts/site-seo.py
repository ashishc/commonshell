#!/usr/bin/env python3
"""Write the SEO head (title, description, canonical, Open Graph, Twitter, JSON-LD)
of commonshell.com's subpages, and check every page in the sitemap.

Run from the repo root after editing or regenerating a page:
    python3 -I scripts/site-seo.py          # rewrite heads, then check
    python3 -I scripts/site-seo.py --check  # check only (exit 1 on problems)

The head block between the viewport meta and <style> is replaced, so the
script is safe to run again. The home page keeps its own hand-written head.
"""
import html, json, os, re, struct, sys
from html.parser import HTMLParser
import xml.etree.ElementTree as ET

SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "site")
BASE = "https://commonshell.com"
IMG = BASE + "/og/commonshell.png"
# Cookieless Analite page-view tracker, on every page (the home page has it hand-written).
# analite-uid.js runs first: it adds an anonymous random uid (localStorage, 90 days, none
# under Global Privacy Control / Do Not Track) so Analite can count unique and returning visitors.
UID_SCRIPT = '<script defer src="/analite-uid.js"></script>'
TRACKER_TAG = '<script id="analite-script" defer src="https://app.analite.dev/tracker.js" data-site-id="commonshell-dp"></script>'
TRACKER = UID_SCRIPT + TRACKER_TAG
# The home page, the only page with the Mac/Windows download links, also loads analite-downloads.js
# (the download_click event) between the two.
DOWNLOADS_SCRIPT = '<script defer src="/analite-downloads.js"></script>'
HOME_TRACKER = UID_SCRIPT + DOWNLOADS_SCRIPT + TRACKER_TAG
IMG_ALT = "Commonshell desktop app showing a coding agent session recalling earlier project learnings"
ORG = {
    "@type": "Organization",
    "name": "Commonshell",
    "alternateName": "Common Shell",
    "url": BASE + "/",
    "logo": BASE + "/icon-192.png",
    "sameAs": ["https://github.com/ashishc/commonshell"],
}

PAGES = [
    {
        "path": "/muse/",
        # Unlisted since the repository went public (2026-12-09): cs-muse isn't public.
        # Kept noindex, nofollow and out of sitemap.xml; no page on the site links to it.
        "unlisted": True,
        "title": "cs-muse: connect any AI agent or MCP client to Commonshell",
        "desc": "Let an AI agent hand tasks to Commonshell on your Mac and get the results back, peer to peer and end-to-end encrypted. Works as a CLI or an MCP server.",
        "type": "website",
        "crumbs": [("Connect your AI agent", "/muse/")],
        "ld": {
            "@type": "SoftwareApplication",
            "name": "cs-muse",
            "description": "A command-line tool and MCP server that lets an AI agent submit tasks to Commonshell on a Mac and read their results over an end-to-end encrypted peer-to-peer link.",
            "applicationCategory": "DeveloperApplication",
            "operatingSystem": "macOS, Linux",
            "isPartOf": {"@type": "SoftwareApplication", "name": "Commonshell", "url": BASE + "/"},
            "publisher": ORG,
        },
    },
    {
        "path": "/research/",
        "title": "Research on coding agent testing and memory: Commonshell",
        "desc": "Commonshell's research papers and notes: what agent testing and agent memory cost, what they save, and how we measured it.",
        "type": "website",
        "crumbs": [("Research", "/research/")],
        "ld": {
            "@type": "CollectionPage",
            "name": "Commonshell research",
            "description": "Papers and notes on the cost and benefit of agent-driven testing and agent memory.",
            "hasPart": [
                {"@type": "ScholarlyArticle", "headline": "Token cost of agent-driven UI testing", "url": BASE + "/research/test-tokens/"},
                {"@type": "Article", "headline": "Does memory help coding agents work faster?", "url": BASE + "/research/memory-for-agents/"},
            ],
            "publisher": ORG,
        },
    },
    {
        "path": "/research/test-tokens/",
        "title": "Token cost of agent-driven UI testing: Commonshell research",
        "desc": "Agents testing a web form step by step through a browser tool spent 3.8 times the tokens per run of agents running a saved Selenium IDE script.",
        "type": "article",
        "published": "2026-11-24",
        "crumbs": [("Research", "/research/"), ("Token cost of agent-driven UI testing", "/research/test-tokens/")],
        "ld": {
            "@type": "ScholarlyArticle",
            "headline": "Token cost of agent-driven UI testing: browser execution versus Selenium IDE scripts",
            "description": "Coding agents that test a web form step by step through a browser tool spent 3.8 times the tokens per run of agents running a saved Selenium IDE script. Method, data and a monthly projection.",
            "datePublished": "2026-11-24",
            "keywords": "AI coding agents, UI testing, Selenium IDE, token cost, prompt caching, regression testing",
            "author": ORG,
            "publisher": ORG,
            "image": IMG,
        },
    },
    {
        "path": "/research/memory-for-agents/",
        "title": "Does memory help coding agents work faster? Commonshell research",
        "desc": "Coding-agent studies on SWE-bench show when agent memory helps and when it hurts. What Commonshell has measured so far, and the experiment we are running next.",
        "type": "article",
        "published": "2026-11-13",
        "crumbs": [("Research", "/research/"), ("Does memory help coding agents work faster?", "/research/memory-for-agents/")],
        "ld": {
            "@type": "Article",
            "headline": "Does memory help coding agents work faster?",
            "description": "Coding-agent studies on SWE-bench show when agent memory helps and when it hurts. What Commonshell has measured so far, and the experiment we are running next.",
            "datePublished": "2026-11-13",
            "keywords": "AI agent memory, coding agents, Claude Code, persistent memory, agent benchmarks",
            "author": ORG,
            "publisher": ORG,
            "image": IMG,
        },
    },
    {
        "path": "/docs/mcp/",
        "title": "Commonshell MCP server: tools for coding agents",
        "desc": None,  # kept from the page: gen_mcp.py writes the tool count into it
        "type": "website",
        "crumbs": [("MCP API", "/docs/mcp/")],
        "ld": {
            "@type": "TechArticle",
            "headline": "Commonshell MCP API",
            "description": "Reference for the tools Commonshell's MCP server gives coding agents: memory, goals and tasks, web and phone testing, the team library, the browser and notifications.",
            "proficiencyLevel": "Expert",
            "author": ORG,
            "publisher": ORG,
            "image": IMG,
        },
    },
    {
        "path": "/browser-link/privacy/",
        "title": "Commonshell Browser Link: privacy policy",
        "desc": "Privacy policy for Commonshell Browser Link: one paired Chrome tab, end-to-end encrypted relay, no ads or third-party tracking, and full user control.",
        "type": "website",
        "crumbs": [("Browser Link privacy policy", "/browser-link/privacy/")],
        "ld": {
            "@type": "WebPage",
            "name": "Commonshell Browser Link: privacy policy",
            "description": "Privacy policy for the Commonshell Browser Link Chrome extension: one paired tab, end-to-end encrypted relay, no ads or third-party tracking, and user controls.",
            "publisher": ORG,
        },
    },
]


def a(s):
    return html.escape(s, quote=True)


def head(p, desc):
    url = BASE + p["path"]
    crumbs = [("Commonshell", "/")] + p["crumbs"]
    ld = dict(p["ld"], **{"@context": "https://schema.org", "url": url, "inLanguage": "en", "mainEntityOfPage": url})
    bc = {
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": [{"@type": "ListItem", "position": i + 1, "name": n, "item": BASE + u} for i, (n, u) in enumerate(crumbs)],
    }
    lines = [
        f'<title>{a(p["title"])}</title>',
        f'<meta name="description" content="{a(desc)}">',
        '<meta name="robots" content="noindex, nofollow">' if p.get("unlisted") else '<meta name="robots" content="index, follow, max-image-preview:large">',
        '<meta name="author" content="Commonshell">',
        '<meta name="theme-color" content="#fafaf7">',
        f'<link rel="canonical" href="{url}">',
        '<link rel="icon" href="/favicon.svg" type="image/svg+xml">',
        '<link rel="icon" href="/icon-192.png" type="image/png" sizes="192x192">',
        '<link rel="apple-touch-icon" href="/apple-touch-icon.png">',
        f'<meta property="og:type" content="{p["type"]}">',
        '<meta property="og:site_name" content="Commonshell">',
        f'<meta property="og:title" content="{a(p["title"])}">',
        f'<meta property="og:description" content="{a(desc)}">',
        f'<meta property="og:url" content="{url}">',
        f'<meta property="og:image" content="{IMG}">',
        '<meta property="og:image:type" content="image/png">',
        '<meta property="og:image:width" content="1200">',
        '<meta property="og:image:height" content="630">',
        f'<meta property="og:image:alt" content="{a(p.get("image_alt", IMG_ALT))}">',
        '<meta property="og:locale" content="en_US">',
    ]
    if p.get("published"):
        lines.append(f'<meta property="article:published_time" content="{p["published"]}">')
    lines += [
        '<meta name="twitter:card" content="summary_large_image">',
        f'<meta name="twitter:title" content="{a(p["title"])}">',
        f'<meta name="twitter:description" content="{a(desc)}">',
        f'<meta name="twitter:image" content="{IMG}">',
        f'<meta name="twitter:image:alt" content="{a(p.get("image_alt", IMG_ALT))}">',
        '<script type="application/ld+json">' + json.dumps(ld, ensure_ascii=False) + "</script>",
        '<script type="application/ld+json">' + json.dumps(bc, ensure_ascii=False) + "</script>",
        TRACKER,
    ]
    return "".join("  " + l + "\n" for l in lines)


HEAD_RE = re.compile(r'(<meta name="viewport"[^>]*>\n)(.*?)(  <style>)', re.S)


def write():
    for p in PAGES:
        f = os.path.join(SITE, p["path"].strip("/"), "index.html")
        t = open(f).read()
        m = HEAD_RE.search(t)
        assert m, f"{f}: no viewport meta followed by <style>"
        desc = p["desc"]
        if desc is None:
            desc = html.unescape(re.search(r'<meta name="description" content="([^"]*)"', m.group(2)).group(1))
        t = t[: m.start(2)] + head(p, desc) + t[m.end(2):]
        open(f, "w").write(t)


def _png_size(path):
    with open(path, "rb") as fh:
        hdr = fh.read(24)
    if len(hdr) < 24 or hdr[:8] != b"\x89PNG\r\n\x1a\n" or hdr[12:16] != b"IHDR":
        return None
    return struct.unpack(">II", hdr[16:24])


def _site_asset(url):
    if url.startswith(BASE + "/"):
        rel = url[len(BASE):].lstrip("/")
    elif url.startswith("/"):
        rel = url.lstrip("/")
    else:
        return None
    return os.path.join(SITE, rel)


def _walk_ld_assets(obj):
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k in ("image", "logo", "screenshot") and isinstance(v, str):
                yield k, v
            else:
                yield from _walk_ld_assets(v)
    elif isinstance(obj, list):
        for item in obj:
            yield from _walk_ld_assets(item)


class _PageParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.meta_name = {}
        self.meta_prop = {}
        self.canonical = ""
        self.headings = []
        self.imgs = []
        self.jsonld = []
        self._in_title = False
        self._title_parts = []
        self._in_ld = False
        self._ld_parts = []

    @property
    def title(self):
        return "".join(self._title_parts).strip()

    def handle_starttag(self, tag, attrs):
        d = dict(attrs)
        if tag == "title":
            self._in_title = True
        elif tag == "meta":
            if d.get("name"):
                self.meta_name[d["name"].lower()] = d.get("content", "")
            if d.get("property"):
                self.meta_prop[d["property"].lower()] = d.get("content", "")
        elif tag == "link" and d.get("rel", "").lower() == "canonical":
            self.canonical = d.get("href", "")
        elif tag == "script" and d.get("type", "").lower() == "application/ld+json":
            self._in_ld = True
            self._ld_parts = []
        elif len(tag) == 2 and tag[0] == "h" and tag[1] in "123456":
            self.headings.append(int(tag[1]))
        elif tag == "img":
            self.imgs.append(d)

    def handle_endtag(self, tag):
        if tag == "title":
            self._in_title = False
        elif tag == "script" and self._in_ld:
            self._in_ld = False
            self.jsonld.append("".join(self._ld_parts))

    def handle_data(self, data):
        if self._in_title:
            self._title_parts.append(data)
        elif self._in_ld:
            self._ld_parts.append(data)


def check():
    bad = []
    sm_path = os.path.join(SITE, "sitemap.xml")
    if not os.path.exists(sm_path):
        bad.append("sitemap.xml: missing")
        locs = []
    else:
        sm_raw = open(sm_path, encoding="utf-8").read()
        try:
            root = ET.fromstring(sm_raw)
            ns = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}
            urls = root.findall("s:url", ns)
            locs = []
            seen_locs = set()
            for u in urls:
                loc_el = u.find("s:loc", ns)
                if loc_el is None or not (loc_el.text or "").startswith(BASE + "/"):
                    bad.append(f"sitemap.xml: invalid <loc> {loc_el.text if loc_el is not None else None!r}")
                    continue
                loc = loc_el.text.strip()
                if loc in seen_locs:
                    bad.append(f"sitemap.xml: duplicate <loc> {loc}")
                seen_locs.add(loc)
                locs.append(loc)
                lm_el = u.find("s:lastmod", ns)
                if lm_el is None or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", (lm_el.text or "").strip()):
                    bad.append(f"sitemap.xml: {loc} missing/invalid <lastmod>")
        except ET.ParseError as e:
            bad.append(f"sitemap.xml: invalid XML ({e})")
            locs = []

    robots_path = os.path.join(SITE, "robots.txt")
    disallows = []
    if not os.path.exists(robots_path):
        bad.append("robots.txt: missing")
    else:
        robots_txt = open(robots_path, encoding="utf-8").read()
        if "User-agent: *" not in robots_txt:
            bad.append("robots.txt: missing User-agent: *")
        if f"Sitemap: {BASE}/sitemap.xml" not in robots_txt:
            bad.append("robots.txt: missing Sitemap directive")
        for line in robots_txt.splitlines():
            m = re.match(r"^\s*Disallow:\s*(\S+)", line, re.I)
            if m:
                disallows.append(m.group(1))
        for p in PAGES:
            if p.get("unlisted") and p["path"] in disallows:
                bad.append(f"robots.txt: must not disallow unlisted {p['path']} (blocks noindex)")

    seen_titles = {}
    seen_descs = {}
    for loc in locs:
        path = loc[len(BASE):]
        for rule in disallows:
            if rule != "/" and path.startswith(rule):
                bad.append(f"robots.txt: disallows sitemap URL {path} via {rule}")
        f = os.path.join(SITE, path.strip("/"), "index.html")
        if not os.path.exists(f):
            bad.append(f"{path}: in sitemap but no file")
            continue
        t = open(f, encoding="utf-8").read()
        pg = _PageParser()
        pg.feed(t)
        title = pg.title
        desc = pg.meta_name.get("description", "")
        canon = pg.canonical
        if not 10 <= len(title) <= 65:
            bad.append(f"{path}: title is {len(title)} chars")
        if title in seen_titles:
            bad.append(f"{path}: duplicate title with {seen_titles[title]}")
        seen_titles[title] = path
        if not 50 <= len(desc) <= 160:
            bad.append(f"{path}: description is {len(desc)} chars")
        if desc in seen_descs:
            bad.append(f"{path}: duplicate description with {seen_descs[desc]}")
        seen_descs[desc] = path
        if t.count(HOME_TRACKER if path == "/" else TRACKER) != 1:
            bad.append(f"{path}: needs the Analite tracker (site commonshell-dp) exactly once")
        if canon != loc:
            bad.append(f"{path}: canonical {canon!r} != {loc}")
        if pg.headings.count(1) != 1:
            bad.append(f"{path}: needs exactly one h1")
        for prev, cur in zip(pg.headings, pg.headings[1:]):
            if cur > prev + 1:
                bad.append(f"{path}: skipped heading level h{prev} -> h{cur}")
        robots_meta = pg.meta_name.get("robots", "")
        if "noindex" in robots_meta:
            bad.append(f"{path}: noindex")
        elif not robots_meta.startswith("index, follow"):
            bad.append(f"{path}: robots meta {robots_meta!r} should start with 'index, follow'")
        for prop in ("og:type", "og:site_name", "og:title", "og:description", "og:url", "og:image", "og:image:type", "og:image:width", "og:image:height", "og:image:alt"):
            if not pg.meta_prop.get(prop):
                bad.append(f"{path}: no {prop}")
        if pg.meta_prop.get("og:url") and pg.meta_prop.get("og:url") != loc:
            bad.append(f"{path}: og:url {pg.meta_prop.get('og:url')!r} != {loc}")
        for name in ("twitter:card", "twitter:title", "twitter:description", "twitter:image", "twitter:image:alt"):
            if not pg.meta_name.get(name):
                bad.append(f"{path}: no {name}")
        og_img = pg.meta_prop.get("og:image", "")
        og_file = _site_asset(og_img)
        if og_file:
            if not os.path.exists(og_file):
                bad.append(f"{path}: og:image missing on disk ({og_img})")
            elif og_file.endswith(".png"):
                sz = _png_size(og_file)
                want = (pg.meta_prop.get("og:image:width"), pg.meta_prop.get("og:image:height"))
                if not sz or (str(sz[0]), str(sz[1])) != want:
                    bad.append(f"{path}: og:image size {sz} != {want}")
        tw_img = pg.meta_name.get("twitter:image", "")
        tw_file = _site_asset(tw_img)
        if tw_file and not os.path.exists(tw_file):
            bad.append(f"{path}: twitter:image missing on disk ({tw_img})")
        if not pg.jsonld:
            bad.append(f"{path}: no application/ld+json")
        for blob in pg.jsonld:
            try:
                data = json.loads(blob)
            except ValueError as e:
                bad.append(f"{path}: bad JSON-LD ({e})")
                continue
            if data.get("@context") != "https://schema.org":
                bad.append(f"{path}: JSON-LD missing schema.org @context")
            for k, url in _walk_ld_assets(data):
                asset = _site_asset(url)
                if asset and not os.path.exists(asset):
                    bad.append(f"{path}: JSON-LD {k} missing on disk ({url})")
        for img in pg.imgs:
            src = img.get("src", "")
            decorative = img.get("aria-hidden") == "true" and img.get("alt") == ""
            if not decorative and not (img.get("alt") or "").strip():
                bad.append(f"{path}: img {src!r} missing alt")
            w, h = img.get("width", ""), img.get("height", "")
            if not (w.isdigit() and h.isdigit()):
                bad.append(f"{path}: img {src!r} missing numeric width/height")
            asset = _site_asset(src)
            if asset:
                if not os.path.exists(asset):
                    bad.append(f"{path}: img missing on disk ({src})")
                elif asset.endswith(".png") and w.isdigit() and h.isdigit():
                    sz = _png_size(asset)
                    if sz and sz != (int(w), int(h)):
                        bad.append(f"{path}: img {src} attrs {w}x{h} != actual {sz[0]}x{sz[1]}")
    for p in PAGES:
        if p.get("unlisted"):
            if BASE + p["path"] in locs:
                bad.append(f"{p['path']}: unlisted but in sitemap.xml")
            f = os.path.join(SITE, p["path"].strip("/"), "index.html")
            if 'name="robots" content="noindex' not in open(f, encoding="utf-8").read():
                bad.append(f"{p['path']}: unlisted but not noindex")
            for root_dir, _, files in os.walk(SITE):
                for n in files:
                    g = os.path.join(root_dir, n)
                    if n.endswith(".html") and os.path.abspath(g) != os.path.abspath(f) and f'href="{p["path"]}' in open(g, encoding="utf-8").read():
                        bad.append(f"{p['path']}: unlisted but linked from {os.path.relpath(g, SITE)}")
        elif BASE + p["path"] not in locs:
            bad.append(f"{p['path']}: missing from sitemap.xml")
    for b in bad:
        print("SEO:", b)
    print(f"checked {len(locs)} sitemap pages, {len(bad)} problems")
    return not bad


if __name__ == "__main__":
    if "--check" not in sys.argv:
        write()
    sys.exit(0 if check() else 1)
