# Using Explorie

## Working with two folders

Click **Split** or press F9 to show the active tab beside the next tab. If only one tab is open, explorie opens a second one at the same location. Click a pane or press F6 to focus it. Each side keeps its own folder history and selection. Leaving split view keeps both tabs open.

- **Copy** (F7) and **Move** (Shift+F7) send the selection to the other folder using the normal conflict policy. The arrow points to the destination.
- **Compare** marks names present on just one side, different item types or link targets, and files with different modification times or sizes. It checks the current level only. It does not read contents, so matching metadata cannot prove identical contents. Comparison pauses during indexed searches.
- **Link navigation** follows the same relative path under both starting folders. Leaving those roots or failing to load the other folder breaks the link. It never creates a missing folder or transfers files.

### Transfer queue

Copy and move jobs run in the background in submission order across windows. Minimize **Operations** to keep browsing. Pausing the active job holds the queue. Cancel a waiting job to remove it immediately. **Retry** resubmits only unfinished items.

Click the speed control in **Operations** to cycle through 1, 5, 10, 25, 50 and 100 MiB/s and **Unlimited**. The limit applies to bytes copied by copy and move jobs in this session. Renames, folder sync and archive operations run independently of the limit.

When quitting during a transfer, **Save queue and close** keeps unfinished copy and move requests in the local recovery journal. The next launch checks source and destination paths before offering **Retry safe**. Partial files restart from the beginning. Review conflicts manually. **Cancel transfers and close** discards pending requests.

### One-way folder sync

Open two separate, non-nested folders. Focus the source and click **Sync** toward the other pane. The dry run compares file contents recursively using SHA-256. Nothing starts selected. Click rows or use ↑, ↓ and Space. **Select new** selects only files missing from the destination. Choose **Review**, check the paths and replacements, then **Apply changes**.

Sync skips hidden entries, links and cloud-only items. It leaves destination-only files alone and omits empty directories. It rechecks each selected file before copying and stops on a mismatch. Stopping keeps completed copies. Replaced files go to Trash or the Recycle Bin. If that fails, the error shows where the previous version was kept.

A sync is one step in Undo. Undo puts replaced files back from the Trash, moves the new copies there, and removes folders the sync created if they are empty. It first checks every file, and changes nothing if one was edited after the sync. If the system can’t say where a replaced file went, Undo is unavailable and you can restore it from the Trash yourself.

Choose **Save profile** in a preview to remember the two paths and their direction locally. Open **Sync profiles…** in split view to remove a pair or preview it again. Every preview scans both folders and starts with an empty selection.

## Instant Search

Press Cmd+P on macOS or Ctrl+P on Windows and choose **Index current folder**. Repeat in other folders or on other drives. Type part of a name to search across those local snapshots. Use ↑ and ↓ to select, Enter to enter a folder or reveal a file, and Shift+Enter to reveal a folder in its parent.

The index stores paths locally and keeps up to 12 recent searches. It holds up to 16 roots, 250,000 paths and 32 MiB of index data. Clear the query to see each folder’s status. **Live** folders track changes after Instant Search opens. Use **Refresh** for changes made while the app was closed, **Manual** folders or a **Refresh needed** warning after a large change. Partial results may omit matches. **Remove** stops tracking a folder. You can also **Clear history** or **Clear index and history**.

## Search filters

Press Ctrl+F or Cmd+F, choose **Filters…**, and combine any of these. A filename is optional.

- **Contains text** looks inside local text files up to 5 MB.
- **Extensions**, and files or folders only.
- **Tag** uses Finder tags on macOS and the `tags` field in `.explorie.json` on Windows.
- **Custom field** such as `status=review`. Field names are exact. Values match case-insensitively, including individual array elements.
- **Size** such as `500 KB` or `1.5 GB`. A number on its own means bytes. Units match the sizes the app shows: 1 KB is 1000 bytes on macOS and 1024 on Windows.
- **Modified** takes a date such as `2026-01-31`, or a relative one such as `today`, `7 days`, `last 2 weeks` or `3 months`. Dates are whole days in your time zone. A month counts as 30 days and a year as 365.

Choose **Include subfolders** to expand the scope. The bookmark button saves the filters and scope as a Smart Folder. Relative dates in a Smart Folder are worked out again each time it runs, so `7 days` keeps moving forward.

## Groups

In List view, open the sort menu and choose **Show groups** to add headings. They follow the current sort: folders and files when sorting by name, one group per file type for kind, size ranges for size, and periods such as Today or Previous 7 days for dates. Sorting by a custom field groups by its value. Groups never change the order of the files.

## Undo and Trash

The Undo tooltip and command palette name the operation that will be reversed. Trash undo is available in the same window during the configured undo period when explorie can identify every moved item in the system Trash or Recycle Bin. Restore refuses to overwrite an existing path. If identification fails, use the system Trash or Recycle Bin to restore the items. Explorie clears that window’s undo and redo history in this case so Undo cannot affect an earlier operation.

## Keyboard shortcuts

Each platform gets its native file manager's conventions: Explorer-style keys on Windows and Finder-style keys on macOS. Every editable shortcut can be rebound in **Settings → Shortcuts**; press `?` in the browser for the live list, including fixed keys.

