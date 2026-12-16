# Files panel: touched files (phone harness)

Served by the Vite harness: `tests/harness/phone.html` (scripts/test-all.sh). Automated version: `files-touched.side`.
FT-1 to FT-12 are in the .side file; this page so far only writes out FT-13.

## FT-13: opening the panel doesn't write the search mode

Why: the panel used to write `cs.files.contents` on every mount. The phone reopens on Files, so after a test cleared localStorage, that late write put back the previous test's "Contents" mode and FT-5's name search for "cookies" found no `cookies.md` (CI run 49657611508).

| # | Steps | Expected |
|---|---|---|
| 1 | Open `/tests/harness/phone.html`, run `localStorage.clear(); localStorage.setItem('cs.phone.view','files')`, open it again. | The Files panel opens by itself (a `tree-row` appears). |
| 2 | Read `localStorage.getItem('cs.files.contents')`. | `null`: nothing was written because nobody picked a mode. |
