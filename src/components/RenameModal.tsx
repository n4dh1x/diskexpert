import { useState } from "react";
import { PencilSimple, ShieldWarning, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  getPartitionProtectionReason,
  isPartitionProtected,
  type DiskInfo,
} from "../types/disk";

export function RenameModal({ disk }: { disk: DiskInfo }) {
  const { selectedPartitionId, queueOperation, setModal } = useDiskStore();
  const part = disk.partitions.find((p) => p.id === selectedPartitionId);
  const [label, setLabel] = useState(part?.label ?? part?.name ?? "");

  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  const maxLen = part.filesystem === "exfat" || part.filesystem === "fat32" ? 11 : 32;

  const submit = async () => {
    if (protectedPart) return;
    const trimmed = label.trim();
    if (!trimmed) return;
    await queueOperation({
      op: "rename",
      partition_id: part.id,
      new_label: trimmed,
    });
    setModal("showRenameModal", false);
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px] flex items-center justify-center p-4">
      <div className="w-full max-w-sm mac-sheet overflow-hidden">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div className="flex items-center gap-2">
            <PencilSimple size={16} weight="bold" style={{ color: "var(--accent)" }} />
            <h2 className="text-[15px] font-semibold m-0">Rename Volume</h2>
          </div>
          <button onClick={() => setModal("showRenameModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {protectedPart && (
            <div
              className="p-3 rounded-lg text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>{getPartitionProtectionReason(disk, part)} Renaming is blocked.</span>
            </div>
          )}

          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between text-[12px]">
              <label className="font-medium">New Name ({FS_COLORS[part.filesystem].label})</label>
              <span className="text-[10px] font-mono-num" style={{ color: "var(--text-muted)" }}>
                max {maxLen} chars
              </span>
            </div>
            <input
              autoFocus
              maxLength={maxLen}
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && submit()}
              className="px-3 py-2 rounded-lg border text-[13px]"
              style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
            />
          </div>

          <div className="flex justify-end gap-2">
            <button
              onClick={() => setModal("showRenameModal", false)}
              className="px-4 py-2 rounded-lg text-[12px] font-medium border"
              style={{ borderColor: "var(--border-strong)" }}
            >
              Cancel
            </button>
            <button
              disabled={protectedPart || !label.trim()}
              onClick={submit}
              className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white disabled:opacity-40"
              style={{ backgroundColor: "var(--accent)" }}
            >
              Stage Rename
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
