#!/usr/bin/env python3
"""Side-file test for scripts/site-seo.py: an "unlisted" page (/muse/ since the
repository went public) keeps noindex, nofollow when the heads are rewritten, and
the check fails if it is put in the sitemap, loses noindex or is linked from
another page. Run from anywhere: python3 -I scripts/site-seo.test.py
"""
import contextlib, importlib.util, io, os, shutil, sys, tempfile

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
listed = next(p for p in seo.PAGES if not p.get("unlisted"))
check('content="index, follow' in seo.head(listed, "d" * 60), "head() writes index, follow for a listed page")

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

sys.exit(1 if fail else 0)
