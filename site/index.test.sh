#!/bin/sh
# Side-file test for site/index.html (the home page). Static checks of what the
# page must and must not say since the repository went public on 2026-12-09:
# - no link to, or mention of, the unlisted /muse/ page (cs-muse is not public);
# - the GitHub repository is linked from the header nav and the footer;
# - the footer gives ashish@commonshell.com for contact and security reports;
# - phone access is described as an end-to-end encrypted relay that can't read the
#   traffic, never as "no server" or as going straight to the Mac;
# - agent tasks sign in with the user's own Claude login, no separate API key;
# - About leads with the mission ("Commonshell builds tools that support the work
#   you care about"), links Ashish's LinkedIn once (on his name), GitHub for PRs;
# - "bring your own coding agent" appears in the hero and how-it-works;
# - Browser Link runs Selenium .side web tests remotely with live pass/fail;
# - the copy is multi-platform (Mac, Windows, Linux), never "your Mac";
# - the page loads the cookieless Analite tracker (site commonshell-dp) and the
#   privacy section says so; download links send the download_click event
#   (site/analite-downloads.js, tests in site/analite-downloads.test.mjs).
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
E2E = "end-to-end encrypted; the relay can't read it"
check(len(re.findall(re.escape(E2E), text)) >= 4, "one encryption phrase used everywhere: " + E2E)
check(src.count('href="#security"') == 1 and 'id="security"' in src, "links once to the #security detail")
sec_m = re.search(r'id="security".*?</ul>', src, re.S)
check(sec_m is not None and all(w in sec_m.group(0) for w in ("QUIC", "Ed25519", "XChaCha20")), "#security has the QUIC, Ed25519 and XChaCha20 detail")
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
check(any(h == "/browser-link/privacy/" for _, h in p.links), "extension section links to /browser-link/privacy/")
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
           "AI is good at building", "solid tests and a strong foundation", "higher-quality software with maximum token efficiency",
           "build high-quality products", "maximum token efficiency", "sharing knowledge across the team",
           "Suggestions and pull requests for bug fixes are welcome on GitHub",
           "Bring your own coding agent"):
    check(kw in about_ws, f"About section mentions {kw!r}")
mission_m = re.search(r'<p class="mission">(.*?)</p>', about_html, re.S)
first_p = re.search(r"<div class=\"about-body\">\s*(<p\b[^>]*>.*?</p>)", about_html, re.S)
check(mission_m is not None and first_p is not None and first_p.group(1) == mission_m.group(0)
      and "AI is good at building" in mission_m.group(1), "About leads with the mission statement")
check(mission_m is not None and "Commonshell builds tools that support the work you care about." in mission_m.group(1),
      "mission line says Commonshell builds tools that support the work you care about")
check("with maximum token efficiency" in about_ws and "sharing knowledge across the team" in about_ws,
      "About says maximum token efficiency and sharing knowledge across the team")
about_h = re.search(r'<h2 id="about-h">(.*?)</h2>', about_html, re.S)
check(about_h is not None and about_h.group(1) == "Our mission: higher-quality software with maximum token efficiency.",
      "About heading states the mission professionally")
check(not re.search(r"\\bgame\\b", about_ws, re.I), "About uses no casual wording such as \"game\"")
check(about_html.find("determine the quality of what it builds") < about_html.find("Ashish Chaudhari"), "mission comes before the bio line")
check(f'href="{GH}"' in about_html, "About links the GitHub repo for PRs")
LI = "https://www.linkedin.com/in/ashishpc/"
check(f'href="{LI}"' in about_html, "About links Ashish's LinkedIn profile")
check(set(re.findall(r'href="([^"]*linkedin\.com[^"]*)"', src, re.I)) == {LI}, "only Ashish's real LinkedIn URL is linked")
check(src.count(f'href="{LI}"') == 1, "LinkedIn is linked exactly once")
check(re.search(r'<a href="' + re.escape(LI) + r'"[^>]*><strong>Ashish Chaudhari</strong></a>', about_html) is not None,
      "LinkedIn is linked on Ashish's name")
# Bring your own coding agent: hero and how-it-works
how_m = re.search(r'<section[^>]*id="how"[^>]*>(.*?)</section>', src, re.S)
check("Bring your own coding agent" in hero_html, "hero says bring your own coding agent")
check(how_m is not None and "Bring your own coding agent: Commonshell works with the one you already use, Claude Code, Kiro or Antigravity" in how_m.group(1),
      "how-it-works says bring your own coding agent (Claude Code, Kiro or Antigravity)")
