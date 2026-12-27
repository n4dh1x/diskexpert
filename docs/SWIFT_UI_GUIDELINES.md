# DiskExpert — macOS SwiftUI & Human Interface Guidelines

This document serves two purposes:
1. **Design system contract** for the current Tauri v2 desktop UI (modeled on Apple Disk Utility and macOS Human Interface Guidelines).
2. **Implementation blueprint** for building a 100% native macOS **SwiftUI** frontend powered by `diskexpert-core` (via `diskexpert-cli --worker` JSON-RPC + optional `SMAppService` privileged LaunchDaemon helper, or UniFFI bindings).

---

## 1. Window Chrome & Spatial Layout

- **Full-height sidebar + unified toolbar**:
  - Use `NavigationSplitView` (`sidebarColumnWidth(min: 230, ideal: 260, max: 320)`) with `.windowStyle(.hiddenTitleBar)` (in Tauri: `"titleBarStyle": "Overlay"`, `"hiddenTitle": true`).
  - Leave a **top safe-area inset (`pt-9` / `36px`)** above the sidebar header so the macOS close/minimize/zoom traffic-light buttons nestle cleanly inside the translucent sidebar.
  - Mark the empty header regions draggable (`.gesture(WindowDragGesture())` or `data-tauri-drag-region`) so users can move the window from anywhere along the unified toolbar.
- **Hierarchy (Disk → Partition → Free Space)**:
  - Group sidebar sections strictly by trust/locality: **Virtual Disk Lab** (safe sandboxed `.img` files with `lab_id`), **Disk Images** (user-opened `.img`), **Internal Drives**, **External Drives**.
  - Never display macOS synthesized APFS container pseudo-disks (`disk3`, `disk5`) as standalone lab or raw drives.
- **One primary action bar**:
  - Place high-frequency disk-level commands in the unified toolbar: View Toggle (`Bar` / `Pie`), **First Aid**, **+ Partition**, **Resize**, **Erase Disk**, **Format**, **Info**, **Engines**, and **Queue** (with badge count).
  - Place contextual partition-level commands in a compact action bar directly above the Partition Table (**Resize / Split**, **Rename**, **Format**, **Merge Left**, **Backup / Restore**, **First Aid**, **Mount / Unmount**, **Delete**).

---

## 2. Typography & Numeric Telemetry

- **System typeface**: Always use `SF Pro Text` / `SF Pro Display` (`system-ui`, `-apple-system`) for native macOS legibility.
- **Monospaced digits everywhere**: Every byte size, LBA offset, sector count, throughput figure, and SHA-256 hash **MUST** use `.monospacedDigit()` (CSS: `font-variant-numeric: tabular-nums`) so numbers never jitter horizontally during slider/divider drags or live progress updates.
- **Scale**:
  - Disk title: `20pt` Semibold (`tracking: -0.02em`)
  - Sheet / modal title: `15pt` Semibold
  - Body / form controls: `12–13pt` Regular/Medium
  - Section headers (sidebar / table): `11pt` Semibold uppercase (`+0.06em` tracking)
  - Badges & LBA telemetry: `10–11pt` SF Mono

---

## 3. Color, Materials & Accessibility

- **Translucent vibrancy (with reduced-transparency fallback)**:
  - Sidebar uses `.ultraThinMaterial` (CSS: `backdrop-filter: blur(...)`) over neutral light (`#EBEDF0`) / dark (`#181A1F`) chrome.
  - Honor `@Environment(\.accessibilityReduceTransparency)` / `prefers-reduced-transparency` with solid surface fills.
  - Content cards use clean elevated surfaces (`#FFFFFF` light / `#1E2026` dark) separated by hairline strokes (`rgba(15,23,42,0.08)` light / `rgba(255,255,255,0.08)` dark) rather than heavy drop shadows.
- **Semantic Filesystem Palette (single source of truth)**:
  | Filesystem | Accent Hex | Usage Rule |
  |---|---|---|
  | **APFS** | `#2563EB` | Used-space fill opaque; free-space tint 22% alpha |
  | **exFAT** | `#0D9488` | Primary DiskExpert app accent + exFAT badge |
  | **NTFS** | `#4F46E5` | Indigo |
  | **FAT32** | `#D97706` | Amber |
  | **ext4 / ext3 / ext2** | `#059669` / `#10B981` / `#34D399` | Emerald family |
  | **HFS+** | `#E11D48` | Rose |
  | **Unallocated** | Hatched neutral | Always clickable to open **New Partition** |
