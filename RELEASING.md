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
5. When the run is green, add release notes. Write them for the person using the app, not from commit subjects: a `## New` and a `## Fixed` list, one plain line per change, skipping internal changes. Then:
   ```
   gh release edit v<version> -R mshll/fm-studio --notes-file notes.md
   ```
   The download page (https://fm-studio.mshl.me) links to these notes.

The tag must equal `version` in `Cargo.toml`, or the run fails.

The tag push builds and packs three packages with vpk:

| Platform | Package |
| --- | --- |
| win | `Setup.exe` |
| osx | arm64 `.pkg` |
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

A manual run packs all three platforms and uploads the workflow artifacts `release-win`, `release-osx` and `release-linux` (plus `screenshot-win`, `screenshot-linux`, and `screenshot-osx` from a hosted Mac). It publishes nothing.

While `release.yml` is not on the default branch, `gh` cannot find it by name. Use the workflow id:

```
gh workflow run 441432819 --ref <branch>
```

## macOS runner

The macOS jobs, `check (macos)` in `ci.yml` and `pack-osx` in `release.yml`, run on a hosted `macos-latest` runner.

When GitHub cannot provide a hosted runner, the job ends `cancelled` after about 15 minutes without starting a step. A fallback job, `check (macos, mbp-14)` or `pack-osx-mac`, then runs the same steps on the self-hosted Mac, runner `mbp-14` with the label `fm-mac`. A hosted job that started does not fall back, even if it fails or times out. PRs from forks never fall back. If `mbp-14` is asleep or offline, the fallback job waits in the queue until it is back. After a fallback, the run is not green because of the cancelled hosted job: check that `publish` succeeded.

To use the Mac directly, run the workflow by hand with `mac` set. A run by hand publishes nothing.

```
gh workflow run release.yml -f mac=true
gh workflow run ci.yml -f mac=true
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

## Code signing

The `Release` workflow signs a platform only when that platform's secrets are set (repo Settings > Secrets and variables > Actions). Without them it packs unsigned (see [Unsigned builds](#unsigned-builds)).

### Windows: Azure Artifact Signing

vpk signs `Setup.exe` and the packed binaries through `--azureTrustedSignFile` and the signtool and Artifact Signing dlib that ship inside vpk. Artifact Signing was formerly called Trusted Signing.

One-time setup, in the Azure portal ([Velopack guide](https://docs.velopack.io/packaging/signing#signing-via-azure-artifact-signing)):

1. An Azure account with an active subscription. Register the `Microsoft.CodeSigning` resource provider.
2. Create an Artifact Signing account. Note its name and region endpoint, e.g. `https://eus.codesigning.azure.net`.
3. Complete identity validation, then create a Public Trust certificate profile.
4. Register an app in Microsoft Entra ID and create a client secret for it. Give the app the "Artifact Signing Certificate Profile Signer" role on the signing account.

| Secret | Value |
| --- | --- |
| `AZURE_TENANT_ID` | Directory (tenant) ID of the Entra app |
| `AZURE_CLIENT_ID` | Application (client) ID of the Entra app |
| `AZURE_CLIENT_SECRET` | The app's client secret. Its presence turns signing on |
| `AZURE_SIGNING_ENDPOINT` | Endpoint of the signing account's region |
| `AZURE_SIGNING_ACCOUNT` | Signing account name |
| `AZURE_SIGNING_PROFILE` | Certificate profile name |

A certificate from another vendor works too: pass its signtool arguments to `vpk pack` with `--signParams`, e.g. `--signParams "/f C:\path\cert.pfx /p <password> /fd SHA256 /tr http://timestamp.digicert.com /td SHA256"`. Most vendors no longer issue a downloadable `.pfx`, so CI uses Artifact Signing.

### macOS: Developer ID and notarization

vpk signs the app with the Developer ID Application identity, signs the `.pkg` with the Developer ID Installer identity, and notarizes both with Apple. Signed builds run with the hardened runtime and the entitlements in `.github/fm-studio.entitlements`: microphone input, and third-party plugins.

One-time setup ([Velopack guide](https://docs.velopack.io/packaging/signing#signing--notarizing-on-osx)):

1. Join the Apple Developer Program.
2. In [Certificates](https://developer.apple.com/account/resources/certificates), create a "Developer ID Application" and a "Developer ID Installer" certificate. Install both on a Mac.
3. In Keychain Access > My Certificates, export each one as a `.p12`, with one password for both. Encode each: `base64 -i cert.p12 | pbcopy`.
4. Create an app-specific password for your Apple ID at [account.apple.com](https://account.apple.com) > Sign-In and Security.

| Secret | Value |
| --- | --- |
| `MACOS_APP_P12_BASE64` | Base64 of the Developer ID Application `.p12`. Its presence turns signing on |
| `MACOS_INSTALLER_P12_BASE64` | Base64 of the Developer ID Installer `.p12` |
| `MACOS_P12_PASSWORD` | The `.p12` export password |
| `APPLE_SIGNING_NAME` | The name in the certificates without the team, e.g. `Jane Doe` for "Developer ID Application: Jane Doe (AB12CD34EF)" |
| `APPLE_ID` | The Apple ID email |
| `APPLE_APP_PASSWORD` | The app-specific password |
| `APPLE_TEAM_ID` | Team ID from [Membership details](https://developer.apple.com/account#MembershipDetailsCard) |

The workflow imports the certificates into a temporary keychain and deletes it at the end of the job. A signed build also fails the job unless the app and `.pkg` staple, the `.pkg` signature checks, and Gatekeeper accepts the `.pkg`.

### Unsigned builds

Without the secrets, Windows builds are unsigned and macOS builds are ad-hoc signed.

- Windows: on the first run of Setup.exe, SmartScreen shows "Windows protected your PC". Click "More info", then "Run anyway".
- macOS: Gatekeeper blocks the first open of the downloaded `.pkg`. Open System Settings > Privacy & Security, scroll to the message about FM Studio (or the `.pkg`) and click "Open Anyway".
- Linux: no signing step. Run `chmod +x FMStudio.AppImage`, then start it. It needs libasound2 (ALSA). Desktop distros have it.

## Update source

The app reads releases from the `REPO` constant in `crates/app/src/update.rs`, with no token. The repo must stay public: GitHub answers 404 for a private repo's releases without a token, and installed copies then stop finding updates.
