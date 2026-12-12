#!/bin/sh
# Side-file test for site/index.html (the home page). Static checks of what the
# page must and must not say since the repository went public on 2026-12-09:
# - no link to, or mention of, the unlisted /muse/ page (cs-muse is not public);
# - the GitHub repository is linked from the header nav and the footer;
# - the footer gives ashish@commonshell.com for contact and security reports;
# - phone access is described as an end-to-end encrypted relay that can't read the
#   traffic, never as "no server" or as going straight to the Mac;
# - agent tasks sign in with the user's own Claude login, no separate API key.
# The rendered page is checked by tests/commonshell/site-contact.side.
# Usage: sh site/index.test.sh
set -eu
cd "$(dirname "$0")/.."
python3 -I - site/index.html <<'PY'
import json, os, re, struct, sys
from html.parser import HTMLParser

src = open(sys.argv[1], encoding="utf-8").read()
site_dir = os.path.dirname(os.path.abspath(sys.argv[1]))
GH = "https://github.com/ashishc/commonshell"
MAIL = "mailto:ashish@commonshell.com"

class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.stack, self.links = [], []
        self.meta_name, self.meta_prop = {}, {}
        self.canonical = ""
        self.headings = []
        self.imgs = []
        self.faq_qs = []
        self._in_title, self._title = False, []
        self._in_summary, self._summary = False, []
    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag in ("header", "footer", "nav"):
            self.stack.append(tag)
        if tag == "a":
            self.links.append((tuple(self.stack), a.get("href", "")))
        if tag == "title":
            self._in_title = True
        elif tag == "meta":
            if a.get("name"):
                self.meta_name[a["name"].lower()] = a.get("content", "")
            if a.get("property"):
                self.meta_prop[a["property"].lower()] = a.get("content", "")
        elif tag == "link" and a.get("rel", "").lower() == "canonical":
            self.canonical = a.get("href", "")
        elif len(tag) == 2 and tag[0] == "h" and tag[1] in "123456":
            self.headings.append(int(tag[1]))
        elif tag == "img":
            self.imgs.append(a)
        elif tag == "summary":
            self._in_summary, self._summary = True, []
    def handle_endtag(self, tag):
        if tag in ("header", "footer", "nav") and self.stack and self.stack[-1] == tag:
            self.stack.pop()
        if tag == "title":
            self._in_title = False
        elif tag == "summary" and self._in_summary:
            self._in_summary = False
            self.faq_qs.append("".join(self._summary).strip())
    def handle_data(self, data):
        if self._in_title:
            self._title.append(data)
        if self._in_summary:
            self._summary.append(data)

p = Page()
p.feed(src)
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)

text = re.sub(r"<[^>]+>", " ", src)
hrefs = [h for _, h in p.links]
check(not any("/muse" in h for h in hrefs), "no link to /muse/")
check(not re.search(r"cs-muse|\bmuse\b", src, re.I), "no mention of cs-muse")
check(any(h == GH and "header" in s and "nav" in s for s, h in p.links), "GitHub repo linked in the header nav")
check(any(h == GH and "footer" in s for s, h in p.links), "GitHub repo linked in the footer")
check(any(h == MAIL and "footer" in s for s, h in p.links), "contact email linked in the footer")
check(re.search(r"Contact and security reports:\s*<a href=\"mailto:ashish@commonshell\.com\">", src) is not None,
      "the email is labelled for contact and security reports")
false = re.compile(r"no server|there is no server|straight (to|between)|directly to your mac|connects? directly", re.I)
check(not false.search(text), "no 'no server' or 'straight to the Mac' claim")
check(len(re.findall(r"end-to-end encrypted relay", text)) >= 2, "phone access described as an end-to-end encrypted relay")
check(re.search(r"relay[^.]*can't read", text) is not None, "says the relay can't read the traffic")
check(re.search(r"own Claude login[^.]*\.[^.]*separate Anthropic API key|own Claude login[^.]*separate Anthropic API key", text) is not None,
      "agent tasks use the user's own Claude login, no separate API key")

# Hero open-source prominence checks
hero_m = re.search(r'<div class="wrap hero">(.*?)<section\b', src, re.S)
check(hero_m is not None, "has .hero block")
hero_html = hero_m.group(1) if hero_m else ""
badge_m = re.search(r'<a[^>]*class="oss-badge"[^>]*href="([^"]+)"[^>]*>(.*?)</a>', hero_html, re.S)
check(badge_m is not None, "hero has .oss-badge link")
check(badge_m is not None and badge_m.group(1) == GH, "hero .oss-badge links to GitHub repo")
badge_text = re.sub(r"<[^>]+>", " ", badge_m.group(2)) if badge_m else ""
check(re.search(r"Open source", badge_text) is not None and "Apache 2.0" in badge_text,
      "hero .oss-badge reads Open source and Apache 2.0")
lead_m = re.search(r'<p class="lead">(.*?)</p>', hero_html, re.S)
lead_text = re.sub(r"<[^>]+>", " ", lead_m.group(1)) if lead_m else ""
check(re.search(r"open-source", lead_text, re.I) is not None, "hero lead mentions open-source")
check("<strong>Open source</strong>" in src, "existing Open source feature tile kept")

