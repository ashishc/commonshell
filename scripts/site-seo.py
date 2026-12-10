#!/usr/bin/env python3
"""Write the SEO head (title, description, canonical, Open Graph, Twitter, JSON-LD)
of commonshell.com's subpages, and check every page in the sitemap.

Run from the repo root after editing or regenerating a page:
    python3 -I scripts/site-seo.py          # rewrite heads, then check
    python3 -I scripts/site-seo.py --check  # check only (exit 1 on problems)

The head block between the viewport meta and <style> is replaced, so the
script is safe to run again. The home page keeps its own hand-written head.
"""
import html, json, os, re, sys

SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "site")
BASE = "https://commonshell.com"
IMG = BASE + "/og/commonshell.png"
ORG = {"@type": "Organization", "name": "Commonshell", "url": BASE + "/", "logo": BASE + "/icon-192.png"}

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
        "desc": "What published work says about persistent memory for AI agents, what Commonshell has measured so far, and the experiment we are running next.",
        "type": "article",
        "published": "2026-11-14",
        "crumbs": [("Research", "/research/"), ("Does memory help coding agents work faster?", "/research/memory-for-agents/")],
        "ld": {
            "@type": "Article",
            "headline": "Does memory help coding agents work faster?",
            "description": "What published work says about persistent memory for AI agents, what Commonshell has measured so far, and the experiment we are running next.",
            "datePublished": "2026-11-14",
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
        '<meta property="og:image:width" content="1200">',
        '<meta property="og:image:height" content="630">',
        '<meta property="og:locale" content="en_US">',
    ]
    if p.get("published"):
        lines.append(f'<meta property="article:published_time" content="{p["published"]}">')
    lines += [
        '<meta name="twitter:card" content="summary_large_image">',
        f'<meta name="twitter:title" content="{a(p["title"])}">',
        f'<meta name="twitter:description" content="{a(desc)}">',
        f'<meta name="twitter:image" content="{IMG}">',
        '<script type="application/ld+json">' + json.dumps(ld, ensure_ascii=False) + "</script>",
        '<script type="application/ld+json">' + json.dumps(bc, ensure_ascii=False) + "</script>",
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


def check():
    bad = []
    locs = re.findall(r"<loc>([^<]+)</loc>", open(os.path.join(SITE, "sitemap.xml")).read())
    for loc in locs:
        path = loc[len(BASE):]
        f = os.path.join(SITE, path.strip("/"), "index.html")
        if not os.path.exists(f):
            bad.append(f"{path}: in sitemap but no file")
            continue
        t = open(f).read()
        title = html.unescape((re.search(r"<title>([^<]*)</title>", t) or [None, ""])[1])
        desc = html.unescape((re.search(r'<meta name="description" content="([^"]*)"', t) or [None, ""])[1])
        canon = (re.search(r'<link rel="canonical" href="([^"]*)"', t) or [None, ""])[1]
        if not 10 <= len(title) <= 65:
            bad.append(f"{path}: title is {len(title)} chars")
        if not 50 <= len(desc) <= 160:
            bad.append(f"{path}: description is {len(desc)} chars")
        if canon != loc:
            bad.append(f"{path}: canonical {canon!r} != {loc}")
        if len(re.findall(r"<h1[ >]", t)) != 1:
            bad.append(f"{path}: needs exactly one h1")
        for need in ("og:title", "og:image", "twitter:card", "application/ld+json"):
            if need not in t:
                bad.append(f"{path}: no {need}")
        for blob in re.findall(r'<script type="application/ld\+json">(.*?)</script>', t, re.S):
            try:
                json.loads(blob)
            except ValueError as e:
                bad.append(f"{path}: bad JSON-LD ({e})")
        if 'name="robots" content="noindex' in t:
            bad.append(f"{path}: noindex")
    for p in PAGES:
        if p.get("unlisted"):
            if BASE + p["path"] in locs:
                bad.append(f"{p['path']}: unlisted but in sitemap.xml")
            f = os.path.join(SITE, p["path"].strip("/"), "index.html")
            if 'name="robots" content="noindex' not in open(f).read():
                bad.append(f"{p['path']}: unlisted but not noindex")
            for root, _, files in os.walk(SITE):
                for n in files:
                    g = os.path.join(root, n)
                    if n.endswith(".html") and os.path.abspath(g) != os.path.abspath(f) and f'href="{p["path"]}' in open(g).read():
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
