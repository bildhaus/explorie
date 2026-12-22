<p align="center">
  <img src="apps/desktop/native-assets/icons/icon.png" alt="explorie logo" width="128" height="128">
</p>

# explorie

**A fast, local-first file manager for macOS and Windows.**
No telemetry, no paywalls, MIT-licensed, and built to be easy to read and customize.

[Download](https://github.com/bildhaus/explorie/releases/latest) · [User guide](docs/guide.md) · [Development](docs/development.md) · [Integrations](docs/plugins.md)

![List view grouped by date, with a Markdown preview beside it](docs/images/list-and-preview.png)

![Two folders side by side, one as a grid and one as a grouped list](docs/images/dual-panes.png)

> **Early release.** Automated upgrade tests pass on both platforms, but some hands-on checks are still in progress. Back up important files, and try folder sync on disposable copies first.

## Features

**Browse**

- List, Grid and Finder-style Column views, tabs, and two folders side by side.
- Sort by name, kind, size, date or any custom field, with optional group headings in List view.
- Instant Search across indexed folders, plus filters for text inside files, tags, sizes and dates that you can save as Smart Folders.
- Themes, accent colors, fonts, density and UI scale. Every editable shortcut can be rebound.

**Preview**

- Quick Look for images, audio, video, PDFs, highlighted code, archives and more, with an index sheet for a whole selection.
- On macOS, system previews also cover HEIC, camera RAW, Office and iWork files.

**Move files safely**

- Copies are staged and never silently overwrite. Moves between volumes are verified before the original is removed, and replaced items go to the Trash.
- Pause, resume, queue and speed-limit transfers. Unfinished ones can be picked up after a restart or crash.
- One-way folder sync with a content-checked preview where nothing is selected for you.
- Undo and redo for file operations, including moves to the Trash.

**Work with everything else**

- Open and create ZIP, 7z and TAR archives. Extract RAR, ISO, DMG, CAB, MSI and more with the bundled 7-Zip.
- Connect existing rclone remotes as native drives.
- Optional Git, Syncthing and Obsidian integrations, off until you enable them.
- Custom fields per file in plain `.explorie.json`.

## Install

| Platform | Download | Notes |
| --- | --- | --- |
| **macOS 13+**, Apple silicon | `explorie-<version>-macos-arm64.dmg` | Signed and notarized. Open it and drag Explorie to Applications. |
| **Windows 10/11**, x64 | `explorie-<version>-windows-x64-setup-unsigned.exe` | Per-user installer. It isn't code-signed, so Windows may warn about an unknown publisher. |

Get both from [GitHub Releases](https://github.com/bildhaus/explorie/releases/latest). Explorie checks for new versions at startup, and asks before it updates itself. Your settings are kept.

On Windows, **Settings → System Integration** can make Explorie the app that opens folders, and can change it back.

### Optional helpers

Explorie works without these. Each one adds previews for more formats.

| Helper | Adds | Install |
| --- | --- | --- |
| **FFmpeg** | Video playback, and video thumbnails on Windows | `brew install ffmpeg` or `winget install ffmpeg` |
| **LibreOffice** | Office and OpenDocument previews (optional on macOS) | `brew install --cask libreoffice` or [libreoffice.org](https://www.libreoffice.org) |
| **ImageMagick** | HEIC, TIFF and PSD previews (optional on macOS) | `brew install imagemagick` or `winget install ImageMagick.ImageMagick` |

## Build from source

You need Node.js 22 or 24, pnpm 9 and Rust. The [development guide](docs/development.md) has exact versions and platform notes.

```bash
git clone https://github.com/bildhaus/explorie.git
cd explorie
pnpm install          # release-script tooling
pnpm prepare:native   # pinned native helpers and 7-Zip
pnpm desktop:dev      # run the app
```

## Security and privacy

- **No telemetry.** Diagnostics stay on your computer. Exports hide paths and sensitive values, but read a report before you share it.
- **Files change only when you ask.** Explorie writes for actions you start, such as rename, copy, sync or metadata edits, and to keep its own settings.
- **Remote drive credentials stay in rclone.** Explorie never stores provider passwords or OAuth tokens.
- **On macOS, a connected remote drive isn't private to your account.** Other apps and accounts on the same Mac may be able to read and change its files while it's connected. Connect drives only on Macs you trust, and disconnect them when you're done. [How this works](docs/guide.md#remote-drives)

Report vulnerabilities through [GitHub private vulnerability reporting](https://github.com/bildhaus/explorie/security/advisories/new). If that isn't available, open a public issue that asks for a private contact and leaves out the details. Don't post file contents, private paths or credentials in public issues.

If you ship a fork, review the path protections and the packaged helper binaries first.

## Known limitations

- Drag and drop with other apps, multiple displays on Windows, and remote drives still need more testing on real machines.
- Video playback needs FFmpeg. Without it, Explorie tells you what to install.
- On Windows, Office previews need LibreOffice, and HEIC, TIFF and PSD previews need ImageMagick.
- Linux is only compile-checked. The app exits at startup there.

## Third-party licenses

explorie source code is MIT-licensed. The authoritative dependency graph is primarily MIT, Apache-2.0, Apache-2.0/MIT dual-licensed, BSD-2-Clause, BSD-3-Clause, ISC, MIT-0, and compatible permissive licenses.

Notable runtime and UI dependencies include GPUI, AccessKit, and Rust crates for filesystem, archive, tracing, local media decoding, and platform integration. Explorie bundles rclone v1.74.4 under its MIT license and includes the license in packaged applications. Windows packages also include the official, unmodified WinFsp installer: **WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos**, [source and license](https://github.com/winfsp/winfsp). Optional external helpers such as FFmpeg, LibreOffice, and ImageMagick are not bundled; their own licenses apply to user-installed copies.

The bundled [7-Zip](https://www.7-zip.org/) 26.03 engine is copyright Igor Pavlov and distributed under LGPL-2.1-or-later with the additional BSD notices and unRAR restriction in its [license](https://www.7-zip.org/license.txt). Its license, LGPL text and attribution are included in packaged applications; exact corresponding source is included in each installed application's licenses directory. Explorie's own source remains MIT-licensed. The fallback streams decoded bytes through Explorie's existing path checks, byte limits and staged extraction; it never delegates output-path creation to 7-Zip. Archives with ambiguous names, unsupported links or alternate streams are rejected. Formats that omit decoded sizes may show zero in inspection until extracted. Existing archive creation and ZIP/7z/TAR/RAR extraction continue to use the Rust integrations.

App icons and sample assets in this repository are project assets unless replaced before release.

## License

[MIT](LICENSE). Contributions, forks and experiments are welcome.
