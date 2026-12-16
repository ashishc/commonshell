#!/bin/sh
# Side-file test for site/browser-link/privacy/index.html: checks SEO head,
# structure, accurate Browser Link privacy statements, Apache 2.0, contact
# email, and absence of false privacy claims.
# Usage: sh site/browser-link/privacy/index.test.sh
set -eu
cd "$(dirname "$0")/../../.."
python3 -I - site/browser-link/privacy/index.html <<'PY'
import json, re, sys
from html.parser import HTMLParser

src = open(sys.argv[1], encoding="utf-8").read()
text = re.sub(r"<[^>]+>", " ", src)
ws = re.sub(r"\s+", " ", text)
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)

class P(HTMLParser):
    def __init__(self):
        super().__init__()
        self.meta_name, self.meta_prop, self.links, self.headings = {}, {}, [], []
        self.canonical, self._in_t, self._t = "", False, []
        self._in_ld, self._ld, self.lds = False, [], []
    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "a": self.links.append(a.get("href", ""))
        elif tag == "title": self._in_t = True
        elif tag == "meta":
            if a.get("name"): self.meta_name[a["name"].lower()] = a.get("content", "")
            if a.get("property"): self.meta_prop[a["property"].lower()] = a.get("content", "")
        elif tag == "link" and a.get("rel", "").lower() == "canonical":
            self.canonical = a.get("href", "")
        elif len(tag) == 2 and tag[0] == "h" and tag[1] in "123456":
            self.headings.append(int(tag[1]))
        elif tag == "script" and a.get("type") == "application/ld+json":
            self._in_ld, self._ld = True, []
    def handle_endtag(self, tag):
        if tag == "title": self._in_t = False
        elif tag == "script" and self._in_ld:
            self._in_ld = False
            self.lds.append(json.loads("".join(self._ld)))
    def handle_data(self, d):
        if self._in_t: self._t.append(d)
        if self._in_ld: self._ld.append(d)

p = P()
p.feed(src)

URL = "https://commonshell.com/browser-link/privacy/"
GH = "https://github.com/ashishc/commonshell"
EXT_GH = GH + "/tree/main/apps/browser-extension"

title = "".join(p._t).strip()
desc = p.meta_name.get("description", "")
check(10 <= len(title) <= 65, f"title length ({len(title)}) is 10..65")
check(50 <= len(desc) <= 160, f"meta description length ({len(desc)}) is 50..160")
check(p.canonical == URL, f"canonical is {URL}")
check(p.meta_prop.get("og:url") == URL, "og:url matches canonical")
check(p.meta_name.get("robots", "").startswith("index, follow"), "robots allows indexing")
check(p.headings.count(1) == 1, "exactly one h1")
check(all(b <= a + 1 for a, b in zip(p.headings, p.headings[1:])), "no skipped heading levels")
types = {o.get("@type") for o in p.lds}
check({"WebPage", "BreadcrumbList"}.issubset(types), "JSON-LD has WebPage and BreadcrumbList")

for target in ("/", "/research/", "/docs/mcp/", GH, EXT_GH, "mailto:ashish@commonshell.com"):
    check(target in p.links, f"links to {target}")

for phrase in (
    "One paired tab per session",
    "end-to-end encrypted",
    "QUIC",
    "TLS 1.3",
    "iroh",
    "ciphertext",
    "Apache 2.0",
    "No ads",
    "off by default",
    "${PASSWORD}",
    "chrome.storage.local",
    "About → Privacy",
    "app.analite.dev",
    "ashish@commonshell.com",
):
    check(phrase in ws, f"states {phrase!r}")

for stale in (
    "approval page",
    "click Allow",
    "Over SSH",
    "com.commonshell.browser_link",
    "Access → Privacy",
    "Allowed sites",
):
    check(stale not in ws, f"does not mention removed v0.5 feature {stale!r}")

false = re.compile(r"no " + r"server|straight (to|between)|no commonshell " + r"server in between", re.I)
check(not false.search(ws), "no false privacy claim")
check(not re.search(r"sovrn|openaloud", ws, re.I), "no Sovrn or OpenAloud mentions")

# The page loads the cookieless Analite tracker (site commonshell-dp), so it must say so.
check("This web page counts views with Analite, without cookies" in src, "says how this web page counts views")
check("local storage or any ID" not in src, "no longer claims the page uses no local storage or ID")
check("keeps a random ID in your browser's local storage for commonshell.com, made from nothing about you and replaced every 90 days" in src,
      "says what the anonymous visitor ID is and how long it lasts")
sys.exit(1 if fail else 0)
PY
echo "site/browser-link/privacy/index.html: all checks passed"
