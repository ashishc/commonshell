"""Side-file test for __init__.py (offline; needs Node 22+). Run it with python3."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from commonshell_browser import BrowserLink, BrowserLinkError  # noqa: E402


class BadCode(unittest.TestCase):
    def test_bad_code_is_refused(self):
        with self.assertRaisesRegex(BrowserLinkError, r"csb1\."):
            BrowserLink("x")


if __name__ == "__main__":
    unittest.main()
