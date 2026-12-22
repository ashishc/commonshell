# Phone smoke

Put your game's id in `mobile-smoke.side` (the `store` step and `url`). Run: `scripts/phone.sh <serial> <app id or .apk> tests/commonshell/mobile-smoke.side`.

| # | Steps | Expected |
|---|---|---|
| 1 | Start the game and wait 5 s. | It is in the foreground (state 4), so it didn't crash on start. |
| 2 | Tap once, then press Home and wait 3 s. | It is in the background and still alive (state 3). |
| 3 | Bring it back and wait 3 s. | It is in the foreground again (state 4). |

An Unreal game draws one picture, so Appium sees no buttons in it: this checks the app's life cycle only. A game that restarted in step 3 also passes; look at the log for that. Check the rules of the game with `unreal://` tests, and a person checks touch feel, heat and picture.
