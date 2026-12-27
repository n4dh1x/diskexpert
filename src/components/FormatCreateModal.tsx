import { useEffect, useState } from "react";
import { ShieldWarning, Warning, WarningCircle, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  getPartitionProtectionReason,
  isPartitionProtected,
  type DiskInfo,
  type FilesystemKind,
} from "../types/disk";

const FORMAT_OPTIONS: { kind: FilesystemKind; label: string }[] = [
  { kind: "exfat", label: "exFAT (Cross-platform)" },
  { kind: "fat32", label: "FAT32 (Universal legacy)" },
  { kind: "ntfs", label: "NTFS (Windows)" },
  { kind: "ext4", label: "ext4 (Linux)" },
  { kind: "ext3", label: "ext3 (Linux journaled)" },
  { kind: "ext2", label: "ext2 (Linux)" },
  { kind: "apfs", label: "APFS (macOS)" },
  { kind: "hfsplus", label: "HFS+ (macOS Journaled)" },
];

export function FormatCreateModal({ disk }: { disk: DiskInfo }) {
  const { selectedPartitionId, capabilities, queueOperation, setModal } = useDiskStore();
  const part = disk.partitions.find((p) => p.id === selectedPartitionId);
  const [fs, setFs] = useState<FilesystemKind>(part?.filesystem ?? "exfat");
  const [label, setLabel] = useState(part?.label ?? "UNTITLED");

  useEffect(() => {
    if (part) {
      setFs(part.filesystem === "efi" || part.filesystem === "unknown" ? "exfat" : part.filesystem);
      setLabel(part.label ?? part.name ?? "UNTITLED");
    }
  }, [part?.id]);

  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);
  const fsCap = capabilities?.filesystems.find((c) => c.filesystem === fs);
  const fsUnavailable = !!fsCap && (!fsCap.available || !fsCap.can_format);

  const submit = async () => {
    if (protectedPart || fsUnavailable) return;
    await queueOperation({
      op: "format",
      partition_id: part.id,
      filesystem: fs,
      label: label.trim() || "UNTITLED",
    });
    setModal("showFormatModal", false);
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) setModal("showFormatModal", false);
      }}
    >
      <div className="w-full max-w-md mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between gap-3"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <h2 className="text-[15px] font-semibold m-0 truncate">Format Partition — {part.name}</h2>
          <button
            type="button"
            onClick={() => setModal("showFormatModal", false)}
            className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
            style={{ color: "var(--text-secondary)" }}
          >
            <X size={16} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {protectedPart ? (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>{getPartitionProtectionReason(disk, part)} Formatting is blocked.</span>
            </div>
          ) : (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--danger-soft)", color: "var(--danger)" }}
            >
              <Warning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                Formatting erases all files on <strong>{part.name}</strong> when the staged queue is applied.
              </span>
            </div>
          )}

          <div className="mac-group p-3.5 flex flex-col gap-3">
            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                Filesystem Format
              </label>
              <select
                value={fs}
                disabled={protectedPart}
                onChange={(e) => setFs(e.target.value as FilesystemKind)}
                className="mac-field w-full"
              >
                {FORMAT_OPTIONS.map((opt) => {
                  const cap = capabilities?.filesystems.find((c) => c.filesystem === opt.kind);
                  const missing = !!cap && (!cap.available || !cap.can_format);
                  return (
                    <option key={opt.kind} value={opt.kind}>
                      {opt.label}
                      {missing ? " (tool missing)" : ""}
                    </option>
                  );
                })}
              </select>
            </div>

            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                Volume Label
              </label>
              <input
                value={label}
                disabled={protectedPart}
                onChange={(e) => setLabel(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && submit()}
                className="mac-field w-full"
              />
            </div>
          </div>

          {fsUnavailable && !protectedPart && (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <WarningCircle size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                Formatting {FS_COLORS[fs].label} requires its external tool (check Engines diagnostics).
              </span>
            </div>
          )}

          <div className="flex justify-end gap-2 pt-2 border-t" style={{ borderColor: "var(--border-subtle)" }}>
            <button
              type="button"
              onClick={() => setModal("showFormatModal", false)}
              className="mac-btn-secondary"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={protectedPart || fsUnavailable}
              onClick={submit}
              className="mac-btn-destructive"
            >
              Stage Format
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