# Browser Link Chrome extension section checks
EXT_GH = "https://github.com/ashishc/commonshell/tree/main/apps/browser-extension"
ext_m = re.search(r'<section[^>]*id="browser-link"[^>]*>(.*?)</section>', src, re.S)
check(ext_m is not None, "has #browser-link section")
ext_text = re.sub(r"<[^>]+>", " ", ext_m.group(1)) if ext_m else ""
check("Commonshell Browser Link" in ext_text, "extension section names Commonshell Browser Link")
check(re.search(r"Chrome extension", ext_text, re.I) is not None, "extension section says Chrome extension")
for kw in ("navigate", "click", "type", "screenshot", "record", "end-to-end encrypted", ".side", "pass/fail", "open source"):
    check(re.search(re.escape(kw), ext_text, re.I) is not None, f"extension section mentions {kw!r}")
check(any(h == EXT_GH for _, h in p.links), "extension links to apps/browser-extension on GitHub")
check("Get it from GitHub" in ext_text, "extension wording says Get it from GitHub")
check(not re.search(r"chromewebstore\.google\.com|chrome\.google\.com/webstore", src, re.I),
      "no invented Chrome Web Store link")

# About section checks
about_m = re.search(r'<section[^>]*id="about"[^>]*>(.*?)</section>', src, re.S)
check(about_m is not None, "has #about section")
about_text = re.sub(r"<[^>]+>", " ", about_m.group(1)) if about_m else ""
for kw in ("Ashish Chaudhari", "Austin, Texas", "software engineer", "AI", "Commonshell", "tests that must pass", "privacy by design", "no hosted API", "OpenAloud"):
    check(kw in about_text, f"About section mentions {kw!r}")
check(any(h in ("https://openaloud.com/", "https://openaloud.com") for _, h in p.links), "About links to openaloud.com")
check(len(re.findall(r"OpenAloud", about_text)) == 1, "About mentions OpenAloud once")
check(not re.search(r"\b(visa|green card|h-?1b|salary|compensation|wife|husband|kids|children)\b", about_text, re.I),
      "About contains no sensitive personal details")

# SEO metadata checks
title = "".join(p._title).strip()
desc = p.meta_name.get("description", "")
check(10 <= len(title) <= 65, f"title length ({len(title)}) is 10..65")
check(50 <= len(desc) <= 160, f"meta description length ({len(desc)}) is 50..160")
check("keywords" not in p.meta_name, "no obsolete meta keywords tag")
check(p.canonical == "https://commonshell.com/", "canonical URL is https://commonshell.com/")
check(p.meta_name.get("robots", "").startswith("index, follow"), "robots meta allows indexing")
for prop in ("og:type", "og:site_name", "og:title", "og:description", "og:url", "og:image", "og:image:type", "og:image:width", "og:image:height", "og:image:alt"):
    check(bool(p.meta_prop.get(prop)), f"has {prop}")
check(p.meta_prop.get("og:url") == p.canonical, "og:url matches canonical")
for name in ("twitter:card", "twitter:title", "twitter:description", "twitter:image", "twitter:image:alt"):
    check(bool(p.meta_name.get(name)), f"has {name}")
check(p.meta_name.get("twitter:card") == "summary_large_image", "twitter:card is summary_large_image")

# Heading hierarchy & image attributes
check(p.headings.count(1) == 1, "exactly one h1")
check(all(b <= a + 1 for a, b in zip(p.headings, p.headings[1:])), "no skipped heading levels")
def png_size(path):
    hdr = open(path, "rb").read(24)
    return struct.unpack(">II", hdr[16:24]) if hdr[:8] == b"\x89PNG\r\n\x1a\n" else None
og_png = os.path.join(site_dir, "og", "commonshell.png")
check(os.path.isfile(og_png) and png_size(og_png) == (1200, 630), "og/commonshell.png exists and is 1200x630")
for img in p.imgs:
    src_path = img.get("src", "")
    check(bool((img.get("alt") or "").strip()), f"img {src_path} has alt text")
    fp = os.path.join(site_dir, src_path.lstrip("/"))
    sz = png_size(fp) if os.path.isfile(fp) and fp.endswith(".png") else None
    check(sz == (int(img.get("width", 0)), int(img.get("height", 0))), f"img {src_path} width/height match PNG {sz}")
hero_mac = next((i for i in p.imgs if "shot-mac" in i.get("class", "")), {})
check(hero_mac.get("fetchpriority") == "high", "hero LCP image has fetchpriority=high")

# JSON-LD structured data checks
ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', src, re.S).group(1))
by_type = {g["@type"]: g for g in ld["@graph"]}
for t in ("WebSite", "SoftwareApplication", "Organization", "FAQPage"):
    check(t in by_type, f"JSON-LD @graph includes {t}")
org = by_type["Organization"]
check(GH in org.get("sameAs", []), "JSON-LD Organization links GitHub in sameAs")
check(org.get("email") == MAIL, "JSON-LD Organization has contact email")
check((org.get("founder") or {}).get("name") == "Ashish Chaudhari", "JSON-LD Organization names founder Ashish Chaudhari")
sw = by_type["SoftwareApplication"]
check(bool(sw.get("softwareVersion")) and bool(sw.get("license")) and bool(sw.get("image")), "JSON-LD SoftwareApplication has version, license, image")
check(any("Browser Link" in f for f in sw["featureList"]), "JSON-LD SoftwareApplication featureList includes Browser Link")
check(not any(false.search(f) for f in sw["featureList"]), "JSON-LD feature list makes no false claim")
faq = by_type["FAQPage"]
ans = {q["name"]: q["acceptedAnswer"]["text"] for q in faq["mainEntity"]}
check("separate Anthropic API key" in ans.get("Is Claude Code included?", ""), "JSON-LD FAQ mentions no separate API key")
check(list(ans.keys()) == p.faq_qs, "JSON-LD FAQ questions match visible FAQ")
sys.exit(1 if fail else 0)
PY
echo "site/index.html: all checks passed"