# Shared-memory mode caveat (Terminal vs Chat mode): in #how and FAQ, not in hero
MODE_CAVEAT = (
    "Shared memory works in Terminal and Chat mode for Claude Code, Kiro and Antigravity. "
    "Other built-in ACP agents (such as Codex and OpenCode) get shared memory in Chat mode "
    "(choose Chat in Settings → General); in Terminal mode (the default), they run as they do on their own."
)
check("Terminal and Chat mode" not in hero_html, "shared-memory mode caveat is not in the hero")
check(how_m is not None and MODE_CAVEAT in how_m.group(1), "how-it-works states the Terminal vs Chat mode shared-memory caveat")
agents_faq_m = re.search(
    r'<details>\s*<summary>Which coding agents does it work with\?</summary>\s*<p>(.*?)</p>\s*</details>',
    src,
    re.S,
)
check(agents_faq_m is not None and MODE_CAVEAT in agents_faq_m.group(1),
      "visible FAQ 'Which coding agents does it work with?' states the Terminal vs Chat mode shared-memory caveat")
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
plat_m = re.search(r'<p class="note note-gap platforms-line"[^>]*>(.*?)</p>', hero_html, re.S)
plat_text = re.sub(r"<[^>]+>", " ", plat_m.group(1)) if plat_m else ""
check(all(w in plat_text for w in ("Free preview", "macOS", "Windows", "Linux", "build from source")),
      "one hero line gives Free preview, macOS, Windows and Linux (build from source)")
LINUX_DOC = "https://github.com/ashishc/commonshell/blob/main/docs/reference.md#install-linux"
check(sum(1 for _, h in p.links if h == LINUX_DOC) >= 2, "Linux install guide linked from hero and install")
inst_m = re.search(r'<section[^>]*id="install"[^>]*>(.*?)</section>', src, re.S)
check(inst_m is not None and "<h3>Linux</h3>" in inst_m.group(1) and "<h3>Windows (early build)</h3>" in inst_m.group(1),
      "install section covers Windows and Linux")
check("Ctrl+Shift+T" in text, "how-it-works gives the Windows/Linux new-tab shortcut")
check("desktop app" in p.meta_name.get("description", ""), "meta description says desktop, not Mac")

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
    decorative = img.get("aria-hidden") == "true" and img.get("alt") == ""
    check(decorative or bool((img.get("alt") or "").strip()), f"img {src_path} has alt text (or decorative alt=\"\" aria-hidden=\"true\")")
    fp = os.path.join(site_dir, src_path.lstrip("/"))
    sz = png_size(fp) if os.path.isfile(fp) and fp.endswith(".png") else None
    check(sz == (int(img.get("width", 0)), int(img.get("height", 0))), f"img {src_path} width/height match PNG {sz}")
brand_icon = next((i for i in p.imgs if "brand-icon" in i.get("class", "").split()), None)
check(brand_icon is not None and brand_icon.get("src") == "/icon-192.png", "header has .brand-icon using /icon-192.png")
check(brand_icon is not None and brand_icon.get("alt") == "" and brand_icon.get("aria-hidden") == "true", "header .brand-icon is decorative (alt=\"\", aria-hidden=\"true\")")
check(re.search(r'<a class="brand" href="/">\s*<img[^>]*class="brand-icon"[^>]*>\s*<span>Commonshell</span>\s*</a>', src) is not None,
      "header .brand pairs .brand-icon with Commonshell wordmark")
check(re.search(r'\.brand\s*\{[^}]*display:\s*inline-flex[^}]*align-items:\s*center[^}]*gap:\s*10px', src) is not None,
      ".brand aligns icon and wordmark horizontally with gap")
check(re.search(r'\.brand-icon\s*\{[^}]*width:\s*30px[^}]*height:\s*30px', src) is not None,
      ".brand-icon is 30x30px on desktop")
