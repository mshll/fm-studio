# Releasing

All commands are PowerShell. Run them from the repo root. `pack` and `releases` are git-ignored.

The vpk version (1.2.161) must match the `velopack = "=1.2.161"` pin in `crates/app/Cargo.toml`. Bump both together, never one alone.

## One-time setup

You need Rust (rustup picks the toolchain from `rust-toolchain.toml`), the Visual Studio Build Tools with the C++ workload, git, and push rights to `mshll/fm-studio`.

1. Install the .NET 8 SDK: `winget install Microsoft.DotNet.SDK.8`
2. Install vpk: `dotnet tool install -g vpk --version 1.2.161`
3. Get a GitHub token for the upload: `gh auth token`, or a fine-grained PAT with Contents read/write on the repo. Set it in each new PowerShell window:

```powershell
$env:GITHUB_TOKEN = gh auth token
```

## Ship a release

Set `$v` first. The steps use it.

```powershell
$v = "0.1.1"
```

1. Set `version = "<version>"` under `[workspace.package]` in the root `Cargo.toml`. For the very first release, leave it at `0.1.0` and set `$v = "0.1.0"`.
2. Run the tests:
   ```powershell
   cargo test --workspace
   ```
3. Build:
   ```powershell
   cargo build --release -p fm-studio
   ```
4. Stage the exe:
   ```powershell
   Remove-Item pack -Recurse -Force -ErrorAction Ignore; New-Item pack -ItemType Directory | Out-Null; Copy-Item target\release\fm-studio.exe pack\
   ```
5. Get the previous release, so vpk can make a small delta update. Skip this step for the very first release.
   ```powershell
   vpk download github --repoUrl https://github.com/mshll/fm-studio --token $env:GITHUB_TOKEN -o releases
   ```
6. Pack:
   ```powershell
   vpk pack --packId FMStudio --packVersion $v --packDir pack --mainExe fm-studio.exe --packTitle "FM Studio" --packAuthors mshll --icon crates\app\assets\fm-studio.ico --runtime win-x64 --outputDir releases
   ```
7. On a clean `main`, commit the version bump, tag it and push both:
   ```powershell
   git commit Cargo.toml Cargo.lock -m "chore: release $v"
   git tag "v$v"
   git push origin main "v$v"
   ```
8. Upload and publish:
   ```powershell
   vpk upload github --repoUrl https://github.com/mshll/fm-studio --token $env:GITHUB_TOKEN -o releases --publish --releaseName "FM Studio $v" --tag "v$v"
   ```
9. Send the user `releases\FMStudio-win-Setup.exe` only for a first install. Installed copies update themselves.

## Test an update locally

Do this before you publish. The env var `FM_STUDIO_UPDATE_SOURCE` points the app at a folder instead of GitHub. Release builds read it too, so only set it for a test.

```powershell
$feed = "$env:TEMP\fm-feed"
```

1. Build and stage the old version (steps 3 and 4 above). Pack it into the folder: run step 6 with `--outputDir $feed`.
2. Install it: `& "$feed\FMStudio-win-Setup.exe"`.
3. Set a higher version in `Cargo.toml` and in `$v`, so the app reports the new version. Build, stage and pack the new version into the same folder.
4. Close FM Studio (Setup starts it after install). A running copy takes over any new launch, so the override below would be ignored. Then start the installed app with the override:
   ```powershell
   $env:FM_STUDIO_UPDATE_SOURCE = $feed; & "$env:LOCALAPPDATA\FMStudio\current\fm-studio.exe"
   ```
5. Wait for "FM Studio x.y.z is ready" in the status bar. Click "Restart to update".

Do not commit a version bump made only for this test.

## Unsigned builds

The installer is not code-signed. On the first run of Setup.exe, SmartScreen shows "Windows protected your PC". Click "More info", then "Run anyway".

To sign later, pass `--signParams` to `vpk pack`.

## Update source

The app reads releases from the `REPO` constant in `crates/app/src/update.rs`, with no token. The repo must stay public: GitHub answers 404 for a private repo's releases without a token, and installed copies then stop finding updates.
