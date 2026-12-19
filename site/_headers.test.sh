#!/bin/sh
# Side-file test for site/_headers (Cloudflare Pages response headers): the
# Pages hostnames (commonshell.pages.dev and its preview/version subdomains) and
# www.commonshell.com send X-Robots-Tag: noindex so only https://commonshell.com/
# is indexed, while the canonical host itself never gets a noindex rule.
# Usage: sh site/_headers.test.sh
set -eu
cd "$(dirname "$0")/.."
python3 -I - site/_headers <<'PY'
import re, sys
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)

rules, cur = {}, None
for n, line in enumerate(open(sys.argv[1], encoding="utf-8"), 1):
    check(len(line.rstrip("\n")) <= 2000, f"line {n} within Cloudflare's 2,000 character limit")
    if not line.strip() or line.lstrip().startswith("#"):
        continue
    if not line[0].isspace():
        cur = line.strip()
        rules.setdefault(cur, [])
    else:
        check(cur is not None, f"line {n}: header belongs to a URL rule")
        rules[cur].append(line.strip())

check(len(rules) <= 100, "at most 100 header rules")
for host in ("https://commonshell.pages.dev/*", "https://:version.commonshell.pages.dev/*", "https://www.commonshell.com/*"):
    check("X-Robots-Tag: noindex" in rules.get(host, []), f"{host} sends X-Robots-Tag: noindex")
for url, hdrs in rules.items():
    check(url.startswith("https://") and not re.search(r"https://[^/]*:\d", url), f"{url}: absolute https URL without a port")
    if any("noindex" in h for h in hdrs):
        check(not re.match(r"^(/|https://commonshell\.com/)", url), f"{url}: noindex never applies to the canonical host commonshell.com")
if fail:
    print(f"site/_headers: {len(fail)} check(s) failed")
    sys.exit(1)
print("site/_headers: all checks passed")
PY