mob440_m = re.search(r'@media\s*\(max-width:\s*440px\)\s*\{(.*?)\n    \}', src, re.S)
mob440 = mob440_m.group(1) if mob440_m else ""
check(".brand-icon { width: 28px; height: 28px; }" in mob440,
      ".brand-icon scales to 28x28px on narrow mobile")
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
incl_a = ans.get("Is Claude Code, Kiro or Antigravity included?", "")
check("separate Anthropic API key" in incl_a, "JSON-LD FAQ mentions no separate API key")
check("Google account for Antigravity" in incl_a and "own Claude login for Claude Code" in incl_a, "JSON-LD FAQ: login per agent (Claude login, Google account for Antigravity)")
agents_a = ans.get("Which coding agents does it work with?", "")
check(all(w in agents_a for w in ("Claude Code, Kiro and Antigravity today", "MCP", "planned", "Google account for Antigravity", "Kiro account for Kiro", MODE_CAVEAT)), "FAQ: which coding agents (Claude Code, Kiro and Antigravity today, Terminal vs Chat mode caveat, MCP, more planned)")
check("made by Commonshell" not in src, "FAQ no longer says 'made by Commonshell'")
diff_a = ans.get("How is it different from Claude Code, Kiro or Antigravity on its own?", "")
check("Kiro" in diff_a and "Antigravity" in diff_a, "FAQ 'how is it different' covers Kiro and Antigravity")
check(list(ans.keys()) == p.faq_qs, "JSON-LD FAQ questions match visible FAQ")
check("Linux" in sw.get("operatingSystem", ""), "JSON-LD operatingSystem includes Linux")
check("Which platforms does it run on?" in ans, "JSON-LD FAQ asks which platforms, not which Macs")

# Bring your own coding agent: head, hero, wording
TITLE = "Commonshell: open-source shared memory for coding agents"
check(title == TITLE and p.meta_prop.get("og:title") == TITLE and p.meta_name.get("twitter:title") == TITLE, "title, og:title and twitter:title lead with Commonshell: open-source shared memory for coding agents")
check(desc.startswith("Commonshell is an open-source desktop app") and all(a in desc for a in ("Claude Code", "Kiro", "Antigravity", "Codex", "shared learning memory")),
      "meta description: brand first, open source, bring your own agent (Claude Code, Kiro, Antigravity, Codex), shared learning memory")
check(p.meta_prop.get("og:description") == desc and p.meta_name.get("twitter:description") == desc, "og/twitter descriptions match the meta description")
# "Common Shell" alternate name: structured data on WebSite/Organization/SoftwareApplication, and one visible mention (FAQ), no stuffing
for t in ("WebSite", "Organization", "SoftwareApplication"):
    check(by_type[t].get("name") == "Commonshell" and by_type[t].get("alternateName") == "Common Shell", f"JSON-LD {t}: name Commonshell, alternateName Common Shell")
body_text = re.sub(r"<[^>]+>", " ", re.sub(r"<(head|script|style)\b.*?</\1>", " ", src, flags=re.S))
check(body_text.count("Common Shell") == 1, f"'Common Shell' appears once in visible text (found {body_text.count('Common Shell')})")
check(ans.get("What is Commonshell?", "").startswith("Commonshell (sometimes written Common Shell) is an open-source"), "FAQ 'What is Commonshell?' gives the Common Shell spelling")
check(by_type["Organization"].get("founder", {}).get("sameAs") == LI, "JSON-LD founder sameAs is the LinkedIn profile linked on the page")
check("aggregateRating" not in src and '"offers"' not in src, "no invented ratings or prices in JSON-LD")
check(not re.search(r"the coding agent that|AI coding agent", src), "Commonshell is not called the coding agent")
check(sw.get("applicationSubCategory") == "Memory for coding agents", "JSON-LD subcategory is memory for coding agents")
eyebrow_m = re.search(r'<p class="eyebrow">(.*?)</p>', hero_html)
check(eyebrow_m is not None and eyebrow_m.group(1) == "Bring your own coding agent · works with Claude Code, Kiro and Antigravity today", "hero eyebrow")
check(lead_text.startswith("Commonshell is an open-source desktop app for Mac, Windows and Linux that gives your coding agent a memory you own.")
      and "Switch agents, say to Antigravity, and your memory comes with you." in lead_text, "hero lead: memory you own, comes with you when you switch")
check(len(lead_text.split()) <= 50 and 'class="lead-2"' not in hero_html, "hero copy is one short paragraph")
check("phone" not in lead_text, "the phone mention is below the hero")
for sec in ("req-h", "install-h", "privacy-h"):
    m = re.search(r'aria-labelledby="' + sec + r'".*?</section>', src, re.S)
    check(m is not None and "Claude Code, Kiro or Antigravity" in m.group(0), f"{sec} says Claude Code, Kiro or Antigravity")
