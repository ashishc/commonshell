#!/bin/sh
# Side-file test for site/muse/index.html: verifies the unlisted page stays
# noindex, nofollow with valid head metadata and is excluded from sitemap.xml.
# Usage: sh site/muse/index.test.sh
set -eu
cd "$(dirname "$0")/../.."
python3 -I - site/muse/index.html site/sitemap.xml <<'PY'
import json, sys
from html.parser import HTMLParser

src = open(sys.argv[1], encoding="utf-8").read()
sm = open(sys.argv[2], encoding="utf-8").read()
URL = "https://commonshell.com/muse/"

class P(HTMLParser):
    def __init__(self):
        super().__init__()
        self.meta_n, self.meta_p, self.canon = {}, {}, ""
        self._ld, self._ldp, self.lds = False, [], []
    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "meta":
            if a.get("name"): self.meta_n[a["name"].lower()] = a.get("content", "")
            if a.get("property"): self.meta_p[a["property"].lower()] = a.get("content", "")
        elif tag == "link" and a.get("rel", "").lower() == "canonical": self.canon = a.get("href", "")
        elif tag == "script" and a.get("type", "").lower() == "application/ld+json": self._ld, self._ldp = True, []
    def handle_endtag(self, tag):
        if tag == "script" and self._ld:
            self._ld = False
            self.lds.append(json.loads("".join(self._ldp)))
    def handle_data(self, d):
        if self._ld: self._ldp.append(d)

p = P(); p.feed(src)
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok: fail.append(msg)

check(p.meta_n.get("robots") == "noindex, nofollow", "robots is noindex, nofollow")
check(URL not in sm, "/muse/ is not in sitemap.xml")
check(p.canon == URL and p.meta_p.get("og:url") == URL, "canonical and og:url match")
check(bool(p.meta_p.get("og:image:alt")) and bool(p.meta_n.get("twitter:image:alt")), "OG and Twitter image alt set")
types = [o.get("@type") for o in p.lds]
check("SoftwareApplication" in types and "BreadcrumbList" in types, f"JSON-LD types present ({types})")
sys.exit(1 if fail else 0)
PY
echo "site/muse/index.html: all checks passed"
