import { useEffect, useState } from "react";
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

  useEffect(() => {
    if (part) {
      setLabel(part.label ?? part.name ?? "");
    }
  }, [part?.id]);

  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  const maxLen =
    part.filesystem === "fat32" ? 11 : part.filesystem === "exfat" ? 15 : 32;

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
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) setModal("showRenameModal", false);
      }}
    >
      <div className="w-full max-w-sm mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="flex items-center gap-2">
            <PencilSimple size={16} weight="bold" style={{ color: "var(--accent)" }} />
            <h2 className="text-[15px] font-semibold m-0">Rename Volume</h2>
          </div>
          <button
            type="button"
            onClick={() => setModal("showRenameModal", false)}
            className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
            style={{ color: "var(--text-secondary)" }}
          >
            <X size={16} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {protectedPart && (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>{getPartitionProtectionReason(disk, part)} Renaming is blocked.</span>
            </div>
          )}

          <div className="mac-group p-3.5 flex flex-col gap-1.5">
            <div className="flex items-center justify-between text-[11.5px]">
              <label className="font-medium">New Name ({FS_COLORS[part.filesystem].label})</label>
              <span className="text-[10.5px] font-mono-num" style={{ color: "var(--text-muted)" }}>
                max {maxLen} chars
              </span>
            </div>
            <input
              autoFocus
              maxLength={maxLen}
              disabled={protectedPart}
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && submit()}
              className="mac-field w-full"
            />
          </div>

          <div className="flex justify-end gap-2 pt-2 border-t" style={{ borderColor: "var(--border-subtle)" }}>
            <button
              type="button"
              onClick={() => setModal("showRenameModal", false)}
              className="mac-btn-secondary"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={protectedPart || !label.trim()}
              onClick={submit}
              className="mac-btn-primary"
            >
              Stage Rename
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
