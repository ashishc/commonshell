# commonshell-browser

Use a tab of a Chrome on any computer from your own code: JavaScript or Python.
The Chrome runs the **Commonshell Browser Link** extension; your code dials it
with the connection code the extension shows, over an end-to-end encrypted
peer-to-peer link (iroh: QUIC with TLS 1.3, keys only on the two ends). You get
full control of one tab: navigate, run JavaScript, take screenshots, or send any
Chrome DevTools Protocol command.

Apache-2.0 (see ../../LICENSE). The link is the `cs-web` crate compiled to wasm (`pkg/`); the
wire protocol is in `apps/browser-extension/PROTOCOL.md` in this repo.

## Get a connection code

Install the Browser Link extension in the Chrome you want to use, open its
popup and copy the code (`csb1.…`) from **Connect** or **Agent**. Whoever has
the code gets full control of a tab there, so only give it to code you trust;
**New** in the popup makes old codes stop working.

Where your code runs:

- **This computer** (the default): keep `cs relay` running on the same
  computer. Nothing leaves it.
- **Over relay**: pick the public relay or your own in the popup, for code
  running on another computer. The relay only passes on encrypted packets.

## One file, no npm

The extension's popup has **Download commonshell-browser.mjs** (Agent tab): one
file of about 1.5 MB with this library, the MCP server and the link inside,
built from the extension's own files. Put it where your code or agent runs:

```js
import { mcp, connect } from "./commonshell-browser.mjs";
```

`node commonshell-browser.mjs --mcp` runs it as the MCP server, and Python
uses it with `COMMONSHELL_BROWSER_CLIENT=/path/to/commonshell-browser.mjs`.
On first use it unpacks its files to `~/.cache/commonshell-browser/<id>/`.

The npm and PyPI packages below aren't published yet: until they are, use the
one file above, or build them from this folder (see Build and test).

## JavaScript (Node 22+)

```sh
npm i commonshell-browser
```

```js
import { connect } from "commonshell-browser";

const browser = await connect("csb1.…");      // or COMMONSHELL_BROWSER_CODE
const tab = await browser.start("My script"); // a new tab; { tab: "active" } for the active one
await tab.navigate("https://example.com/");
console.log(await tab.evaluate("document.title"));
const png = Buffer.from(await tab.screenshot(), "base64");
await tab.cdp("Network.getAllCookies");       // any DevTools command
await tab.stop();                              // the tab stays open
browser.close();
```

### The MCP tools, from a script

`mcp(code)` gives a script the same tools an MCP agent gets (`browser_start`,
`browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, …):
list them with their input schemas, then call them. It runs
`commonshell-browser-mcp` as a child process.

```js
import { mcp } from "commonshell-browser";

const b = await mcp("csb1.…");
for (const t of await b.tools()) console.log(t.name, "-", t.description);
await b.call("browser_start", { name: "My script" });
await b.call("browser_navigate", { url: "https://example.com/" });
console.log(await b.call("browser_snapshot"));  // the page, with locators
await b.call("browser_click", { target: "css=a" });
await b.call("browser_stop");
b.close();
```

## Python (3.8+, needs Node 22+ on PATH)

```sh
pip install commonshell-browser
```

```python
from commonshell_browser import BrowserLink

with BrowserLink("csb1.…") as browser:          # or COMMONSHELL_BROWSER_CODE
    browser.start("My script")                  # tab="active" for the active one
    browser.navigate("https://example.com/")
    print(browser.evaluate("document.title"))
    browser.screenshot("page.png")
    browser.cdp("Network.getAllCookies")
    browser.stop()
```

The Python package runs the bundled JavaScript client in Node and talks to it
over JSON lines; errors raise `BrowserLinkError`.

## The client as a process

`npx commonshell-browser` reads one JSON request per line on stdin,
`{"id", "method", "params"}`, and writes `{"id", "result"}` or `{"id", "error"}`
per line on stdout, so any language can use it. Methods: `connect {code, name?}`,
`start {name?, tab?}`, `navigate {url}`, `evaluate {expression}`,
`cdp {method, params?}`, `screenshot {}` (base64 PNG), `info {}`, `stop {}`.

## Build and test

```sh
sh scripts/build.sh                 # copies the wasm into js/ and python/
node --test js/*.test.mjs           # unit tests
python3 python/src/commonshell_browser/__init__.test.py
sh scripts/build.test.sh
(cd python && python3 -m build)     # the wheel, with the JS client inside
```

The end-to-end test (a real Chrome with the extension) is the `client` case of
`scripts/test-remote.sh` in the Commonshell repo.
