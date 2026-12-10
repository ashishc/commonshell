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
import json, re, sys
from html.parser import HTMLParser

src = open(sys.argv[1], encoding="utf-8").read()
GH = "https://github.com/ashishc/commonshell"
MAIL = "mailto:ashish@commonshell.com"

class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.stack, self.links = [], []
    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag in ("header", "footer", "nav"):
            self.stack.append(tag)
        if tag == "a":
            self.links.append((tuple(self.stack), a.get("href", "")))
    def handle_endtag(self, tag):
        if tag in ("header", "footer", "nav") and self.stack and self.stack[-1] == tag:
            self.stack.pop()

p = Links()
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
# The JSON-LD must still parse and agree with the visible FAQ.
ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', src, re.S).group(1))
faq = next(g for g in ld["@graph"] if g["@type"] == "FAQPage")
ans = {q["name"]: q["acceptedAnswer"]["text"] for q in faq["mainEntity"]}
check("separate Anthropic API key" in ans.get("Is Claude Code included?", ""), "JSON-LD FAQ mentions no separate API key")
sw = next(g for g in ld["@graph"] if g["@type"] == "SoftwareApplication")
check(not any(false.search(f) for f in sw["featureList"]), "JSON-LD feature list makes no false claim")
sys.exit(1 if fail else 0)
PY
echo "site/index.html: all checks passed"
