#!/usr/bin/env python3
"""Side-file test for scripts/site-seo.py: an "unlisted" page (/muse/ since the
repository went public) keeps noindex, nofollow when the heads are rewritten, and
the check fails if it is put in the sitemap, loses noindex or is linked from
another page, and every page must load the Analite tracker (site
commonshell-dp). Run from anywhere: python3 -I scripts/site-seo.test.py
"""
import contextlib, importlib.util, io, os, re, shutil, sys, tempfile

sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("site_seo", os.path.join(HERE, "site-seo.py"))
seo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(seo)
fail = []


def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)


def run_check(site):
    seo.SITE = site
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        ok = seo.check()
    return ok, out.getvalue()


muse = next(p for p in seo.PAGES if p["path"] == "/muse/")
check(muse.get("unlisted") is True, "/muse/ is marked unlisted")
check('content="noindex, nofollow"' in seo.head(muse, "d" * 60), "head() writes noindex, nofollow for an unlisted page")
check(seo.ORG["name"] == "Commonshell" and seo.ORG.get("alternateName") == "Common Shell",
      "subpage JSON-LD Organization is Commonshell with alternateName Common Shell")
check(all('"alternateName": "Common Shell"' in seo.head(p, "d" * 60) for p in seo.PAGES if "Common Shell" in str(p["ld"])),
      "head() writes the Common Shell alternate name into every subpage that names the Organization")
listed = next(p for p in seo.PAGES if not p.get("unlisted"))
check('content="index, follow' in seo.head(listed, "d" * 60), "head() writes index, follow for a listed page")
check(all(seo.head(p, "d" * 60).count('data-site-id="commonshell-dp"') == 1 for p in seo.PAGES),
      "head() writes the cookieless Analite tracker (site commonshell-dp) on every subpage")

check(seo.TRACKER.startswith('<script defer src="/analite-uid.js"></script><script id="analite-script"'),
      "TRACKER loads analite-uid.js (anonymous uid for unique/returning visitors) just before tracker.js")
check(os.path.isfile(os.path.join(HERE, "..", "site", "analite-uid.js")), "site/analite-uid.js exists for TRACKER to load")
check(seo.HOME_TRACKER == seo.UID_SCRIPT + '<script defer src="/analite-downloads.js"></script>' + seo.TRACKER_TAG,
      "the home page loads analite-downloads.js (download_click events) between analite-uid.js and tracker.js")
check(os.path.isfile(os.path.join(HERE, "..", "site", "analite-downloads.js")), "site/analite-downloads.js exists for the home page to load")
check('id="analite-script"' in seo.TRACKER, "TRACKER has id=\"analite-script\" (tracker.js reads its config only from that element)")
real = os.path.join(HERE, "..", "site")
ok, out = run_check(real)
check(ok, "the real site passes the check" + ("" if ok else ": " + out.strip()))

with tempfile.TemporaryDirectory() as tmp:
    site = os.path.join(tmp, "site")
    shutil.copytree(real, site)
    seo.SITE = site
    seo.write()  # rewriting the heads must keep /muse/ unlisted
    ok, out = run_check(site)
    check(ok and 'content="noindex, nofollow"' in open(os.path.join(site, "muse", "index.html")).read(),
          "rewriting the heads keeps /muse/ noindex and the check green")

    home = os.path.join(site, "index.html")
    orig = open(home).read()
    open(home, "w").write(orig.replace("</footer>", '<a href="/muse/">x</a></footer>'))
    ok, out = run_check(site)
    check(not ok and "linked from index.html" in out, "a link to /muse/ fails the check")
    open(home, "w").write(orig)

    sm = os.path.join(site, "sitemap.xml")
    t = open(sm).read()
    open(sm, "w").write(t.replace("</urlset>", "  <url><loc>https://commonshell.com/muse/</loc></url>\n</urlset>"))
    ok, out = run_check(site)
    check(not ok and "unlisted but in sitemap.xml" in out, "/muse/ in the sitemap fails the check")
    open(sm, "w").write(t)

    mf = os.path.join(site, "muse", "index.html")
    t = open(mf).read()
    open(mf, "w").write(t.replace('content="noindex, nofollow"', 'content="index, follow"'))
    ok, out = run_check(site)
    check(not ok and "unlisted but not noindex" in out, "/muse/ without noindex fails the check")
    open(mf, "w").write(t)

    og = os.path.join(site, "og", "commonshell.png")
    og_bytes = open(og, "rb").read()
    os.remove(og)
    ok, out = run_check(site)
    check(not ok and "og:image missing on disk" in out, "missing og:image asset fails the check")
    open(og, "wb").write(og_bytes)

    open(home, "w").write(orig.replace('width="1320" height="1200"', 'width="1200" height="1320"'))
    ok, out = run_check(site)
    check(not ok and "!= actual 1320x1200" in out, "swapped img width/height attributes fail the check")
    open(home, "w").write(orig)

    open(home, "w").write(orig.replace('alt="" width="192" height="192" aria-hidden="true"', 'alt="" width="192" height="192"'))
    ok, out = run_check(site)
    check(not ok and "missing alt" in out, "empty alt without aria-hidden=true fails the check")
    open(home, "w").write(orig)

    open(home, "w").write(re.sub(r'<h2 id="proof"([^>]*)>(.*?)</h2>', r'<h4 id="proof"\1>\2</h4>', orig, count=1, flags=re.S))
    ok, out = run_check(site)
    check(not ok and "skipped heading level" in out, "skipped heading level fails the check")
    open(home, "w").write(orig)

    rb = os.path.join(site, "robots.txt")
    rb_orig = open(rb).read()
    open(rb, "w").write(rb_orig + "\nDisallow: /muse/\n")
    ok, out = run_check(site)
    check(not ok and "must not disallow unlisted /muse/" in out, "disallowing unlisted /muse/ in robots.txt fails the check")
    open(rb, "w").write(rb_orig)

    open(home, "w").write(orig.replace(seo.HOME_TRACKER, ""))
    ok, out = run_check(site)
    check(not ok and "needs the Analite tracker" in out, "a page without the Analite tracker fails the check")
    open(home, "w").write(orig)

    sm_orig = open(sm).read()
    open(sm, "w").write(sm_orig.replace("2026-12-11", "not-a-date", 1))
    ok, out = run_check(site)
    check(not ok and "missing/invalid <lastmod>" in out, "invalid sitemap <lastmod> fails the check")
    open(sm, "w").write(sm_orig)

sys.exit(1 if fail else 0)
