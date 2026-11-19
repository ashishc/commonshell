# Phone: typing into the Mac's browser

The phone's Browser tab shows the Mac's microbrowser as a picture. Typing goes to the Mac:
into the address box, or into a field on the page. Automated in
`tests/commonshell/phone-browser-typing.side` (harness page
`tests/harness/knowledge.html?show=phoneapp&tab=browser`, with a sign-in page open on the
Mac; `&editable=0` makes the Mac say a tap didn't land in a field, as Macs on older
versions do). The harness records what the phone asked the Mac to do in `window.__browse`.

## A. A Mac that doesn't say a field was tapped: the Keyboard button

1. Open the Browser tab. The page (a sign-in form) shows, and a Keyboard button is under it.
2. Tap the Email field on the page. The Mac gets the tap; no "Tap to type" button shows.
3. Tap Keyboard. The phone's keyboard opens (the hidden box that types into the page
   has the focus).
4. Type `sam@example.com`. The Mac gets that text.

## B. A Mac that says a field was tapped: Tap to type

5. Open the Browser tab again (the Mac now reports fields). Tap the Email field.
   A "Tap to type" button shows over the page.
6. Tap it. The keyboard opens and the button goes away.
7. Type `sam@example.com`. The Mac gets that text.

## C. The address box

8. Tap the address box, replace the address with `example.org/login` and tap Go. The Mac
   is asked to go to that address.
