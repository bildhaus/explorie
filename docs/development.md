# Developing Explorie

How to build, test and find your way around the code. For publishing a release, see [releasing.md](releasing.md).

## Quickstart

```bash
git clone https://github.com/bildhaus/explorie.git
cd explorie

pnpm install                             # install release-script tooling
pnpm prepare:native                      # prepare pinned native helpers and 7-Zip
pnpm desktop:dev                         # run the native GPUI desktop app

cargo run -p explorie-cli -- --help      # CLI help (listing and ffmpeg-preview)
```

## Requirements

| Dependency  | Version               | Installation                                                           |
| ----------- | --------------------- | ---------------------------------------------------------------------- |
| **Node.js** | 22.23.4+ (22.x) or 24.22.1+ (24.x)              | [nodejs.org](https://nodejs.org) or `winget install OpenJS.NodeJS.LTS` |
| **pnpm**    | 9.x                   | `npm install -g pnpm` or `corepack enable`                             |
| **Rust**    | 1.98.0 (2024 edition) | [rustup.rs](https://rustup.rs)                                         |

`cargo-watch` is optional and enables hot reload (`cargo install cargo-watch`). The optional preview helpers are listed in the [README](../README.md#optional-helpers).

### Platform notes

- **Windows:** Targets Windows 10/11 and has no WebView2 dependency. When Remote Drives first need WinFsp, Explorie offers the bundled official installer with a native administrator prompt.
- **macOS:** Builds target macOS 13+ and require Xcode Command Line Tools. Remote Drives use an administrator-approved, bundle-contained mount helper. Do not treat macOS as release-ready until the signed package passes the real-machine checklist below.

## Repository layout

```
apps/
  desktop/
    gpui/                  # Native GPUI desktop application
    native-assets/         # Shared icons, sidecars, installers, licenses, macOS helpers
  cli/                     # CLI binary (Rust)
crates/
  core/                    # Rust business logic for listing, sizes, metadata
  native-services/         # jobs, previews, recovery, remote drives, OS integration
  ffmpeg-wrapper/          # FFmpeg command builder
sample/                    # Demo data + .explorie.json examples
```

## Tech stack

- **UI/Desktop:** Native GPUI pinned to an exact Zed revision with AccessKit semantics; Rust 2024 edition.
- **CLI:** Rust binary sharing the core crate, with listing and FFmpeg command-preview modes.
- **Libs:** `crates/core` (filesystem, metadata, archives, and file operations), `crates/native-services` (desktop jobs and OS integration), and `crates/ffmpeg-wrapper` (FFmpeg command builder).
- **Tests:** Rust unit/integration tests, GPUI-native rendered/input fixtures, and packaged-runtime smoke checks.

## Commands and scripts

### Development

| Command           | Description                                     |
| ----------------- | ----------------------------------------------- |
| `pnpm dev`        | Run the native GPUI desktop app                  |
| `pnpm dev:watch`  | Dev with Rust hot reload (requires cargo-watch) |
| `pnpm rust:watch` | Watch Rust crates and run tests on change       |

### Development Setup

- **macOS without the Metal toolchain:** GPUI compiles its shaders with Xcode's `metal` tool. With only the Command Line Tools installed, add `--features runtime-shaders` to GPUI commands (`cargo run -p explorie-gpui --features runtime-shaders`), or `--features explorie-gpui/runtime-shaders` to workspace-wide ones such as clippy. CI and releases precompile shaders, so never enable it there.
- **Fast local builds without the heavy preview backends:** 3D, audio, SQLite, Parquet/Arrow, font, and email previews are cargo features of `explorie-gpui` (forwarded to `explorie-native-services`) that are on by default, so plain `cargo build`/`cargo test` and every release build include all of them. Leaving them out skips their largest dependencies, including assimp's C++ build, so no CMake is needed: `cargo run -p explorie-gpui --no-default-features --features runtime-shaders` (drop `--features runtime-shaders` if you have the Metal toolchain or are not on macOS). Add single backends back with, for example, `--features preview-sqlite`. Files a build cannot preview are still detected: their preview says the backend isn't included in this build, 3D models keep their file icon instead of a thumbnail, and videos play without sound. CI lints this reduced build.
  - `preview-3d`: 3D model previews and thumbnails (glTF/GLB, OBJ, STL, PLY, 3MF, FBX) through assimp, which builds from C++ source with CMake.
  - `preview-audio`: audio playback and video soundtracks (rodio and Symphonia; needs ALSA headers on Linux).
  - `preview-columnar`: Parquet and Arrow IPC/Feather table previews (the Apache Arrow and Parquet crates).
  - `preview-sqlite`: SQLite database previews (bundled SQLite, compiled from C).
  - `preview-fonts`: TTF, OTF, WOFF, and WOFF2 font specimens.
  - `preview-mail`: `.eml` email previews.
  - `full-previews`: all of the above; the default.
- **Prepare 7-Zip before running tests:** `node scripts/prepare-7zip.mjs` downloads and verifies the pinned 7-Zip that archive tests and GPUI builds use (`pnpm prepare:native` also fetches rclone and WinFsp). `release` and `ci` GPUI builds fail without it.
- **Run tests like CI with [cargo-nextest](https://nexte.st):** `cargo nextest run --workspace` runs every test in its own process and in parallel, and kills any test that runs longer than three minutes (`.config/nextest.toml`). Plain `cargo test` still works, but it runs a crate's tests as threads of one process. Doctests need `cargo test --doc`.
- **Use a short, canonical `TMPDIR` for tests, like CI:** macOS's default `/var/folders/…/T` is long and sits behind the `/var` → `/private/var` symlink, which filesystem-safety tests (canonical paths, link-ancestor checks) are sensitive to. For example: `mkdir -p /private/tmp/explorie-tests && TMPDIR=/private/tmp/explorie-tests cargo test --locked -p explorie-core`.
- **Cargo profiles:**
  - `dev` builds workspace crates at `opt-level = 0` for fast incremental rebuilds and dependencies at `opt-level = 2`, so image, archive, and PDF decoding stay usable in debug runs. The first build after changing these settings recompiles every dependency once.
  - `release` (thin LTO, one codegen unit) is what `pnpm desktop:build` and tagged releases ship. It keeps `panic = "unwind"`: preview decoders and background jobs rely on `catch_unwind`, and the build fails if a profile switches to `abort`.
  - `ci` is `release` without LTO and with 16 codegen units, for fast optimized PR builds. Like `release`, it needs the prepared 7-Zip and an `EXPLORIE_PLUGIN_CATALOG` from `node scripts/package-plugins.mjs`; `cargo build -p explorie-gpui --profile ci` then writes to `target/ci/`.
- **Fuzzing (optional):** `fuzz/` holds cargo-fuzz targets for the 7-Zip listing parser, archive path validation, `.explorie.json` custom fields, and plugin protocol frames. Run them with `cargo install cargo-fuzz`, then `cargo +nightly fuzz run <target>`. A weekly workflow also runs each target.

### Building & Testing

| Command              | Description                                                            |
| -------------------- | ---------------------------------------------------------------------- |
| `pnpm desktop:build` | Build the GPUI app for production                                      |
| `pnpm release:check` | Run local release-candidate checks and write `.release-checks` reports |
| `pnpm test`          | Run the complete authoritative Rust workspace                          |
| `pnpm test:rust`     | Run the complete authoritative Rust workspace                          |
| `pnpm lint`          | Check Rust formatting and strict workspace clippy                      |

For release-candidate verification, run `pnpm release:check` and follow the [release checklist](releasing.md#release-checklist).

To measure GPUI listing-state updates at 10,000 and 100,000 entries, including sorting, refreshing, and filtering with every file selected:

```bash
cargo test --locked -p explorie-gpui records_large_folder_interaction_baselines --release -- --ignored --nocapture
```

Set `EXPLORIE_BENCH_COUNTS` to comma-separated sizes for smaller comparisons. These in-memory fixtures measure browser-state work; filesystem enumeration, preview decoding, and GPU frame time are excluded. Compare revisions using the same machine, toolchain, profile, and fixture sizes.

To measure List and Grid draws while scrolling with 10,000 and 100,000 files selected:

```bash
cargo test --locked -p explorie-gpui records_large_selection_render_baselines --release -- --ignored --nocapture
```

This uses GPUI's native test runtime at an 800×600 viewport and checks that drawing does not construct multi-file drag payloads. It measures CPU layout/paint work, not GPU presentation time.

### CLI

```bash
cargo run -p explorie-cli -- --help
explorie [--with-sizes] [path]                           # List directory
explorie ffmpeg-preview in.mp4 out.webm --vf scale=1280:720  # Preview FFmpeg args
```

## Environment variables

| Variable   | Default                    | Description               |
| ---------- | -------------------------- | ------------------------- |
| `RUST_LOG` | `info,explorie_core=debug` | Rust logging level filter |