# Order
ids = re.findall(r'\n    <section[^>]*?(?:id="([^"]+)"[^>]*aria-labelledby="[^"]+"|aria-labelledby="([^"]+)")', src)
order = [a or b for a, b in ids]
want = ["proof", "before-after", "how", "benefits", "team-memory", "testing", "browser-link", "features", "privacy-h", "req-h", "install", "faq-h", "about", "download"]
check(order == want, "section order " + "|".join(order))
check('id="extensions"' not in src and "sell it" not in src, "no Extensions section, no 'sell it'")
check(src[src.index("<main"):].count("/img/app-desktop.png") == 1, "the hero screenshot is not reused in What you get")
# Final CTA
fin_m = re.search(r'<section[^>]*id="download"[^>]*>(.*?)</section>', src, re.S)
fin = fin_m.group(1) if fin_m else ""
check("Start your next session with what the last one learned." in fin, "final CTA heading")
check(re.search(r'class="btn btn-primary"[^>]*>Download for macOS</a>', fin) is not None
      and ">Download for Windows</a>" in fin and ">Read the research</a>" in fin, "final CTA: macOS primary, Windows and research secondary")
# Claims
check("Zero repeat lookups" not in src and "(Dec 1, 2026)" not in src and "58 s vs 137 s" not in src, "no unmeasured or dated claims in running text")
check("Others have found the same" in src, "AWS/BBVA figures framed as others' findings")
test_m = re.search(r'<section[^>]*id="testing"[^>]*>(.*?)</section>', src, re.S).group(1)
stats = re.findall(r"<b>(.*?)</b>", test_m)
check(stats[:3] == ["68–82%", "3.8x", "2.4x"], "token stats lead with 68–82%, 3.8x and 2.4x")
check(re.search(r"projection from that one machine, a team of 10", test_m) is not None, "team-of-10 figures are a projection in the caption")
proof_m = re.search(r'aria-labelledby="proof".*?</section>', src, re.S).group(0)
check("Open source, Apache 2.0" in proof_m and "Works with Claude Code, Kiro and Antigravity" in proof_m and "Selenium" not in proof_m, "facts bar")
check("in one tray" not in src and "compaction" not in src, "plain language in Features")
check(any(h == "#download" and "nav" in s_ for s_, h in p.links) and any(h == "#about" and "nav" in s_ for s_, h in p.links), "nav has Download and About")
check(re.search(r"Docker \(optional\)</strong><span>Adds the memory graph", src) is not None, "Docker tile says what the graph adds")
check(re.search(r"Run web tests remotely, in one Chrome tab you approve\.", src) is not None, "Browser Link heading")
check("unpacked extension" in ext_text, "Browser Link says plainly it is an unpacked install")
check("Local-first: your learnings live on your computer, and you choose what syncs to your team, end-to-end encrypted" in text, "privacy claim")
# Mobile hero button layout checks
mob_css_m = re.search(r'@media\s*\(max-width:\s*640px\)\s*\{(.*?)\n    \}', src, re.S)
mob_css = mob_css_m.group(1) if mob_css_m else ""
check(".actions" in mob_css and "flex-direction: column" in mob_css and "align-items: stretch" in mob_css,
      "mobile CSS stacks .actions vertically and stretches to full width")
check(".actions .btn" in mob_css and "width: 100%" in mob_css and "text-align: center" in mob_css,
      "mobile CSS makes .actions .btn full width and centered")
hero_btns = re.findall(r'<a class="(btn[^"]*)"[^>]*>([^<]+)</a>', hero_html)
check(hero_btns == [
    ("btn btn-primary", "Download for macOS"),
    ("btn btn-ghost", "Download for Windows"),
    ("btn btn-ghost", "See how it works"),
], "hero action buttons: macOS primary, Windows and See how it works ghost")
check(src.count('<script id="analite-script" defer src="https://app.analite.dev/tracker.js" data-site-id="commonshell-dp"></script>') == 1,
      "loads the Analite tracker once, site commonshell-dp")
check(re.search(r"This website counts page views and clicks on its download buttons with <a[^>]*>Analite</a>, without cookies or any personal data", src) is not None,
      "privacy section says the site counts page views and download clicks without cookies or personal data")
check(src.count('<script defer src="/analite-uid.js"></script><script defer src="/analite-downloads.js"></script><script id="analite-script"') == 1,
      "loads analite-uid.js, then analite-downloads.js (download_click events), just before the tracker")
check("keeps a random ID in your browser's local storage, made from nothing about you and replaced every 90 days. It is never set if your browser sends Global Privacy Control or Do Not Track" in src,
      "privacy section says what the anonymous visitor ID is, how long it lasts and how to avoid it")
sys.exit(1 if fail else 0)
PY
echo "site/index.html: all checks passed"
