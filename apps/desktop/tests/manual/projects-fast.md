# Projects opens fast: manual test cases

Run against `npx vite` in apps/desktop (port 1420), at 390×844. The harness answers
`goals` after `?projectsDelay=` ms (default 50) and counts calls in `fake.goalsCalls`.

## A. First open waits for the Mac, then shows the projects

1. Open tests/harness/phone.html?projectsDelay=60000 (so nothing is saved yet), clear localStorage, then open ?projectsDelay=3000.
2. Tap the Projects tab. "Loading projects…" shows.
3. After about 3 s the project "Ship the phone app" shows reading "Ship the phone app In progress 1 of 2 done".

## B. Opening it again shows the last list at once, then refreshes it

1. Reload tests/harness/phone.html?projectsDelay=3000 (localStorage kept).
2. Tap Projects. Within 500 ms "Ship the phone app" shows; "Loading projects…" never shows.
3. After about 3 s fake.goalsCalls is at least 1 and the list is still there.

## C. The kept list belongs to one Mac

1. Set localStorage `pf.pwa.mac` to `m2` and reload with ?projectsDelay=3000.
2. Tap Projects. "Loading projects…" shows (another Mac's list is not reused).

## D. The Projects code is fetched before the tab is tapped

1. Reload tests/harness/phone.html. Wait 3 s without tapping anything.
2. performance.getEntriesByType("resource") lists a ProjectsPanel module.
