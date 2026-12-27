import { useEffect, useMemo, useState } from "react";
import { Plus, ShieldWarning, X, WarningCircle } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  formatBytes,
  getDiskProtectionReason,
  isDiskProtected,
  MIB,
  type DiskInfo,
  type FilesystemKind,
} from "../types/disk";

const FS_OPTIONS: { kind: FilesystemKind; label: string; note: string; minMib: number }[] = [
  { kind: "exfat", label: "exFAT", note: "Cross-platform (native Rust engine)", minMib: 16 },
  { kind: "fat32", label: "FAT32", note: "Universal legacy (>= 34 MiB for 65,525 clusters)", minMib: 34 },
  { kind: "ntfs", label: "NTFS", note: "Windows (userspace ntfsprogs, no FUSE)", minMib: 16 },
  { kind: "ext4", label: "ext4", note: "Linux (e2fsprogs)", minMib: 16 },
  { kind: "ext3", label: "ext3", note: "Linux journaled (e2fsprogs)", minMib: 16 },
  { kind: "ext2", label: "ext2", note: "Linux (e2fsprogs)", minMib: 16 },
  { kind: "apfs", label: "APFS", note: "macOS native (diskutil)", minMib: 16 },
  { kind: "hfsplus", label: "HFS+", note: "macOS Journaled (diskutil)", minMib: 16 },
];

