# Sign-in form in a cross-origin frame

A local copy of the shape of Apple's sign-in page: the form sits in an iframe from
another origin. Used to check that a tap on that field offers the phone keyboard and
that typed text reaches it.

Serve the folder on two origins, then run the tests:

```
cd tests/commonshell/fixtures/iframe-login
python3 -m http.server 4320 --bind 127.0.0.1 &   # outer pages, http://127.0.0.1:4320
python3 -m http.server 4321 --bind 127.0.0.1 &   # the form, http://localhost:4321
cargo test -p cs-core a_tap_in_a_cross_origin_frame -- --ignored
target/debug/cs test --side tests/commonshell/iframe-field-check.side --no-visual --no-reflect
```

- `outer.html`: the form in a frame from the other origin (like Apple's).
- `outer-same.html`: the same form in a same-origin frame.
- `inner.html`: the form; it posts what is typed to the outer page as `window.__typed`.
