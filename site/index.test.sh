#!/bin/sh
# Side-file test for site/index.html (the home page). Static checks of what the
# page must and must not say since the repository went public on 2026-12-09:
# - no link to, or mention of, the unlisted /muse/ page (cs-muse is not public);
# - the GitHub repository is linked from the header nav and the footer;
# - the footer gives ashish@commonshell.com for contact and security reports;
# - phone access is described as an end-to-end encrypted relay that can't read the
#   traffic, never as "no server" or as going straight to the Mac;
# - agent tasks sign in with the user's own Claude login, no separate API key;
# - About leads with the mission ("for building the tools to support what you
#   care for"), links Ashish's LinkedIn for suggestions and GitHub for PRs;
# - "bring your own coding agent" appears in the hero and how-it-works;
# - Browser Link runs Selenium .side web tests remotely with live pass/fail;
# - the copy is multi-platform (Mac, Windows, Linux), never "your Mac".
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
about_html = about_m.group(1) if about_m else ""
about_ws = re.sub(r"\s+", " ", about_text)
for kw in ("Ashish Chaudhari", "Austin, Texas", "software engineer", "Commonshell", "OpenAloud",
           "AI is good at building", "solid tests and a strong foundation", "raise the quality game",
           "build high-quality products", "burning fewer tokens", "sharing knowledge across the team",
           "Suggestions are welcome on LinkedIn", "pull requests for bug fixes are welcome on GitHub",
           "Bring your own coding agent"):
    check(kw in about_ws, f"About section mentions {kw!r}")
mission_m = re.search(r'<p class="mission">(.*?)</p>', about_html, re.S)
first_p = re.search(r"<div class=\"about-body\">\s*(<p\b[^>]*>.*?</p>)", about_html, re.S)
check(mission_m is not None and first_p is not None and first_p.group(1) == mission_m.group(0)
      and "AI is good at building" in mission_m.group(1), "About leads with the mission statement")
check(mission_m is not None and "for building the tools to support what you care for." in mission_m.group(1),
      "mission line says Commonshell exists for building the tools to support what you care for")
check("burning fewer tokens" in about_ws and "sharing knowledge across the team" in about_ws,
      "About says fewer tokens and sharing knowledge across the team")
check(about_html.find("raise the quality game") < about_html.find("Ashish Chaudhari"), "mission comes before the bio line")
check(f'href="{GH}"' in about_html, "About links the GitHub repo for PRs")
LI = "https://www.linkedin.com/in/ashishpc/"
check(f'href="{LI}"' in about_html, "About links Ashish's LinkedIn profile")
check(set(re.findall(r'href="([^"]*linkedin\.com[^"]*)"', src, re.I)) == {LI}, "only Ashish's real LinkedIn URL is linked")
check(re.search(r'<a href="' + re.escape(LI) + r'"[^>]*>on LinkedIn</a>', about_html) is not None,
      "About invites suggestions on LinkedIn with a link")
# Bring your own coding agent: hero and how-it-works
how_m = re.search(r'<section[^>]*id="how"[^>]*>(.*?)</section>', src, re.S)
check("Bring your own coding agent" in hero_html, "hero says bring your own coding agent")
check(how_m is not None and "Bring your own coding agent: Commonshell works with the one you already use, Claude Code or Kiro" in how_m.group(1),
      "how-it-works says bring your own coding agent (Claude Code or Kiro)")
check(any(h in ("https://openaloud.com/", "https://openaloud.com") for _, h in p.links), "About links to openaloud.com")
check(len(re.findall(r"OpenAloud", about_text)) == 1, "About mentions OpenAloud once")
check(not re.search(r"\b(visa|green card|h-?1b|salary|compensation|wife|husband|kids|children)\b", about_text, re.I),
      "About contains no sensitive personal details")

# Browser Link: remote test runs
check(re.search(r"run Selenium <code>\.side</code> web tests remotely", ext_m.group(1) if ext_m else "") is not None,
      "Browser Link says it runs Selenium .side web tests remotely")
check(re.search(r"remotely, from anywhere", ext_text) is not None, "Browser Link says tests run from anywhere")
check(re.search(r"remotely", re.search(r'<h2[^>]*id="browser-link-h"[^>]*>(.*?)</h2>', src, re.S).group(1)) is not None,
      "Browser Link heading mentions running tests remotely")

# Multi-platform, not Mac-only
check(not re.search(r"\b(your|the) Mac\b", text), "no 'your Mac' / 'the Mac' wording that reads as Mac-only")
check(not re.search(r"Linux is not supported", src), "does not say Linux is unsupported")
check("desktop app for Mac, Windows and Linux" in hero_html, "hero lead says Mac, Windows and Linux")
plat_m = re.search(r'<ul class="platforms"[^>]*>(.*?)</ul>', hero_html, re.S)
plat_text = re.sub(r"<[^>]+>", " ", plat_m.group(1)) if plat_m else ""
check(all(w in plat_text for w in ("macOS", "Windows", "Linux")), "hero platform list names macOS, Windows and Linux")
LINUX_DOC = "https://github.com/ashishc/commonshell/blob/main/docs/reference.md#install-linux"
check(sum(1 for _, h in p.links if h == LINUX_DOC) >= 2, "Linux install guide linked from hero and install")
inst_m = re.search(r'<section[^>]*id="install"[^>]*>(.*?)</section>', src, re.S)
check(inst_m is not None and "<h3>Linux</h3>" in inst_m.group(1) and "<h3>Windows (early build)</h3>" in inst_m.group(1),
      "install section covers Windows and Linux")
check("Ctrl+Shift+T" in text, "how-it-works gives the Windows/Linux new-tab shortcut")
check("on your desktop" in p.meta_name.get("description", ""), "meta description says desktop, not Mac")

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
check("Linux" in sw.get("operatingSystem", ""), "JSON-LD operatingSystem includes Linux")
check("Which platforms does it run on?" in ans, "JSON-LD FAQ asks which platforms, not which Macs")
sys.exit(1 if fail else 0)
PY
echo "site/index.html: all checks passed"
