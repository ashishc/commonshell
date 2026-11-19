# Phone pairing: manual test cases

Run against `npx vite` in apps/desktop (port 1420).

## A. Phone pair screen (tests/harness/phone.html?unpaired=1, 390×844)

1. Open the page. "Pair with your Mac" shows, with three steps: open Settings → Phone and
   click Pair a phone; open the phone's Camera app and point it at the code; tap the link.
2. There is no "Scan the code" button.
3. Open "Paste the code instead", paste `pf1.used`, tap Pair. The error says the code was
   already used or has expired, and tells you to click New code on the Mac.
4. Replace it with `pf1.fresh`, tap Pair. The pair screen goes away (the sessions list shows).

## B. iPhone Safari keeps the camera code for the home-screen app

1. With `pf.phone.pairCode` = `pf1.kept` in sessionStorage, open the unpaired page. A card
   says "Your code is ready. Add Commonshell to your Home Screen first", with Copy code and
   Use it in Safari instead.
2. Tap Use it in Safari instead. It pairs with `pf1.kept` and the pair screen goes away.

## C. Mac: Settings → Phone (tests/harness/pairing.html)

1. Click Pair a phone. The QR code shows, with Copy pairing code, New code and Cancel, and
   the line "Phone says the code was already used or expired? Get a new one."
2. Click New code. A second code is made (code-2) and the QR shows it.
3. Click Cancel. The QR goes away and Pair a phone is back.
