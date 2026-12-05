# Releasing

The `Release` workflow (`.github/workflows/release.yml`) builds and publishes releases for Windows, macOS and Linux. Run the commands below from the repo root.

The vpk version must match the `velopack = "=1.2.161"` pin in `crates/app/Cargo.toml`. Bump both together, never one alone. In CI, `VPK_VERSION` in `release.yml` is the place to bump. The fallback steps below install vpk with the same version.

## Ship a release

You need git and push rights to `mshll/fm-studio`. CI uses the built-in `GITHUB_TOKEN`, so you need no token.

1. Set `version = "<version>"` under `[workspace.package]` in the root `Cargo.toml`.
2. Run the tests. This also updates `Cargo.lock`:
   ```
   cargo test --workspace
   ```
3. On a clean `main`, commit the version bump, tag it and push both:
   ```
   git commit Cargo.toml Cargo.lock -m "chore: release <version>"
   git tag v<version>
   git push origin main v<version>
   ```
4. Watch the `Release` run in GitHub Actions.

The tag must equal `version` in `Cargo.toml`, or the run fails.

The tag push builds and packs three packages with vpk:

| Platform | Package |
| --- | --- |
| win | `Setup.exe` |
| osx | arm64 `.pkg`, unsigned, ad-hoc signed |
| linux | x64 `AppImage` |

It then publishes all of them to one GitHub release. The release has three channels: `win`, `osx` and `linux`, each with its own `releases.<channel>.json`. Assets:

- `FMStudio-win-Setup.exe`, `FMStudio-win-Portable.zip`
- `FMStudio-osx-Setup.pkg`, `FMStudio-osx-Portable.zip`
- `FMStudio.AppImage`
- the `.nupkg` files and `releases.*.json`

Installed copies update themselves. Send a new user the download link for their platform.

If the publish job fails after its first upload, a draft release with some of the assets remains. Delete that draft before you re-run the publish job.

## Dry run

Run the workflow by hand to test the packs without a release:

```
gh workflow run release.yml --ref <branch>
```

A manual run packs all three platforms and uploads the workflow artifacts `release-win`, `release-osx` and `release-linux` (plus `screenshot-*`). It publishes nothing.

While `release.yml` is not on the default branch, `gh` cannot find it by name. Use the workflow id:

```
gh workflow run 441432819 --ref <branch>
```

## Fallback: pack on Windows

Use this only when CI is down. All commands are PowerShell. `pack` and `releases` are git-ignored.

A local upload makes a release with the `win` channel only. It has no osx or linux packages, so macOS and Linux users get no update to that version.

You need Rust (rustup picks the toolchain from `rust-toolchain.toml`), the Visual Studio Build Tools with the C++ workload, git, and push rights to `mshll/fm-studio`.

1. Install the .NET 8 SDK: `winget install Microsoft.DotNet.SDK.8`
2. Install vpk: `dotnet tool install -g vpk --version 1.2.161`
3. Get a GitHub token for the upload: `gh auth token`, or a fine-grained PAT with Contents read/write on the repo. Set it in each new PowerShell window:
   ```powershell
   $env:GITHUB_TOKEN = gh auth token
   ```

Set `$v` first. The steps use it.

```powershell
$v = "0.1.1"
```

1. Set `version = "<version>"` under `[workspace.package]` in the root `Cargo.toml`.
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
5. Get the previous release, so vpk can make a small delta update:
   ```powershell
   vpk download github --repoUrl https://github.com/mshll/fm-studio --token $env:GITHUB_TOKEN -o releases
   ```
6. Pack:
   ```powershell
   vpk pack --packId FMStudio --packVersion $v --packDir pack --mainExe fm-studio.exe --packTitle "FM Studio" --packAuthors mshll --icon crates\app\assets\fm-studio.ico --runtime win-x64 --channel win --outputDir releases
   ```
7. On a clean `main`, commit the version bump, tag it and push both:
   ```powershell
   git commit Cargo.toml Cargo.lock -m "chore: release $v"
   git tag "v$v"
   git push origin main "v$v"
   ```
   The tag push also starts the `Release` workflow. Cancel that run.
8. Upload and publish:
   ```powershell
   vpk upload github --repoUrl https://github.com/mshll/fm-studio --token $env:GITHUB_TOKEN -o releases --channel win --publish --releaseName "FM Studio $v" --tag "v$v"
   ```

## Test an update locally

Do this before you publish. The env var `FM_STUDIO_UPDATE_SOURCE` points the app at a folder instead of GitHub. Release builds read it too, so only set it for a test.

```powershell
$feed = "$env:TEMP\fm-feed"
```

1. Build and stage the old version (steps 3 and 4 of the fallback). Pack it into the folder: run step 6 with `--outputDir $feed`.
2. Install it: `& "$feed\FMStudio-win-Setup.exe"`.
3. Set a higher version in `Cargo.toml` and in `$v`, so the app reports the new version. Build, stage and pack the new version into the same folder.
4. Close FM Studio (Setup starts it after install). A running copy takes over any new launch, so the override below would be ignored. Then start the installed app with the override:
   ```powershell
   $env:FM_STUDIO_UPDATE_SOURCE = $feed; & "$env:LOCALAPPDATA\FMStudio\current\fm-studio.exe"
   ```
5. Wait for "FM Studio x.y.z is ready" in the status bar. Click "Restart to update".

Do not commit a version bump made only for this test.

## Unsigned builds

No build is code-signed.

- Windows: on the first run of Setup.exe, SmartScreen shows "Windows protected your PC". Click "More info", then "Run anyway".
- macOS: Gatekeeper blocks the first open of the downloaded `.pkg`. Open System Settings > Privacy & Security, scroll to the message about FM Studio (or the `.pkg`) and click "Open Anyway".
- Linux: no signing step. Run `chmod +x FMStudio.AppImage`, then start it. It needs libasound2 (ALSA). Desktop distros have it.

To sign Windows builds later, pass `--signParams` to `vpk pack`.

## Update source

The app reads releases from the `REPO` constant in `crates/app/src/update.rs`, with no token. The repo must stay public: GitHub answers 404 for a private repo's releases without a token, and installed copies then stop finding updates.
