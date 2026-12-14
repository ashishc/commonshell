#!/bin/sh
# Side-file test for site/sitemap.xml (and robots.txt reference): verifies valid
# Sitemaps 0.9 XML, ISO lastmod dates, all listed pages exist, unlisted /muse/
# is excluded, and robots.txt points to this sitemap.
# Usage: sh site/sitemap.test.sh
set -eu
cd "$(dirname "$0")/.."
python3 -I - site/sitemap.xml site/robots.txt <<'PY'
import os, re, sys
import xml.etree.ElementTree as ET

sm_path, rb_path = sys.argv[1], sys.argv[2]
site_dir = os.path.dirname(os.path.abspath(sm_path))
BASE = "https://commonshell.com"
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)

root = ET.fromstring(open(sm_path, encoding="utf-8").read())
ns = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}
urls = root.findall("s:url", ns)
locs = [u.find("s:loc", ns).text.strip() for u in urls]
want = [
    BASE + "/",
    BASE + "/research/",
    BASE + "/research/test-tokens/",
    BASE + "/research/memory-for-agents/",
    BASE + "/docs/mcp/",
    BASE + "/browser-link/privacy/",
]
check(locs == want, f"sitemap lists the 6 public pages ({len(locs)} found)")
check(BASE + "/muse/" not in locs, "unlisted /muse/ is excluded from sitemap")
for u in urls:
    loc = u.find("s:loc", ns).text.strip()
    lm = (u.find("s:lastmod", ns).text or "").strip()
    check(bool(re.fullmatch(r"\d{4}-\d{2}-\d{2}", lm)), f"{loc} has ISO lastmod ({lm})")
    rel = loc[len(BASE):].strip("/")
    f = os.path.join(site_dir, rel, "index.html") if rel else os.path.join(site_dir, "index.html")
    check(os.path.isfile(f), f"{loc} maps to an existing HTML file")

rb = open(rb_path, encoding="utf-8").read()
check("User-agent: *" in rb, "robots.txt has User-agent: *")
check(f"Sitemap: {BASE}/sitemap.xml" in rb, "robots.txt points to sitemap.xml")
check("Disallow: /*.test." in rb, "robots.txt disallows *.test.* scripts")
check("Disallow: /muse/" not in rb, "robots.txt does not block /muse/ so noindex is seen")
sys.exit(1 if fail else 0)
PY
echo "site/sitemap.xml: all checks passed"
