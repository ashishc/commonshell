#!/bin/sh
# Side-file test for site/research/test-tokens/index.html: verifies SEO metadata,
# ScholarlyArticle + BreadcrumbList JSON-LD, <time>, heading hierarchy, and links.
# Usage: sh site/research/test-tokens/index.test.sh
set -eu
cd "$(dirname "$0")/../../.."
python3 -I - site/research/test-tokens/index.html <<'PY'
import json, sys
from html.parser import HTMLParser

src = open(sys.argv[1], encoding="utf-8").read()
URL = "https://commonshell.com/research/test-tokens/"
GH = "https://github.com/ashishc/commonshell"

class P(HTMLParser):
    def __init__(self):
        super().__init__()
        self.meta_n, self.meta_p, self.canon, self.headings, self.links, self.stack, self.times = {}, {}, "", [], [], [], []
        self._t, self._tp, self._ld, self._ldp, self.lds = False, [], False, [], []
    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag in ("header", "footer", "nav"): self.stack.append(tag)
        if tag == "a": self.links.append((tuple(self.stack), a.get("href", "")))
        elif tag == "time": self.times.append(a.get("datetime", ""))
        elif tag == "title": self._t = True
        elif tag == "meta":
            if a.get("name"): self.meta_n[a["name"].lower()] = a.get("content", "")
            if a.get("property"): self.meta_p[a["property"].lower()] = a.get("content", "")
        elif tag == "link" and a.get("rel", "").lower() == "canonical": self.canon = a.get("href", "")
        elif tag == "script" and a.get("type", "").lower() == "application/ld+json": self._ld, self._ldp = True, []
        elif len(tag) == 2 and tag[0] == "h" and tag[1] in "123456": self.headings.append(int(tag[1]))
    def handle_endtag(self, tag):
        if tag in ("header", "footer", "nav") and self.stack and self.stack[-1] == tag: self.stack.pop()
        if tag == "title": self._t = False
        elif tag == "script" and self._ld:
            self._ld = False
            self.lds.append(json.loads("".join(self._ldp)))
    def handle_data(self, d):
        if self._t: self._tp.append(d)
        elif self._ld: self._ldp.append(d)

p = P(); p.feed(src)
title = "".join(p._tp).strip()
desc = p.meta_n.get("description", "")
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok: fail.append(msg)

check(10 <= len(title) <= 65, f"title length ({len(title)}) in 10..65")
check(50 <= len(desc) <= 160, f"description length ({len(desc)}) in 50..160")
check(p.canon == URL and p.meta_p.get("og:url") == URL, "canonical and og:url match")
check(p.meta_p.get("og:type") == "article" and p.meta_p.get("article:published_time") == "2026-11-24", "article OG metadata set")
check(bool(p.meta_p.get("og:image:alt")) and bool(p.meta_n.get("twitter:image:alt")), "OG and Twitter image alt set")
by_type = {o.get("@type"): o for o in p.lds}
check("ScholarlyArticle" in by_type and by_type["ScholarlyArticle"].get("datePublished") == "2026-11-24", "ScholarlyArticle JSON-LD valid")
check("BreadcrumbList" in by_type, "BreadcrumbList JSON-LD present")
check("2026-11-24" in p.times, "semantic <time datetime=2026-11-24> present")
check(p.headings.count(1) == 1 and all(b <= a + 1 for a, b in zip(p.headings, p.headings[1:])), "clean heading hierarchy")
for target in ("/", "/research/", "/docs/mcp/", GH):
    check(any(h == target and "header" in s and "nav" in s for s, h in p.links), f"header nav links {target}")
    check(any(h == target and "footer" in s for s, h in p.links), f"footer links {target}")
sys.exit(1 if fail else 0)
PY
echo "site/research/test-tokens/index.html: all checks passed"