- **Reduced motion**: Honor `@Environment(\.accessibilityReduceMotion)` / `prefers-reduced-motion` — disable spinner loops and transition slides when active.
- **Contrast**: All primary/destructive buttons and labels must maintain WCAG AA `>= 4.5:1`.

---

## 4. Direct-Manipulation Partition Controls

- **Snap to 1 MiB boundaries** (`2048` 512-byte sectors) during every drag interaction.
- **Clamp live** against real filesystem `ResizeLimits` (`min_bytes`, `max_bytes`, FAT32 `65,525`-cluster floor, and non-movable APFS/HFS+ start LBAs).
- **Show floating telemetry pill** while dragging (e.g., `Divider → 160.0 MiB / 96.0 MiB`).
- **Make free space visibly actionable**: hover cursor + `"+ Create"` hint inside hatched unallocated segments so creating partitions feels effortless.
- **Keyboard accessibility**: support arrow-key stepping (`1 MiB` plain, `64 MiB` with `⇧Shift`) on resize sliders and segmented pickers.

---

## 5. Safety, Staging Queue & Destructive UX

1. **Stage first, apply deliberately**: Dragging dividers, creating partitions, formatting, renaming, or erasing disks **never** writes immediately to disk — everything enters the **Pending Operations Queue** with a live simulated layout preview and **Dry-Run Simulation**.
2. **Apple HIG button order**: Always place **`Cancel`** to the **left** and the action button (**`Stage Erase`**, **`Confirm & Execute`**) to the **right**.
3. **Destructive color coding**: Reserve red (`#DC2626` / `#F87171`) strictly for data-destroying actions (**Erase Disk**, **Format**, **Delete**, **Restore Image**).
4. **Boot-volume protection**: Visually lock `/` and system volumes with a warning shield and disable Erase / Unmount / Move / Delete controls outright.
5. **Privilege separation**: Never run the GUI process as `root`. Run Virtual Disk Lab `.img` operations unprivileged; spawn `diskexpert-cli --worker` via `SMAppService` LaunchDaemon / `osascript` admin authorization only for physical drives.
6. **Crash-recovery prominence**: If incomplete WAL move journals exist in `~/.diskexpert/journals/`, display a persistent amber banner at the top of the window until resumed or resolved.

---

## 6. Standard macOS Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `⌘ N` | New Partition (on largest unallocated region) |
| `⌘ ⇧ E` | Erase Disk sheet |
| `⌘ ⇧ F` | First Aid sheet (verify/repair) |
| `⌘ I` | Disk / Partition Inspector |
| `⌘ R` | Refresh drives & capabilities |
| `⌘ Z` | Undo last staged operation (when queue open) |
| `Esc` | Dismiss active sheet / drawer |

---

## 7. Native SwiftUI Implementation Blueprint

### App Shell (`NavigationSplitView` + Unified Toolbar)

```swift
import SwiftUI

@main
struct DiskExpertApp: App {
    @State private var model = DiskStoreModel()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environment(model)
                .frame(minWidth: 1000, minHeight: 640)
        }
        .windowStyle(.hiddenTitleBar)
        .windowToolbarStyle(.unified(showsTitle: false))
        .commands {
            CommandMenu("Disk") {
                Button("New Partition…") { model.showCreateSheet = true }
                    .keyboardShortcut("n", modifiers: .command)
                Button("First Aid…") { model.showFirstAidSheet = true }
                    .keyboardShortcut("f", modifiers: [.command, .shift])
                Button("Erase Disk…") { model.showEraseSheet = true }
                    .keyboardShortcut("e", modifiers: [.command, .shift])
                Divider()
                Button("Show Inspector") { model.showInspector.toggle() }
                    .keyboardShortcut("i", modifiers: .command)
                Button("Refresh Drives") { Task { await model.refreshAll() } }
                    .keyboardShortcut("r", modifiers: .command)
            }
        }
    }
}
```

### Content View with Sidebar, Inspector & Disk Utility Toolbar

