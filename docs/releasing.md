# Releasing Explorie

How maintainers check, sign and publish a release. For building from source, see [development.md](development.md).

## Release checklist

Run:

```bash
cargo install cargo-audit --locked # once per machine
pnpm release:check
```

The command writes local evidence under `.release-checks/`, which is ignored by git. It requires a clean, version-aligned working tree; runs dependency audits, Rust formatting, the full workspace tests, strict clippy, and a locked GPUI release build; then verifies the executable under the workspace `target/release` directory.

Windows and macOS builds check the latest published GitHub Release automatically. Updates use the exact platform asset and refuse to install unless its size and SHA-256 match GitHub's release asset size and SHA-256 digest, and, once an update signing key is configured (see [Update signing](#update-signing)), unless its detached ed25519 signature verifies against the key compiled into the running app; failed checks leave the installed app untouched. Windows updates run the per-user installer, replace the installed files, remove the installer, and reopen Explorie. macOS updates additionally require the downloaded DMG and app to pass Developer ID, Gatekeeper, bundle-ID, version, and signing-team checks before a staged bundle swap; failures roll back to the old app, while success removes the DMG and backup before reopening. Windows Authenticode signing is intentionally not part of the release contract. Releases remain immutable and version-tag based. Bump the matching versions in the root package and GPUI Cargo manifest, merge the candidate commit to `main`, and wait for its `CI Gate` to pass before pushing a new `v<version>` tag. That immutable tag builds the candidate packages once and attaches them to a draft release. After those exact assets pass the real-machine checklist below, manually dispatch the release workflow from that tag with the Windows and macOS attestations and the two tested artifact SHA-256 values. The protected publish job verifies those hashes against the existing draft before publishing it without rebuilding. Existing releases, assets, and tags are never replaced; failures are fixed in a new version.

Protect `v*` tags against update/deletion, require `CI Gate` on `main`, protect the `release-signing` and `release-publish` environments, and enable immutable releases in the GitHub repository settings before public distribution.

macOS releases require these signing secrets:

- macOS: base64-encoded P12 in `APPLE_CERTIFICATE`, plus `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.

The release workflow publishes an explicitly named unsigned per-user Windows x64 installer, a signed/notarized macOS arm64 DMG. Windows packages intentionally remain unsigned, so SmartScreen or antivirus warnings are expected. CI installs, launch-smokes, and uninstalls the Windows package; publication additionally requires explicit proof that both candidates passed disposable filesystem operations on real machines.

Each `v<version>` draft contains exactly two assets: `explorie-<version>-windows-x64-setup-unsigned.exe` and `explorie-<version>-macos-arm64.dmg`.

### Update signing

GitHub's SHA-256 digest comes from the same API response as the download, so on its own it only proves the bytes match what the GitHub account published. Update signing adds an independent check: the release workflow signs both installers with an offline-generated ed25519 key, and the updater refuses any payload whose signature does not verify against the public key embedded at build time. This matters most for the unsigned Windows installer, which the updater runs silently.

Signatures use [minisign](https://jedisct1.github.io/minisign/)'s prehashed format. They are carried as machine-readable lines inside a hidden `<!-- explorie-update-signatures ... -->` block in the release notes (`explorie-signature <asset-name> <signature> <global-signature>`), so each release still has exactly two assets. Each signature's trusted comment is `explorie-update <asset-name>`, which binds it to one version and platform.

To turn signing on:

1. Generate a key pair offline with `minisign -G -p update-signing-key.pub -s update-signing.key` (or `rsign generate`). Keep the password-protected secret key in your password manager, not in the repository.
2. Store the full contents of `update-signing.key` as the `UPDATE_SIGNING_KEY` secret of the `release-signing` environment, and its password as `UPDATE_SIGNING_KEY_PASSWORD`. The candidate job now runs in that environment, so any reviewers that environment requires also gate the draft.
3. Replace `crates/native-services/update-signing-key.pub` with the generated public key file and ship it in a release. Builds can instead take the key from the `EXPLORIE_UPDATE_PUBLIC_KEY` environment variable at compile time.

When a public key is compiled in, every update on every platform must carry a valid signature. The candidate job fails if the public key and `UPDATE_SIGNING_KEY` don't match or if the secret is missing, and the candidate and publication checks verify the signatures in the draft notes. **A version tag does not build until the public key is checked in**: the first release job runs `node scripts/update-signatures.mjs require-key` and stops without one. Without a key (for example in development builds) updates keep the SHA-256-only behavior and the notes are left unchanged. `node scripts/update-signatures.mjs verify --notes <notes.md> <installer>...` checks a release by hand. To rotate the key, ship the new public key in a release that is still signed with the old key, then sign the following releases with the new key. Anyone who installs a build that predates the embedded key updates once through the SHA-256-only path.

Integration ZIPs and catalogs stay inside the build and installed app. Build checksum files remain internal CI evidence. Candidate and publication checks verify that GitHub exposes exactly the two expected installers and that their sizes and SHA-256 digests match the uploaded bytes; publication also requires the exact hashes attested on real machines.

### Candidate QA

After the tag workflow creates the draft, run `pnpm qa:candidate` on each real machine from the QA checkout matching the draft version. Use an authenticated GitHub CLI with draft access, Git, Rust and Node. Quit Explorie first. Windows needs PowerShell 7 and a clean disposable test account because Inno Setup registers a per-user installation. macOS needs Apple Silicon and Xcode command-line tools. The Mac run uses a temporary home.

The command verifies both draft downloads, simulates GitHub’s published URLs **in memory** through the Rust updater, and checks that the previous version finds both assets while the candidate ignores itself. It installs the latest public release, then runs its Mac replacement helper or the Windows installer with the updater’s exact flags. It checks the installed version, changed settings, payload cleanup and relaunch. A separate disposable profile exercises folder forwarding, forced exit, restored navigation history, disabled plugin defaults and startup of the three bundled integrations with a changing Git folder. Windows also runs the interactive system-open test. Results go under `.release-checks/v<version>/upgrade-<platform>-draft.json`. Compare the hashes with the candidate before recording the observed checks.

The read-only **Candidate upgrade QA** workflow runs the packaged tests on both hosted platforms after a successful tag build. It uses release build artifacts and their checksums because its token cannot read drafts. On hosted Windows it also checks registration, removal and uninstall restoration of the folder handler. Hosted results never fill real-machine attestations.

**Before publication**, record a successful real-machine upgrade as `automaticUpdateReplacedCleanedAndReopened`. The previous public app cannot discover a draft on GitHub. **After publication**, `pnpm qa:published` checks the anonymous latest-release feed against the exact tested hashes in the proof file. This step runs automatically on tags containing the updated publish workflow. For older tags including v0.0.2 run it from the QA checkout. Verify the actual update prompt on a retained previous install once the release is public.

Complete these remaining interactive checks before publication:

- Launch the generated app on the target OS.
- Open folders in List, Grid, and Column views.
- Preview text, image, PDF/document, video, archive, and unsupported files.
- Exercise copy, move, rename, delete/trash, undo/redo, archive, and extract flows on disposable files.
- Reopen the app and confirm persisted settings.
- Confirm Windows and macOS packaged-app behavior on real machines.
- Install the Windows package, verify the completion-page cleanup removes the downloaded installer, verify the System Integration toggle routes folder opens to Explorie and restores the prior handler when disabled or uninstalled, and confirm the unsigned warning is expected. Install the macOS package, verify Explorie offers to eject the mounted release image and moves its DMG to Trash, and verify signing/notarization plus both installer SHA-256 digests.

Create a per-candidate real-machine evidence file with `pnpm platform:proof:init`, fill in the exact artifact names and SHA-256 hashes, then mark each observed check. `pnpm platform:proof:verify` rejects wrong artifact names, missing Windows multi-window/DnD/mixed-DPI/crash/folder-handler proof, and missing macOS multi-window/DnD/multi-monitor/crash/signing/notarization/Gatekeeper proof. It prints the two tested hashes to paste into the protected publication dispatch. The evidence stays under ignored `.release-checks/`; archive it alongside the candidate checksums before enabling the workflow attestations.

On macOS versions that keep Finder as the folder handler (macOS 26 refuses every change to it), Settings ▸ System Integration disables the folder toggle and says why; record that reason as the macOS section's `folderIntegrationUnavailable` and set `folderIntegrationEnabled` and `folderIntegrationDisabled` to `"not-applicable"`. No other check can be waived this way.

Both platforms also require remote-drive lifecycle and bundled-integration activation proof. Enable each included integration from a fresh profile with no package downloads, verify disabled defaults and persistence after restart, and exercise Git folder navigation during filesystem changes. Use disposable files for remote writes and confirm disconnect/reconnect behavior.

Only the first `bildhaus/explorie` release at `0.0.1` may record an updater exemption: add `"firstRelease": { "reason": "First public Bildhaus release; no previous GPUI release to upgrade from" }` to the evidence file and set each platform's `automaticUpdateReplacedCleanedAndReopened` check to `"not-applicable"`. Every other check remains mandatory. Omit `firstRelease` for subsequent releases; `0.0.2` and later must pass the real upgrade check.

## License evidence

Before publishing a binary distribution, regenerate dependency license evidence from the final release repository and artifact build:

```bash
pnpm licenses list
cargo metadata --format-version 1
```
