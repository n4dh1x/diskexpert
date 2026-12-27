<img src="assets/icon.svg" width="64" height="64" alt="DiskExpert icon">

# DiskExpert

Cross-platform multi-filesystem disk and partition utility built with **Tauri v2**, **Rust**, and **React 19 / TypeScript / Tailwind v4**, styled after macOS Disk Utility.

## Features

- **Seamless multi-filesystem resize & upsize:** Shrink, grow, split, merge, create, delete, format, erase (GPT/MBR), and rename partitions.
- **WAL-journaled bidirectional moves:** Automatically shifts contiguous movable downstream partitions right to make space when upsizing, and supports cross-filesystem drag-divider borrowing (e.g., APFS next to exFAT/FAT32/NTFS/ext4).
- **APFS space-sharing volumes:** Inspect, add, and delete APFS volumes inside a container directly from the UI (with optional reserve and quota limits).
- **First Aid & integrity verification:** Read-only `fsck` checks, GPT/MBR CRC32 validation, and partition backup/restore to raw `.img` with SHA-256 verification.
- **Virtual Disk Lab:** Create and test real multi-filesystem `.img` disks safely with zero risk to physical drives.
- **macOS Full Disk Access & streaming elevation:** Uses `sudo -A` with an ephemeral `0700` `SUDO_ASKPASS` dialog to preserve TCC attribution and stream live progress events from `diskexpert-cli --worker`, plus a Step-0 raw-read pre-flight guard and one-click Full Disk Access Settings shortcut.

## Supported Filesystems

| Filesystem | Detect | Shrink | Grow | Move Start LBA | Format | Check | Engine |
|---|---|---|---|---|---|---|---|
| **exFAT** | Yes | Yes | Yes | Yes (WAL) | Yes | Yes | Native Rust + `newfs_exfat` / `fsck_exfat` |
| **FAT32** | Yes | Yes | Yes | Yes (WAL) | Yes | Yes | Native Rust + `newfs_msdos` / `fsck_msdos` |
| **NTFS** | Yes | Yes | Yes | Yes (WAL) | Yes | Yes | Userspace `ntfsprogs` (`mkntfs`, `ntfsresize`, `ntfsfix`) |
| **ext2 / ext3 / ext4** | Yes | Yes | Yes | Yes (WAL) | Yes | Yes | `e2fsprogs` (`mke2fs`, `resize2fs`, `e2fsck`) |
| **APFS** | Yes | Yes | Yes | No (APFS spec) | Yes | Yes | macOS `diskutil` + `fsck_apfs` (plus space-sharing volume management) |
| **HFS+** | Yes | Yes | Yes | No (HFS+ spec) | Yes | Yes | macOS `diskutil` + `fsck_hfs` |

## Safety Protections

- Write-locks internal SSDs, the active boot disk (resolving APFS containers back to physical stores), and mounted system volumes across the simulator, execution engine, CLI worker, Tauri commands, and UI.
- Blocks mutations on firmware/bootloader/recovery GPT partitions (`EFI`, `Apple_APFS_ISC`, `Apple_APFS_Recovery`, `Apple_Boot`, `MSR`, `WinRE`, `BIOS Boot`), even for hand-crafted execution plans.
- Prevents deleting the last volume or any macOS system-role volume (`System`, `Data`, `Preboot`, `Recovery`, `VM`, `Update`, `xART`, `Hardware`) inside an APFS container.
- Keeps read-only inspection, Info, First Aid Verify, Finder reveal, and Backup available on protected disks.
- On macOS, stages `MICROSOFT_BASIC_DATA` and wipes stale partition edges before `diskutil apfs create` to avoid `-69614` errors, and reconciles/clears stale staged queues after partial execution failures.

## Architecture

- [`crates/diskexpert-core`](crates/diskexpert-core) — Pure-Rust GPT/MBR engine, block device abstraction (with macOS `DKIOC*` ioctls and bounce buffering), filesystem engines, WAL mover, simulator/planner, Virtual Disk Lab, and platform guards.
- [`crates/diskexpert-cli`](crates/diskexpert-cli) — CLI and JSONL `--worker` binary invoked with privilege elevation for physical disk mutations.
- [`src-tauri`](src-tauri) — Tauri v2 desktop backend, IPC commands, and streaming `sudo -A` elevation wrapper.
- [`src`](src) — React 19, Zustand, TypeScript, and Tailwind v4 frontend following Apple macOS HIG / Disk Utility layout conventions.
- [`docs/SWIFT_UI_GUIDELINES.md`](docs/SWIFT_UI_GUIDELINES.md) — UI design tokens and SwiftUI HIG reference notes.
- [`scripts/build-ntfsprogs-macos.sh`](scripts/build-ntfsprogs-macos.sh) — Helper script to build userspace `ntfsprogs` on macOS.

## Development

```bash
# Install frontend dependencies
pnpm install

# Run desktop app in dev mode
pnpm tauri dev

# Type-check & build frontend
pnpm typecheck && pnpm build

# Build Rust workspace (core, cli, tauri)
cargo build --workspace

# Run core tests (GPT/MBR + end-to-end multi-filesystem suite)
cargo test -p diskexpert-core --test gpt_tests --test e2e_multi_fs_tests
```

## Releases & Automation

GitHub Actions automatically runs [CI](.github/workflows/ci.yml) on pushes to `main` and pull requests, and runs [Release](.github/workflows/release.yml) whenever a `v*` tag is pushed (or via `workflow_dispatch`). Release builds bundle the `diskexpert-cli` sidecar inside each platform package (macOS arm64/x86_64 `.dmg` & `.app.tar.gz`, Linux `.deb`/`.rpm`/`.AppImage`, Windows `.msi`/`-setup.exe`, plus standalone CLI archives) and attach `SHA256SUMS.txt`.

```bash
# Build a local release bundle with the diskexpert-cli sidecar
pnpm tauri:release

# Bump version across package.json, tauri.conf.json, and Cargo.toml, commit, tag, and push
pnpm release:bump patch --tag --push
# Also supports: minor, major, or explicit X.Y.Z
```

## License

MIT
