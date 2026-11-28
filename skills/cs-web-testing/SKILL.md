---
name: cs-web-testing
description: Use when testing a web app or web page with Commonshell, either in the Commonshell microbrowser (the shared browser the person watches and can take over) or in headless Chrome, including mobile-web emulation, local fixtures, picking real selectors, and turning the person's own clicks (the browser recording) into a test.
metadata:
  managed-by: commonshell
  version: "4"
---

# Web testing with Commonshell

Follow `cs-spec-testing` first: spec, manual cases, each step checked, then the .side file.
The file format and every command are in `cs-selenium-testing`.

## Pick the target

| Target | Command | When |
|--------|---------|------|
| Microbrowser | `cs test --side f.side --target microbrowser --no-visual --no-reflect` | Default in a Commonshell session: the person watches every step and can take over. |
| Headless Chrome | `cs test --side f.side --target headless --no-visual --no-reflect` (the default) | CI, quick checks, or when the app isn't running. |
| Headed Chrome | add `--headed` | Debugging a run in a visible window. |
| Mobile web (emulated) | add `--mobile` | Phone-sized 390×844 screen, touch, mobile user agent. |

`--headed` and `--mobile` go with `--target headless` only. `--target remote` runs in a
tab of Chrome on any computer (the person's own or an end user's) that is paired with Commonshell
through the Commonshell Browser Link extension, over an end-to-end encrypted peer-to-peer link.
The extension opens an Allow page there and Commonshell waits up to 120 s, so tell the person
before you run it; `--browser <name>` picks one when several are paired. Each run asks again; if
they close the tab or press Stop, the run fails with that reason and doesn't reconnect. Desktop
web commands only (no swipes or `hideKeyboard`). If no browser is connected: load
`apps/browser-extension` unpacked (chrome://extensions, Developer mode) and pair it from its
toolbar icon with the code from Commonshell → Settings → Phone. Run one test with `--test "<name>"`; `cs runs` lists past runs and `cs runs <id>`
shows one in detail.

**Microbrowser.** The .side file runs in the browser shown in Commonshell
(Microbrowser → Browse). If it isn't open, Commonshell opens it on the file's `url` (the
app must be running). If the person is on a page there already, the run starts from that
page until the first `open`. Never close or reset that browser.

## Read the page first

Selectors must be real, not guessed. Before writing a step, fetch the page and look:

```sh
curl -s http://127.0.0.1:5173/login | grep -o '<input[^>]*>'
```

For a single-page app whose HTML is empty until JavaScript runs, check the element in a
one-step run instead (`waitForElementPresent` then `storeAttribute`/`echo`), or read the
component source. Prefer stable hooks: `data-testid`, `id`, `name`, ARIA labels; avoid
generated class names and long positional XPath.

## Wait, don't pause

Use `waitForElementPresent`, `waitForElementVisible`, `waitForElementNotPresent` or
`waitForText` (value: timeout in ms, default 15000) instead of `pause`. Assertions already
retry for the implicit wait (`test.timeout_secs` in the config, default 5 s). Keep `pause`
for animations with nothing to wait for, and say why in the step's `comment`.

## Fixtures

Test against a local copy of the page shape when the real site is unsuitable (sign-in,
payments, flaky third parties). Put fixtures in `tests/<folder>/fixtures/<name>/` with a
README saying how to serve them, and serve on loopback only:

```sh
python3 -m http.server 4320 --bind 127.0.0.1
```

Pages for mobile tests need `<meta name="viewport" content="width=device-width">`, or the
page zooms when an input is focused and scroll checks go wrong.

## The person's recording

What the person does by hand in the microbrowser is saved as a .side file at
`~/.commonshell/browser-recording.side` (or `$COMMONSHELL_HOME/browser-recording.side`).
Read it when they refer to "what I just did" or ask to turn it into a test; then map its
steps to manual cases and check them like any other step.

More: [references/web-recipes.md](references/web-recipes.md).
