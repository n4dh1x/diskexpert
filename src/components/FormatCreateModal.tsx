import { useState } from "react";
import { ShieldWarning, Warning, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  getPartitionProtectionReason,
  isPartitionProtected,
  type DiskInfo,
  type FilesystemKind,
} from "../types/disk";

export function FormatCreateModal({ disk }: { disk: DiskInfo }) {
  const { selectedPartitionId, queueOperation, setModal } = useDiskStore();
  const part = disk.partitions.find((p) => p.id === selectedPartitionId);
  const [fs, setFs] = useState<FilesystemKind>(part?.filesystem ?? "exfat");
  const [label, setLabel] = useState(part?.label ?? "UNTITLED");

  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  const submit = async () => {
    if (protectedPart) return;
    await queueOperation({
      op: "format",
      partition_id: part.id,
      filesystem: fs,
      label: label.trim() || "UNTITLED",
    });
    setModal("showFormatModal", false);
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4">
      <div className="w-full max-w-md mac-sheet overflow-hidden">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <h2 className="text-[15px] font-semibold">Format Partition — {part.name}</h2>
          <button onClick={() => setModal("showFormatModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {protectedPart ? (
            <div
              className="p-3 rounded-lg text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                {getPartitionProtectionReason(disk, part)} Formatting is blocked.
              </span>
            </div>
          ) : (
            <div
              className="p-3 rounded-lg text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--danger-soft)", color: "var(--danger)" }}
            >
              <Warning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                Formatting erases all files on <strong>{part.name}</strong> when the staged queue is applied.
              </span>
            </div>
          )}

          <div className="flex flex-col gap-1.5">
            <label className="text-[12px] font-medium">Filesystem Format</label>
            <select
              value={fs}
              onChange={(e) => setFs(e.target.value as FilesystemKind)}
              className="px-3 py-2 rounded-lg border text-[13px]"
              style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
            >
              <option value="exfat">exFAT (Cross-platform)</option>
              <option value="fat32">FAT32 (Universal legacy)</option>
              <option value="ntfs">NTFS (Windows)</option>
              <option value="ext4">ext4 (Linux)</option>
              <option value="apfs">APFS (macOS)</option>
              <option value="hfsplus">HFS+ (macOS Journaled)</option>
            </select>
          </div>

          <div className="flex flex-col gap-1.5">
            <label className="text-[12px] font-medium">Volume Label</label>
            <input
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              className="px-3 py-2 rounded-lg border text-[13px]"
              style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
            />
          </div>

          <div className="flex justify-end gap-2 pt-2">
            <button
              onClick={() => setModal("showFormatModal", false)}
              className="px-4 py-2 rounded-lg text-[12px] font-medium border"
              style={{ borderColor: "var(--border-strong)" }}
            >
              Cancel
            </button>
            <button
              disabled={protectedPart}
              onClick={submit}
              className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white disabled:opacity-40"
              style={{ backgroundColor: "var(--danger)" }}
            >
              Stage Format
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
