"""commonshell-browser: use a Chrome that runs the Commonshell Browser Link
extension from Python. Apache-2.0.

Uses a Chrome that runs the Browser Link extension, over the end-to-end
encrypted peer-to-peer link. The link itself runs in Node (the bundled
JavaScript client and its wasm), so this needs Node 22+ on PATH; nothing else.

    from commonshell_browser import BrowserLink

    with BrowserLink("csb1.…") as browser:       # the code from the popup
        browser.start("My script")                # a new tab there
        browser.navigate("https://example.com/")
        print(browser.evaluate("document.title"))
        browser.stop()

It runs the JavaScript client bundled in this package (from a source checkout,
../../js/index.mjs), else `npx -y commonshell-browser`. Set
COMMONSHELL_BROWSER_CLIENT to an index.mjs path to use that one instead.
"""

import base64
import itertools
import json
import os
import subprocess


class BrowserLinkError(RuntimeError):
    pass


__version__ = "0.1.0"
__all__ = ["BrowserLink", "BrowserLinkError"]

_HERE = os.path.dirname(os.path.abspath(__file__))


def _command():
    path = os.environ.get("COMMONSHELL_BROWSER_CLIENT")
    if not path:
        for p in (os.path.join(_HERE, "_node", "index.mjs"), os.path.join(_HERE, "..", "..", "..", "js", "index.mjs")):
            if os.path.exists(p):
                path = os.path.normpath(p)
                break
    if path:
        return ["node", path]
    return ["npx", "-y", "commonshell-browser"]


class BrowserLink:
    def __init__(self, code=None, name="Python script"):
        code = code or os.environ.get("COMMONSHELL_BROWSER_CODE")
        if not code:
            raise BrowserLinkError("give the connection code from the Browser Link popup (csb1.…)")
        self._ids = itertools.count(1)
        self._proc = subprocess.Popen(_command(), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        try:
            self.browser = self._call("connect", code=code, name=name)["browser"]
        except BaseException:
            self.close()
            raise

    def _call(self, method, **params):
        rid = next(self._ids)
        self._proc.stdin.write(json.dumps({"id": rid, "method": method, "params": params}) + "\n")
        self._proc.stdin.flush()
        line = self._proc.stdout.readline()
        if not line:
            raise BrowserLinkError("the client stopped")
        reply = json.loads(line)
        if reply.get("error") is not None:
            raise BrowserLinkError(reply["error"])
        return reply.get("result")

    def start(self, name="Python script", tab="new", url_contains=None):
        """Start a session: a new tab, the active one with tab="active", or the
        open tab whose URL contains url_contains."""
        return self._call("start", name=name, tab=tab, url_contains=url_contains)

    def navigate(self, url):
        return self._call("navigate", url=url)

    def evaluate(self, expression):
        """Run JavaScript in the page; returns its value."""
        return self._call("evaluate", expression=expression)

    def cdp(self, method, params=None):
        """Any Chrome DevTools Protocol command in the tab."""
        return self._call("cdp", method=method, params=params or {})

    def screenshot(self, path=None):
        """PNG bytes of the tab (also written to path, if given)."""
        png = base64.b64decode(self._call("screenshot"))
        if path:
            with open(path, "wb") as f:
                f.write(png)
        return png

    def info(self):
        return self._call("info")

    def stop(self):
        """End the session; the tab stays."""
        return self._call("stop")

    def close(self):
        if self._proc.poll() is None:
            self._proc.stdin.close()
            try:
                self._proc.wait(5)
            except subprocess.TimeoutExpired:
                self._proc.kill()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
