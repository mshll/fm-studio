<img src="crates/app/assets/icon/fm-studio.svg" width="96" alt="">

# FM Studio

A lightweight audio editor with Adobe Audition shortcuts.

## Install

Download `FMStudio-win-Setup.exe` from the [latest release](https://github.com/mshll/fm-studio/releases/latest) and run it. Windows shows "Windows protected your PC" because the installer is not signed: click "More info", then "Run anyway". The app updates itself.

## Build

```
cargo build --release -p fm-studio
```

To ship a release, see [RELEASING.md](RELEASING.md).
