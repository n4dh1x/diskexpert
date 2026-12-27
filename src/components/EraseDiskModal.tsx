import { useState } from "react";
import { Eraser, ShieldWarning, Warning, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  formatBytes,
  getDiskProtectionReason,
  isDiskProtected,
  type DiskInfo,
  type FilesystemKind,
  type PartitionScheme,
} from "../types/disk";

export function EraseDiskModal({ disk }: { disk: DiskInfo }) {
  const { queueOperation, setModal, capabilities } = useDiskStore();
  const [scheme, setScheme] = useState<PartitionScheme>("gpt");
  const [fsChoice, setFsChoice] = useState<string>("exfat");
  const [label, setLabel] = useState("UNTITLED");
  const [zeroHeaders, setZeroHeaders] = useState(true);

  const isProtected = isDiskProtected(disk) || disk.partitions.some((p) => p.is_boot_volume);
  const selectedFs = fsChoice === "blank" ? null : (fsChoice as FilesystemKind);
  const fsCap = selectedFs ? capabilities?.filesystems.find((c) => c.filesystem === selectedFs) : null;
  const fsUnavailable = !!fsCap && (!fsCap.available || !fsCap.can_format);

  const submit = async () => {
    if (isProtected || fsUnavailable) return;
    await queueOperation({
      op: "erase_disk",
      scheme,
      filesystem: selectedFs,
      label: label.trim() || "UNTITLED",
      zero_headers: zeroHeaders,
    });
    setModal("showEraseDiskModal", false);
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) setModal("showEraseDiskModal", false);
      }}
    >
      <div className="w-full max-w-md mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="flex items-center gap-2">
            <Eraser size={18} weight="fill" style={{ color: "var(--danger)" }} />
            <div>
              <h2 className="text-[15px] font-semibold m-0">Erase Disk — {disk.name}</h2>
              <p className="text-[11px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
                {formatBytes(disk.total_bytes)} · {disk.device_path}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={() => setModal("showEraseDiskModal", false)}
            className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
            style={{ color: "var(--text-secondary)" }}
          >
            <X size={16} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          {isProtected ? (
            <div
              className="p-3 rounded-xl text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={17} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                {getDiskProtectionReason(disk)} Erasing it is blocked.
              </span>
            </div>
          ) : (
            <div
              className="p-3 rounded-xl text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--danger-soft)", color: "var(--danger)" }}
            >
              <Warning size={17} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                Erasing permanently deletes <strong>all {disk.partitions.length} partition(s)</strong> and all files on this disk once applied.
              </span>
            </div>
          )}

          <div className="mac-group p-3.5 flex flex-col gap-3">
            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                Partition Scheme
              </label>
              <select
                value={scheme}
                disabled={isProtected}
                onChange={(e) => setScheme(e.target.value as PartitionScheme)}
                className="mac-field w-full"
              >
                <option value="gpt">GUID Partition Map (GPT — Recommended)</option>
                <option value="mbr">Master Boot Record (MBR — Legacy / ≤ 2 TiB)</option>
              </select>
            </div>

            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                Initial Format
              </label>
              <select
                value={fsChoice}
                disabled={isProtected}
                onChange={(e) => setFsChoice(e.target.value)}
                className="mac-field w-full"
              >
                <option value="blank">None (Blank unallocated disk)</option>
                <option value="exfat">exFAT (Cross-platform)</option>
                <option value="fat32">FAT32 (Universal legacy)</option>
                <option value="ntfs">NTFS (Windows)</option>
                <option value="ext4">ext4 (Linux)</option>
                <option value="ext3">ext3 (Linux journaled)</option>
                <option value="ext2">ext2 (Linux)</option>
                <option value="apfs">APFS (macOS)</option>
                <option value="hfsplus">HFS+ (macOS Journaled)</option>
              </select>
            </div>

            {selectedFs && (
              <div className="flex flex-col gap-1">
                <label className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                  Volume Name
                </label>
                <input
                  value={label}
                  disabled={isProtected}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder="UNTITLED"
                  className="mac-field w-full"
                />
              </div>
            )}
          </div>

          <label className="flex items-center gap-2 text-[12px] cursor-pointer" style={{ color: "var(--text-secondary)" }}>
            <input
              type="checkbox"
              checked={zeroHeaders}
              disabled={isProtected}
              onChange={(e) => setZeroHeaders(e.target.checked)}
            />
            Zero first & last 2 MiB to purge stale GPT/MBR/APFS headers
          </label>

          {/* Apple HIG button order: Cancel left, destructive action right */}
          <div className="flex justify-end gap-2 pt-2 border-t" style={{ borderColor: "var(--border-subtle)" }}>
            <button
              type="button"
              onClick={() => setModal("showEraseDiskModal", false)}
              className="mac-btn-secondary"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={isProtected || fsUnavailable}
              onClick={submit}
              className="mac-btn-destructive"
            >
              Stage Erase Disk
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