export function CreatePartitionModal({ disk }: { disk: DiskInfo }) {
  const { selectedFreeRegion, capabilities, queueOperation, setModal } = useDiskStore();
  const freeRegions = disk.free_regions;

  const initialRegion = useMemo(() => {
    if (selectedFreeRegion && freeRegions.some((r) => r.id === selectedFreeRegion.id)) {
      return selectedFreeRegion;
    }
    return [...freeRegions].sort((a, b) => b.size_bytes - a.size_bytes)[0] ?? null;
  }, [selectedFreeRegion, freeRegions]);

  const [regionId, setRegionId] = useState(initialRegion?.id ?? "");
  const region = freeRegions.find((r) => r.id === regionId) ?? initialRegion;

  const alignMib = Math.max(1, Math.floor(MIB / disk.sector_size));
  const alignedStartLba = region
    ? Math.max(disk.first_usable_lba, Math.ceil(region.start_lba / alignMib) * alignMib)
    : disk.first_usable_lba;
  const maxAvailableMib = region
    ? Math.max(0, Math.floor(((region.end_lba - alignedStartLba + 1) * disk.sector_size) / MIB))
    : 0;

  const [filesystem, setFilesystem] = useState<FilesystemKind>("exfat");
  const [label, setLabel] = useState("NEWVOL");
  const selectedOpt = FS_OPTIONS.find((o) => o.kind === filesystem) ?? FS_OPTIONS[0];
  const minMib = Math.min(selectedOpt.minMib, maxAvailableMib || selectedOpt.minMib);
  const [sizeMib, setSizeMib] = useState(Math.max(minMib, Math.min(maxAvailableMib, 1024)));

  useEffect(() => {
    if (region) {
      setRegionId(region.id);
      const nextDefault = maxAvailableMib >= 1024 ? 1024 : Math.max(selectedOpt.minMib, maxAvailableMib);
      setSizeMib(Math.min(maxAvailableMib, nextDefault));
    }
  }, [region?.id, maxAvailableMib]);

  if (!region) {
    return (
      <div className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4">
        <div
          className="w-full max-w-md mac-sheet p-5 flex flex-col gap-4"
        >
          <div className="flex items-center justify-between">
            <h2 className="text-[15px] font-semibold m-0">No Unallocated Space</h2>
            <button onClick={() => setModal("showCreateModal", false)} className="p-1 rounded-lg">
              <X size={18} />
            </button>
          </div>
          <p className="text-[12px] m-0" style={{ color: "var(--text-secondary)" }}>
            This disk has no free unallocated region left. Shrink or split an existing partition first to make room.
          </p>
          <div className="flex justify-end">
            <button
              onClick={() => setModal("showCreateModal", false)}
              className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white"
              style={{ backgroundColor: "var(--accent)" }}
            >
              Close
            </button>
          </div>
        </div>
      </div>
    );
  }

  const fsCap = capabilities?.filesystems.find((c) => c.filesystem === filesystem);
  const diskProtected = isDiskProtected(disk);
  const isAvailable = fsCap ? fsCap.available && fsCap.can_format : true;
  const clampedSize = Math.max(selectedOpt.minMib, Math.min(maxAvailableMib, sizeMib));
  const invalidSize = maxAvailableMib < selectedOpt.minMib;

  const setPct = (pct: number) => {
    const val = Math.floor((maxAvailableMib * pct) / 100);
    setSizeMib(Math.max(selectedOpt.minMib, Math.min(maxAvailableMib, val)));
  };

  const submit = async () => {
    if (diskProtected || invalidSize || !isAvailable) return;
    await queueOperation({
      op: "create",
      start_lba: alignedStartLba,
      size_bytes: clampedSize * MIB,
      filesystem,
      label: label.trim() || "NEWVOL",
    });
    setModal("showCreateModal", false);
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4">
      <div className="w-full max-w-lg mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="flex items-center gap-2">
            <Plus size={18} weight="bold" style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="text-[15px] font-semibold m-0">New Partition — {disk.name}</h2>
              <p className="text-[11px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
                Available: {formatBytes(maxAvailableMib * MIB)} · Starts at LBA {alignedStartLba.toLocaleString()}
              </p>
            </div>
          </div>
          <button onClick={() => setModal("showCreateModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {freeRegions.length > 1 && (
            <div className="flex flex-col gap-1">
              <label className="text-[12px] font-medium">Unallocated Region</label>
              <select
                value={region.id}
                onChange={(e) => setRegionId(e.target.value)}
                className="px-3 py-2 rounded-lg border text-[12px] font-mono-num"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              >
                {freeRegions.map((r) => (
                  <option key={r.id} value={r.id}>
                    {formatBytes(r.size_bytes)} — LBA {r.start_lba.toLocaleString()}..{r.end_lba.toLocaleString()}
                  </option>
                ))}
              </select>
            </div>
          )}

          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between text-[12px]">
              <label className="font-medium">Partition Size</label>
              <span className="font-mono-num font-semibold">{formatBytes(clampedSize * MIB)}</span>
            </div>
            <input
              type="range"
              min={Math.min(selectedOpt.minMib, maxAvailableMib)}
              max={Math.max(selectedOpt.minMib, maxAvailableMib)}
              value={clampedSize}
              disabled={invalidSize}
              onChange={(e) => setSizeMib(Number(e.target.value))}
              className="w-full"
            />
            <div className="flex items-center gap-2">
              <input
                type="number"
                min={selectedOpt.minMib}
                max={maxAvailableMib}
                value={sizeMib}
                onChange={(e) => setSizeMib(Number(e.target.value) || selectedOpt.minMib)}
                className="w-32 px-2.5 py-1.5 rounded-lg border text-[12px] font-mono-num"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              />
              <span className="text-[11px] font-mono-num" style={{ color: "var(--text-muted)" }}>
                MiB
              </span>
              <div className="flex-1 flex justify-end gap-1.5">
                {[25, 50, 75, 100].map((pct) => (
                  <button
                    key={pct}
                    onClick={() => setPct(pct)}
                    disabled={invalidSize}
                    className="px-2 py-1 rounded-md border text-[11px] font-mono-num disabled:opacity-40"
                    style={{ borderColor: "var(--border-subtle)", color: "var(--text-secondary)" }}
                  >
                    {pct === 100 ? "Max" : `${pct}%`}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1">
              <label className="text-[12px] font-medium">Filesystem</label>
              <select
                value={filesystem}
                onChange={(e) => {
                  const nextFs = e.target.value as FilesystemKind;
                  setFilesystem(nextFs);
                  const opt = FS_OPTIONS.find((o) => o.kind === nextFs);
                  if (opt && sizeMib < opt.minMib && maxAvailableMib >= opt.minMib) {
                    setSizeMib(opt.minMib);
                  }
                }}
                className="px-3 py-2 rounded-lg border text-[12px]"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              >
                {FS_OPTIONS.map((o) => {
                  const cap = capabilities?.filesystems.find((c) => c.filesystem === o.kind);
                  const avail = cap ? cap.available && cap.can_format : true;
                  return (
                    <option key={o.kind} value={o.kind}>
                      {o.label}
                      {avail ? "" : " (tool missing)"}
                    </option>
                  );
                })}
              </select>
              <span className="text-[10px]" style={{ color: "var(--text-muted)" }}>
                {selectedOpt.note}
              </span>
            </div>

            <div className="flex flex-col gap-1">
              <label className="text-[12px] font-medium">Volume Label</label>
              <input
                value={label}
                onChange={(e) => setLabel(e.target.value)}
                placeholder="NEWVOL"
                className="px-3 py-2 rounded-lg border text-[12px]"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              />
              <span className="text-[10px]" style={{ color: "var(--text-muted)" }}>
                Color badge:{" "}
                <strong style={{ color: FS_COLORS[filesystem].solid }}>
                  {FS_COLORS[filesystem].label}
                </strong>
              </span>
            </div>
          </div>

          {diskProtected && (
            <div
              className="p-3 rounded-lg text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>{getDiskProtectionReason(disk)} Creating partitions is blocked.</span>
            </div>
          )}

          {(invalidSize || !isAvailable) && (
            <div
              className="p-3 rounded-lg text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <WarningCircle size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                {invalidSize
                  ? `${selectedOpt.label} requires at least ${selectedOpt.minMib} MiB of free space.`
                  : `Formatting ${selectedOpt.label} requires its external tool (check Engines diagnostics).`}
              </span>
            </div>
          )}

          <div className="flex justify-end gap-2 pt-2">
            <button
              onClick={() => setModal("showCreateModal", false)}
              className="px-4 py-2 rounded-lg text-[12px] font-medium border"
              style={{ borderColor: "var(--border-strong)" }}
            >
              Cancel
            </button>
            <button
              disabled={diskProtected || invalidSize || !isAvailable}
              onClick={submit}
              className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white disabled:opacity-40"
              style={{ backgroundColor: "var(--accent)" }}
            >
              Stage Partition
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
