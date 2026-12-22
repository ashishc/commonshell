# Pipeline

Checked 2026-12-22 against Epic's docs. "Unverified" means not run by us.

## Features per platform

| Feature | PC, console | Mac | Android | iOS |
|---|---|---|---|---|
| Nanite | Yes (DX12, SM6) | M2 or later, beta | Not listed: use LODs | Not listed: use LODs |
| Lumen | Yes | M1 or later in software; M2 or later in hardware, experimental | Experimental, high-end phones, desktop renderer; Epic says don't ship it | No |
| Virtual Shadow Maps | Yes | M2 or later, beta | Not confirmed | Not confirmed |
| MegaLights | Production Ready since 5.8 | M2 or later, experimental | Not confirmed | Not confirmed |
| TSR | Yes | M1 or later | Not confirmed | Not confirmed |
| Phone lighting | | | Baked light, few moving lights | Same |

Sources: [macOS](https://dev.epicgames.com/documentation/en-us/unreal-engine/macos-development-requirements-for-unreal-engine), [Lumen on phones](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-lumen-global-illumination-on-mobile-in-unreal-engine), [Nanite](https://dev.epicgames.com/documentation/en-us/unreal-engine/nanite-virtualized-geometry-in-unreal-engine).

## Engine and SDK versions

| | UE 5.8 |
|---|---|
| Mac | macOS 14.5+; Xcode 26.0 to 26.1.1. Epic says 26.4 doesn't work |
| Android | SDK 35, NDK r27c, build-tools 35.0.1, JDK 21; phones on Android 8+, 64-bit |
| iOS | iPhone 11 or later, iOS 17+ |

5.9 (10 December 2026) isn't in Epic's version tables yet. Start new work on 5.8 and try 5.9 on a copy. [Android](https://dev.epicgames.com/documentation/en-us/unreal-engine/android-development-requirements-for-unreal-engine), [iOS](https://dev.epicgames.com/documentation/en-us/unreal-engine/ios-ipados-and-tvos-development-requirements-for-unreal-engine).

## World

- **World Partition**: one map split into cells that load around the player (defaults: 128 m cells, 256 m range), one file per actor, HLODs for the distance. Small levels pay for it and gain nothing. [Docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/world-partition-in-unreal-engine)
- **PCG**: rules that scatter and dress. Fixed seeds, so a test sees the same world. PCG's Python is editor-only.
- **Order**: greybox, play it, PCG dressing, hand-placed hero spots, light, HLOD, streaming test.

## Characters and motion

1. MetaHuman for the person. Creator runs on a Mac since 5.7 and Animator since 5.8 ([5.8 notes](https://dev.epicgames.com/documentation/metahuman/metahuman-5-8-release-notes-in-unreal-engine)). On a Mac keep hardware ray tracing off: a known issue crashes when a preset loads. For phones use its lower LODs, cards instead of strand hair.
2. Body motion: library or captured clips, retargeted, then Motion Matching. Generated motion is a draft.
3. Faces: Animator from a real actor's video, with their written consent.
4. A person approves every hero animation.

## Tests

| Level | Tool |
|---|---|
| A rule | Unreal automation test: `<Editor> <Project>.uproject -ExecCmds="Automation RunTest MyGame;Quit" -ReportExportPath=<dir>` |
| A player's path | `.side` with `unreal://` |
| A packaged game | `RunUAT RunUnreal -test=UE.TargetAutomation -runtest=MyGame -project=<uproject> -build=<dir>`; phones may need extra Gauntlet device setup |
| A phone's life cycle | `mobile-smoke.side` |
| Fun, feel, look, sound | 5 people |

[Automation](https://dev.epicgames.com/documentation/en-us/unreal-engine/run-automation-tests-in-unreal-engine), [Gauntlet](https://dev.epicgames.com/documentation/en-us/unreal-engine/running-gauntlet-tests-in-unreal-engine).

## Package for Android (unverified here: no engine)

```sh
"$UE/Engine/Build/BatchFiles/RunUAT.sh" BuildCookRun -project="$PWD/Game.uproject" \
  -platform=Android -cookflavor=ASTC -clientconfig=Development \
  -build -cook -stage -pak -package -archive -archivedirectory="$PWD/Builds"
adb -s <serial> install -r <the .apk in Builds>
```

Unreal may also write an install script beside the `.apk`; use it if the game's data isn't inside the `.apk`. For Google Play, Epic says UE 5.7 or later (target SDK 35).
