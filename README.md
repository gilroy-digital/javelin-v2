# Javelin v2

Automated build, release, and update manifest tool for Tauri v2 applications.

Javelin is a lightweight tool designed to automate Tauri application releases. Originally built for internal use at [Gilroy Digital](https://gilroy.digital), it has been open-sourced to help streamline build and release workflows.

This is Javelin v2 — a complete rewrite over v1, updated for Tauri v2's config structure, signing, and plugin system.

Handles version bumping, building, GitHub Releases, update manifest publishing (Gist or custom endpoint), Apple notarization, DMG creation, and multi-platform signing — in a single command.

## Features

- Semantic version bumping (major / minor / patch)
- Builds via `cargo tauri build` or `npx tauri build`
- Live-streamed build output
- Apple notarization and DMG creation (macOS)
- GitHub Release creation with asset upload
- Updater bundle + installer bundle (DMG, exe, deb) uploads
- Update manifest publishing to GitHub Gist or custom HTTP endpoint
- `installer_url` in manifest for direct download links
- Force update mode to wipe and recreate releases
- Separate release repo support
- Auto-configures `tauri.conf.json` bundle targets
- Tauri v1 config fallback support
- Local manifest snapshot after each release

## Install

Straight from GitHub, no clone needed:

```bash
cargo install --git https://github.com/gilroy-digital/javelin-v2
```

Or from a local clone, which is the one to use if you are working on javelin
itself, since it builds what is on disk rather than what is on `main`:

```bash
git clone https://github.com/gilroy-digital/javelin-v2
cd javelin-v2
cargo install --path .
```

Either way the `javelin-v2` command lands in `~/.cargo/bin`, which needs to be
on your `PATH`. Check it took with `javelin-v2 --version`.

To build without installing:

```bash
cargo build --release
# Binary at: target/release/javelin-v2
```

## Uninstall

From anywhere:

```bash
javelin-v2 uninstall     # asks first, then hands off to cargo
```

Or directly, which also works from any directory:

```bash
cargo uninstall javelin-v2
```

Either removes the `javelin-v2` command from `~/.cargo/bin`. The source folder
and any `javelin.conf.json` files are left alone. Reinstall with either command
from the Install section above. To reclaim the build space in a local clone,
run `cargo clean` there.

## Usage

Run from the root of your Tauri v2 project (where `src-tauri/` lives):

```bash
javelin-v2
```

On first run, a `javelin.conf.json` will be created and you'll be prompted for any missing values.

## IMPORTANT
Add javelin.conf.json to .gitignore if you enter any sensitive keys into it

### Prerequisites

- Your GitHub repo (and `release_repo` if separate) must have at least one commit pushed. GitHub cannot create release tags on an empty repository.
- Tauri CLI installed (`cargo install tauri-cli --version "^2"` or `@tauri-apps/cli` in your `package.json`)
- For Apple notarization: Xcode command line tools (`xcode-select --install`)

### What it does

1. **Detect platform** — macOS/Linux/Windows, aarch64/x86_64
2. **Read Tauri config** — version and product name from `src-tauri/tauri.conf.json`
3. **Auto-configure** — sets `bundle.targets` to `["app"]` in the Tauri config (javelin handles DMG/installer creation separately)
4. **Load config** — prompts for GitHub credentials, signing key, manifest backend, Apple notarization
5. **Version bump** — Major / Minor / Patch / Current (no bump), plus release notes.
   Writes the new version to `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`
   and `package.json` (each only if present), and puts them all back if the
   release fails. Commit those files after a successful release
6. **Force update option** — deletes existing GitHub release, assets, and git tag to start fresh
7. **Set signing env vars** — `TAURI_SIGNING_PRIVATE_KEY` (v2) and `TAURI_PRIVATE_KEY` (v1 compat)
8. **Build** — runs `cargo tauri build` (falls back to `npx tauri build`), streams output live
9. **Apple notarization** (macOS) — zips `.app`, submits via `xcrun notarytool submit --wait`, staples ticket
10. **Create DMG** (macOS) — builds a compressed DMG from the notarized `.app` using `hdiutil`
11. **Rename artifacts** — tags bundles with platform key (e.g. `MyApp-darwin-aarch64.app.tar.gz`)
12. **GitHub Release** — creates or reuses a release, uploads updater bundle + installer (DMG/exe/deb)
13. **Publish manifest** — to GitHub Gist or custom HTTP endpoint, includes `installer_url` for direct downloads
14. **Save manifest locally** — writes `javelin-manifest-{platform}.json` to project root

### Development mode

When built in debug mode (`cargo run`), javelin looks for `src-tauri/` one directory up (`../src-tauri/`). In release mode it looks in the current directory (`.`).

## Configuration

### javelin.conf.json

Created automatically on first run. All values are prompted interactively if empty.

```json
{
  "github_username": "",
  "github_repo": "",
  "release_repo": "",
  "github_pat": "",
  "secret_key_location": "~/.tauri/myapp.key",
  "secret_key_password": "",
  "manifest_mode": "gist",
  "gist_id": "",
  "manifest_endpoint": "",
  "manifest_auth_header": "",
  "apple_signing_identity": "",
  "apple_id": "",
  "apple_password": "",
  "apple_team_id": ""
}
```

| Field | Required | Description |
|---|---|---|
| `github_username` | Yes | GitHub username or org |
| `github_repo` | Yes | Source code repository name (not full URL) |
| `release_repo` | No | Separate repo for releases. If blank, releases go to `github_repo` |
| `github_pat` | Yes | GitHub Personal Access Token with `repo` and `gist` scopes |
| `secret_key_location` | Yes | Path to Tauri signing private key (supports `~`) |
| `secret_key_password` | Yes | Password for the signing key |
| `manifest_mode` | Yes | `"gist"` or `"custom"` |
| `gist_id` | Gist mode | GitHub Gist ID (auto-created if empty) |
| `manifest_endpoint` | Custom mode | URL to PUT/POST the manifest JSON. Supports `{platform}` placeholder |
| `manifest_auth_header` | No | Auth header for custom endpoint (e.g. `"Bearer <token>"`) |
| `apple_signing_identity` | No | macOS only. e.g. `"Developer ID Application: Name (TEAMID)"` |
| `apple_id` | No | Apple ID email (required if signing identity is set) |
| `apple_password` | No | App-specific password (not your Apple ID password) |
| `apple_team_id` | No | 10-character Apple Team ID |

### Tauri config auto-setup

Javelin automatically sets `bundle.targets` to `["app"]` in your `tauri.conf.json` on each run. This ensures:

- Tauri builds the `.app` bundle and updater files (`.app.tar.gz` + `.sig`)
- DMG creation is handled by javelin (avoids Tauri's `bundle_dmg.sh` which can hang)
- The updater endpoint is set in `plugins.updater.endpoints`

### Manifest modes

**Gist** (default): Publishes the manifest as a GitHub Gist file. The Tauri updater endpoint is set to `https://gist.github.com/{username}/{gist_id}/raw`. If no `gist_id` exists, one is created automatically.

**Custom**: PUTs the manifest JSON to your endpoint. Useful for S3, your own API, static file hosting, etc.

```json
{
  "manifest_mode": "custom",
  "manifest_endpoint": "https://releases.example.com/myapp/manifest.json",
  "manifest_auth_header": "Bearer your-token-here"
}
```

The endpoint URL supports a `{platform}` placeholder if you want per-platform manifest files:

```json
{
  "manifest_endpoint": "https://releases.example.com/myapp/{platform}/manifest.json"
}
```

The custom backend will GET the existing manifest first to preserve other platforms' data, then PUT the updated version. Falls back to POST if PUT isn't supported.

### Manifest format

The manifest follows the Tauri updater format with an additional `installer_url` field:

```json
{
  "version": "1.2.3",
  "notes": "Release notes",
  "pub_date": "2026-03-17T12:30:45Z",
  "platforms": {
    "darwin-aarch64": {
      "signature": "base64_encoded_signature",
      "url": "https://github.com/.../releases/download/1.2.3/MyApp-darwin-aarch64.app.tar.gz",
      "installer_url": "https://github.com/.../releases/download/1.2.3/MyApp-darwin-aarch64.dmg"
    }
  }
}
```

The `installer_url` field is ignored by Tauri's updater (it only reads `signature` and `url`). It's included for custom backends that want to serve a download page alongside update info. The field is omitted if no installer was found.

A copy of the manifest is saved locally as `javelin-manifest-{platform}.json` after each release.

### Force update

During the version bump step, you can enable force mode which will:

- Delete all existing assets on the GitHub release for that version
- Delete the release itself
- Delete the git tag
- Recreate everything fresh

This is useful when re-releasing the same version (e.g. after fixing a build issue).

## Platform support

### Updater bundles

| Platform | Bundle type | Asset name |
|---|---|---|
| macOS aarch64 | `.app.tar.gz` | `{name}-darwin-aarch64.app.tar.gz` |
| macOS x86_64 | `.app.tar.gz` | `{name}-darwin-x86_64.app.tar.gz` |
| Linux x86_64 | `.AppImage.tar.gz` | `{name}-linux-x86_64.AppImage.tar.gz` |
| Linux aarch64 | `.AppImage.tar.gz` | `{name}-linux-aarch64.AppImage.tar.gz` |
| Windows x86_64 | `.nsis.zip` | `{name}-windows-x86_64.nsis.zip` |
| Windows aarch64 | `.nsis.zip` | `{name}-windows-aarch64.nsis.zip` |

### Installer bundles (direct download)

| Platform | Installer | Asset name |
|---|---|---|
| macOS | `.dmg` | `{name}-darwin-aarch64.dmg` |
| Windows | `-setup.exe` | `{name}-windows-x86_64-setup.exe` |
| Linux | `.deb` | `{name}-linux-x86_64.deb` |
| Linux | `.AppImage` | `{name}-linux-x86_64.AppImage` |

Installer bundles are uploaded to the GitHub release alongside the updater bundle and their URL is included in the manifest as `installer_url`.

## Apple notarization

On macOS, if Apple credentials are configured, javelin will:

1. Set `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` env vars before building (Tauri reads these for codesigning)
2. After build, zip the `.app` and submit to Apple's notary service via `xcrun notarytool submit --wait`
3. Staple the notarization ticket to the `.app`
4. Create a compressed DMG from the notarized `.app` with an `/Applications` symlink

To generate an app-specific password: [Apple ID account](https://appleid.apple.com/) > Sign-In and Security > App-Specific Passwords.

## Tauri v1 compatibility

Javelin v2 includes fallbacks for Tauri v1 config structure:

- Reads `package.version` / `package.productName` if top-level fields aren't found
- Writes to `tauri.updater.endpoints` if `plugins.updater` doesn't exist
- Sets both `TAURI_SIGNING_PRIVATE_KEY` (v2) and `TAURI_PRIVATE_KEY` (v1) env vars

## Author

Built and maintained by [Leon Gilroy](https://gilroy.digital)

## License

MIT

## Support

If Javelin saves you time or improves your workflow, you can support its development:

[Donate via Stripe](https://donate.stripe.com/dRm00j5VG9yN3os0Wsfbq05)
