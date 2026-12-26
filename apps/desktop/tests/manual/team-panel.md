# Team panel and the phone's Team screen, on this Mac only

The Team UI on the desktop (Settings → Team, `TeamPanel`) and on the phone (Apps → Team,
`PhoneTeam`), with one person and no teammates, so nothing leaves this Mac. Automated in
`tests/commonshell/team-panel.side`, run by `scripts/test-team-panel-ui.sh`: the harness
page `tests/harness/team.html` (`?phone=1&width=360` for the phone screen), its calls going
to `cs team api` on a fresh profile through `tests/harness/team-bridge.mjs` (127.0.0.1).

Inviting, joining and Sync now reach other devices (they open a peer-to-peer endpoint), so
they are in `apps/desktop/tests/team.side` (`scripts/test-team-ui.sh`, `--with-network`).

## A. Start screens (no team yet)

1. Phone, Team screen. "Team" heading; Your name, Create a team and Join a team. No
   "Restore from a backup" (that takes a folder on the Mac).
2. Desktop, Team panel. Your name, Create a team, Join a team, and "Restore from a backup".
3. Desktop: type a team name, leave Your name empty, click Create. It says "Add your name
   first: it's how your teammates see you." and no team is made.

## B. Create a team (desktop)

4. Type the name Alice and click Create (team name Payments). The team card shows
   "Payments", "1 member · you're an admin" and Sync now; the member list has
   "Alice (you)" with the role Admin; the invite role picker and Invite button show;
   Leave team shows.

## B2. Automatic sharing (desktop)

- "Share project learnings automatically" is off. Turn it on: it asks first, saying how
  many learnings go to each team and that they can't be taken back. Cancel: still off.
- Turn it on and confirm: on, also after a reload. Turn it off: off, without asking.
- The phone's Team screen doesn't have the switch.

## C. Library (desktop)

5. Add a folder with two files as `payments`. It says "Added payments: 2 files" and the
   collection is listed.
6. Search "webhook backoff". The first hit is `payments/retry.rs`.

## D. Backup (desktop)

7. Backup is off. Back up to a folder: it says "Backup is on." and the status names the
   folder.
8. Show the recovery key: it starts with `cskey1.`.

## E. The phone sees the same team

9. Phone, Team screen. The Payments card with "1 member · you're an admin", Alice (you)
   and Sync now. No backup section, no "add a folder" form, no remove button on the
   library collection (those take a folder on the Mac); the `payments` collection is
   listed.
10. Search "webhook backoff" on the phone. The first hit is `payments/retry.rs`.

## F. Clean up (desktop)

11. Remove the `payments` collection: it is no longer listed.
12. Leave team (confirm). The card says "You're no longer in this team…" with Remove
    from this Mac. Click it: the start screen comes back.