| Action                                | Windows                        | macOS                         |
| ------------------------------------- | ------------------------------ | ----------------------------- |
| Open selected item                    | `Enter`                        | `Cmd+O` or `Cmd+Down`         |
| Quick Look                            | `Space`                        | `Space`                       |
| Rename                                | `F2`                           | `Return`                      |
| Move to Trash                         | `Delete`                       | `Cmd+Backspace`               |
| Delete permanently                    | `Shift+Delete`                 | `Cmd+Option+Backspace`        |
| Back / Forward                        | `Alt+Left` / `Alt+Right`       | `Cmd+[` / `Cmd+]`             |
| Enclosing folder                      | `Alt+Up` or `Backspace`        | `Cmd+Up`                      |
| Go to folder                          | `Ctrl+G`                       | `Cmd+Shift+G`                 |
| Toggle dual panes                     | `F9`                           | `F9`                           |
| Focus other pane                      | `F6`                           | `F6`                           |
| Copy / Move to other pane             | `F7` / `Shift+F7`              | `F7` / `Shift+F7`              |
| Search files and filter results       | `Ctrl+F`                       | `Cmd+F`                       |
| Instant Search                        | `Ctrl+P`                       | `Cmd+P`                       |
| New folder                            | `Ctrl+Shift+N`                 | `Cmd+Shift+N`                 |
| Copy / Cut / Paste                    | `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | `Cmd+C` / `Cmd+X` / `Cmd+V`   |
| Duplicate                             | `Ctrl+Shift+D`                 | `Cmd+D`                       |
| Copy path as text                     | `Ctrl+Alt+Shift+C`             | `Cmd+Option+Shift+C`          |
| Open in terminal                      | `Ctrl+Alt+T`                   | `Cmd+Option+T`                |
| Undo / Redo                           | `Ctrl+Z` / `Ctrl+Y`            | `Cmd+Z` / `Cmd+Shift+Z`       |
| Show or hide hidden files             | `Ctrl+H`                       | `Cmd+Shift+.`                 |
| List / Grid / Column view             | `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | `Cmd+2` / `Cmd+1` / `Cmd+3`   |
| Refresh                               | `F5`                           | `Cmd+R`                       |
| New window / New tab                  | `Ctrl+N` / `Ctrl+T`            | `Cmd+N` / `Cmd+T`             |
| Close tab (or window on its last tab) | `Ctrl+W`                       | `Cmd+W`                       |
| Next / Previous tab                   | `Ctrl+Tab` / `Ctrl+Shift+Tab`  | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Add or remove favorite                | `Ctrl+D`                       | `Ctrl+Cmd+T`                  |
| Command palette                       | `Ctrl+Shift+P`                 | `Cmd+Shift+P`                 |
| Settings                              | `Ctrl+,`                       | `Cmd+,`                       |
| Connect remote drives                 | `Ctrl+Shift+R`                 | `Cmd+K`                       |
| Keyboard shortcuts                    | `?`                            | `?`                           |
| Close dialogs, menus, or Quick Look   | `Escape`                       | `Escape`                      |

On macOS, explorie also has a native menu bar (File, Edit, View, Go, Window, Help, plus Services, Hide, and Quit) whose key equivalents follow your current shortcuts. The Go menu adds Finder's `Cmd+Shift+H` (Home), `Cmd+Shift+D` (Desktop), and `Cmd+Shift+O` (Documents). Plain `Backspace` does nothing in the browser (as in Finder), and `Cmd+H`, `Cmd+Q`, `Cmd+M`, `Cmd+Tab`, and ``Cmd+` `` keep their standard meanings.

## Custom metadata

explorie reads optional `.explorie.json` files from folders to attach custom fields to entries. A minimal file looks like:

```json
{
  "report.pdf": {
    "status": "review",
    "owner": "Alex",
    "tags": ["finance", "q2"]
  }
}
```

The metadata stays next to your files and is not synced by explorie itself. Renames, batch renames, moves and their undo operations carry custom fields to the resulting filenames. Malformed metadata or conflicting fields at the destination stop the change to preserve both records.

## Remote drives

Remote Drives use the bundled, pinned rclone executable with the user's existing rclone configuration. Choose **Remote Drives → Configure** to open rclone's own interactive setup in a terminal; when it closes, Explorie refreshes the remote list and opens the Add Drive dialog. Explorie never stores provider credentials or OAuth tokens. Encrypted rclone configurations must be unlockable non-interactively through the user's existing rclone environment or password command. Mount processes run only while explorie is open; stable per-profile VFS caches allow interrupted uploads to resume.

On macOS, a connected remote drive is served by `rclone serve nfs` on a fresh random `127.0.0.1` port for as long as it stays connected. Before the administrator-approved helper mounts it as root (with `nosuid,nodev`), the helper checks that the only listener on that port is the requesting user's team-signed rclone, bound to IPv4 loopback. rclone's NFS server has no authentication, though, and doesn't check which user is asking. While a drive is connected, any process on the Mac that finds the port, including software running under other local accounts, can read and change the files in that cloud drive, and other local accounts can browse the mounted volume. Connect remote drives only on Macs whose other accounts and installed software you trust, and disconnect drives you aren't using. Closing this gap needs an authenticated transport, such as an rclone FUSE mount through macFUSE or FUSE-T, or WebDAV with per-mount credentials. That is future work. Windows drives use `rclone mount` with WinFsp instead.