```swift
struct ContentView: View {
    @Environment(DiskStoreModel.self) private var model

    var body: some View {
        @Bindable var model = model
        NavigationSplitView {
            SidebarView()
                .navigationSplitViewColumnWidth(min: 230, ideal: 260, max: 320)
        } detail: {
            if let disk = model.selectedDisk {
                DiskOverviewView(disk: disk)
            } else {
                ContentUnavailableView(
                    "No Disk Selected",
                    systemImage: "externaldrive",
                    description: Text("Select a drive or create a Virtual Disk Lab image.")
                )
            }
        }
        .inspector(isPresented: $model.showInspector) {
            if let disk = model.selectedDisk {
                DiskInspectorView(disk: disk, partition: model.selectedPartition)
                    .inspectorColumnWidth(min: 260, ideal: 300, max: 360)
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .principal) {
                Picker("View", selection: $model.vizMode) {
                    Label("Bar", systemImage: "rectangle.split.3x1").tag(VizMode.bar)
                    Label("Pie", systemImage: "chart.pie").tag(VizMode.pie)
                }
                .pickerStyle(.segmented)
            }
            ToolbarItemGroup(placement: .primaryAction) {
                Button { model.showFirstAidSheet = true } label: {
                    Label("First Aid", systemImage: "stethoscope")
                }
                Button { model.showCreateSheet = true } label: {
                    Label("Partition", systemImage: "plus.rectangle.on.rectangle")
                }
                .disabled(!model.canCreatePartition)
                Button { model.showResizeSheet = true } label: {
                    Label("Resize", systemImage: "arrow.left.and.right")
                }
                Button(role: .destructive) { model.showEraseSheet = true } label: {
                    Label("Erase", systemImage: "eraser")
                }
                .disabled(model.selectedDisk?.isBootDisk ?? true)
                Button { model.showQueueSheet = true } label: {
                    Label("Queue (\(model.stagedOps.count))", systemImage: "checklist")
                }
            }
        }
    }
}
```

### Inset-Grouped Erase Disk Sheet (`Form` + `.formStyle(.grouped)`)

```swift
struct EraseDiskSheet: View {
    let disk: DiskInfo
    @Environment(\.dismiss) private var dismiss
    @State private var scheme: PartitionScheme = .gpt
    @State private var filesystem: FilesystemKind? = .exfat
    @State private var volumeName = "UNTITLED"
    @State private var zeroHeaders = true
    let onStage: (StagedOperation) -> Void

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section("Erase \(disk.name)") {
                    TextField("Name", text: $volumeName)
                    Picker("Format", selection: $filesystem) {
                        Text("None (Blank unallocated)").tag(FilesystemKind?.none)
                        Text("exFAT").tag(FilesystemKind?.some(.exfat))
                        Text("FAT32").tag(FilesystemKind?.some(.fat32))
                        Text("NTFS").tag(FilesystemKind?.some(.ntfs))
                        Text("ext4").tag(FilesystemKind?.some(.ext4))
                        Text("APFS").tag(FilesystemKind?.some(.apfs))
                    }
                    Picker("Scheme", selection: $scheme) {
                        Text("GUID Partition Map").tag(PartitionScheme.gpt)
                        Text("Master Boot Record").tag(PartitionScheme.mbr)
                    }
                    Toggle("Zero first & last 2 MiB headers", isOn: $zeroHeaders)
                }
            }
            .formStyle(.grouped)

            HStack {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Stage Erase", role: .destructive) {
                    onStage(.eraseDisk(
                        scheme: scheme,
                        filesystem: filesystem,
                        label: volumeName.isEmpty ? "UNTITLED" : volumeName,
                        zeroHeaders: zeroHeaders
                    ))
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
                .tint(.red)
                .keyboardShortcut(.defaultAction)
            }
            .padding()
        }
        .frame(width: 440)
    }
}
```

### `@Observable` Bridge to `diskexpert-cli --worker`

- Launch `diskexpert-cli --worker` over `Process` with `Pipe` stdin/stdout for unprivileged `.img` Virtual Lab operations, or through an `SMAppService` privileged XPC helper for `/dev/rdiskX`.
- Write one newline-delimited JSON request (`apply_plan` / `resume_journal`), read newline-delimited `WorkerEvent` frames (`progress`, `done`, `error`) asynchronously via `AsyncThrowingStream`, and update `@MainActor` progress state so sliders and progress rings stay 60–120 Hz smooth.
- Always format sizes with `ByteCountFormatter` (`.binary` countStyle) paired with `.font(.body.monospacedDigit())`.
