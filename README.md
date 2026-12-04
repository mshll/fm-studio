# FM Studio

<img src="docs/icon/fm-studio.svg" width="128" alt="FM Studio icon">

A lightweight audio editor for Windows. It uses Adobe Audition shortcuts.

## Install

Run `FMStudio-win-Setup.exe` (from the GitHub release, or from whoever sent it).

- It installs for the current user only. It needs no admin rights.
- It adds a Start menu shortcut and a desktop shortcut.
- It adds "Open with FM Studio" for .wav .mp3 .flac .ogg .m4a .aif .aiff. It does not change the default app for these file types.
- FM Studio runs as one window. Opening another file while it runs opens that file in the same window, after the Save prompt if there are unsaved edits.

The installer is not code-signed yet. Windows SmartScreen shows "Windows protected your PC". Click "More info", then "Run anyway".

## Updates

The app checks for updates in the background 3 seconds after it starts. When an update is ready, the status bar shows "FM Studio x.y.z is ready" and a "Restart to update" button. The update applies only when you click the button. If you have unsaved edits, the app asks you to save them first.

## Uninstall

Open Settings > Apps > Installed apps > FM Studio > Uninstall. This removes the app, the shortcuts and the "Open with" entries.

## Build from source

```
cargo build --release -p fm-studio
cargo test --workspace
```

The static C runtime comes from `.cargo/config.toml`.

To ship a release, see [RELEASING.md](RELEASING.md). For plans and measurements, see [TASKS.md](TASKS.md).
