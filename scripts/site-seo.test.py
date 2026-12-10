#!/usr/bin/env python3
"""Side-file test for scripts/site-seo.py: unlisted pages (/muse/) are written as
noindex and kept out of the sitemap, and the check holds on the real site.

Run from anywhere: python3 -I scripts/site-seo.test.py
"""
import importlib.util, os, shutil, sys, tempfile, unittest

sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("site_seo", os.path.join(HERE, "site-seo.py"))
seo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(seo)


class SiteSeo(unittest.TestCase):
    def test_muse_is_unlisted(self):
        muse = next(p for p in seo.PAGES if p["path"] == "/muse/")
        self.assertTrue(muse.get("unlisted"))

    def test_unlisted_head_is_noindex(self):
        muse = next(p for p in seo.PAGES if p["path"] == "/muse/")
        h = seo.head(muse, "d" * 60)
        self.assertIn('<meta name="robots" content="noindex, nofollow">', h)
        self.assertNotIn("index, follow", h.replace("noindex, nofollow", ""))

    def test_listed_head_is_indexed(self):
        research = next(p for p in seo.PAGES if p["path"] == "/research/")
        self.assertIn('content="index, follow, max-image-preview:large"', seo.head(research, "d" * 60))

    def test_real_site_passes(self):
        self.assertTrue(seo.check())

    def test_unlisted_page_in_sitemap_fails(self):
        tmp = tempfile.mkdtemp()
        try:
            site = os.path.join(tmp, "site")
            shutil.copytree(seo.SITE, site)
            sm = os.path.join(site, "sitemap.xml")
            t = open(sm).read().replace("</urlset>", "  <url><loc>https://commonshell.com/muse/</loc></url>\n</urlset>")
            open(sm, "w").write(t)
            old, seo.SITE = seo.SITE, site
            try:
                self.assertFalse(seo.check())
            finally:
                seo.SITE = old
        finally:
            shutil.rmtree(tmp)


if __name__ == "__main__":
    sys.exit(0 if unittest.main(exit=False, verbosity=1).result.wasSuccessful() else 1)
