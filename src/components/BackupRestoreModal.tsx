import { useState } from "react";
import {
  Check,
  CheckCircle,
  Copy,
  DownloadSimple,
  ShieldWarning,
  UploadSimple,
  Warning,
  X,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  formatBytes,
  getPartitionProtectionReason,
  isPartitionProtected,
  type DiskInfo,
} from "../types/disk";

export function BackupRestoreModal({ disk }: { disk: DiskInfo }) {
  const {
    showBackupModal,
    setModal,
    selectedPartitionId,
    backupSelectedPartition,
    restoreSelectedPartition,
    executing,
    progress,
    transferReport,
  } = useDiskStore();

  const [confirmRestore, setConfirmRestore] = useState(false);
  const [copiedSha, setCopiedSha] = useState(false);

  if (!showBackupModal) return null;

  const part = disk.partitions.find((p) => p.id === selectedPartitionId);
  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  const handleCopySha = (sha: string) => {
    void navigator.clipboard?.writeText(sha);
    setCopiedSha(true);
    setTimeout(() => setCopiedSha(false), 1500);
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (!executing && e.target === e.currentTarget) {
          setConfirmRestore(false);
          setModal("showBackupModal", false);
        }
      }}
    >
      <div className="w-full max-w-md mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between gap-3"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="min-w-0">
            <h2 className="text-[15px] font-semibold m-0 truncate">Backup / Restore — {part.name}</h2>
            <p className="text-[11px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
              Slice size: {formatBytes(part.size_bytes)} · SHA-256 verified
            </p>
          </div>
          {!executing && (
            <button
              type="button"
              onClick={() => {
                setConfirmRestore(false);
                setModal("showBackupModal", false);
              }}
              className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
              style={{ color: "var(--text-secondary)" }}
            >
              <X size={16} />
            </button>
          )}
        </div>

        <div className="p-5 flex flex-col gap-3.5">
          <button
            type="button"
            disabled={executing}
            onClick={() => {
              setConfirmRestore(false);
              void backupSelectedPartition();
            }}
            className="mac-group p-3.5 text-left flex items-start gap-3 hover:bg-[var(--bg-hover)] transition-colors disabled:opacity-50"
          >
            <DownloadSimple size={20} style={{ color: "var(--accent)" }} className="shrink-0 mt-0.5" />
            <div>
              <div className="text-[13px] font-semibold">Backup Partition to Image (.img)</div>
              <div className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                Stream a byte-for-byte raw image of this partition and compute its SHA-256 checksum.
              </div>
            </div>
          </button>

          {!confirmRestore ? (
            <button
              type="button"
              disabled={executing || protectedPart}
              onClick={() => setConfirmRestore(true)}
              className="mac-group p-3.5 text-left flex items-start gap-3 hover:bg-[var(--bg-hover)] transition-colors disabled:opacity-45"
              style={{ borderColor: protectedPart ? undefined : "color-mix(in srgb, var(--danger) 45%, transparent)" }}
            >
              <UploadSimple size={20} style={{ color: "var(--danger)" }} className="shrink-0 mt-0.5" />
              <div>
                <div className="text-[13px] font-semibold" style={{ color: "var(--danger)" }}>
                  Restore Image into Partition
                </div>
                <div className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                  Overwrites all sectors in <strong>{part.name}</strong> from a raw <code>.img</code> file (must fit within {formatBytes(part.size_bytes)}).
                </div>
              </div>
            </button>
          ) : (
            <div
              className="p-3.5 rounded-[10px] border flex flex-col gap-2.5"
              style={{ backgroundColor: "var(--danger-soft)", borderColor: "var(--danger)" }}
            >
              <div className="text-[12px] font-semibold flex items-start gap-2" style={{ color: "var(--danger)" }}>
                <Warning size={16} weight="fill" className="shrink-0 mt-0.5" />
                <span>
                  Restoring will immediately overwrite every sector in <strong>{part.name}</strong>. Continue to pick an image file?
                </span>
              </div>
              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setConfirmRestore(false)}
                  className="mac-btn-secondary h-[26px] text-[12px]"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setConfirmRestore(false);
                    void restoreSelectedPartition();
                  }}
                  className="mac-btn-destructive h-[26px] text-[12px]"
                >
                  Choose Image &amp; Restore
                </button>
              </div>
            </div>
          )}

          {protectedPart ? (
            <div className="text-[11.5px] flex items-center gap-1.5" style={{ color: "var(--warning)" }}>
              <ShieldWarning size={14} weight="fill" className="shrink-0" />
              <span>{getPartitionProtectionReason(disk, part)} Restore is locked; read-only Backup remains available.</span>
            </div>
          ) : (
            !confirmRestore && (
              <div className="text-[11.5px] flex items-center gap-1.5" style={{ color: "var(--warning)" }}>
                <Warning size={14} weight="fill" className="shrink-0" />
                <span>Restore overwrites existing partition data immediately.</span>
              </div>
            )
          )}

          {executing && progress && (
            <div className="flex flex-col gap-1.5">
              <div className="flex justify-between text-[11px] font-mono-num">
                <span>{progress.message}</span>
                <span>{progress.percent.toFixed(0)}%</span>
              </div>
              <div className="h-2 rounded-full overflow-hidden" style={{ backgroundColor: "var(--bg-muted)" }}>
                <div
                  className="h-full rounded-full"
                  style={{ width: `${progress.percent}%`, backgroundColor: "var(--accent)" }}
                />
              </div>
            </div>
          )}

          {transferReport && !executing && (
            <div
              className="p-3 rounded-[10px] text-[11px] font-mono-num flex flex-col gap-1.5"
              style={{ backgroundColor: "var(--success-soft)", color: "var(--success)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold flex items-center gap-1.5">
                  <CheckCircle size={15} weight="fill" />
                  Transferred {formatBytes(transferReport.bytes_transferred)}
                </span>
                <button
                  type="button"
                  onClick={() => handleCopySha(transferReport.sha256)}
                  className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded hover:bg-black/10 text-[10.5px] font-medium"
                >
                  {copiedSha ? <Check size={11} weight="bold" /> : <Copy size={11} />}
                  {copiedSha ? "Copied" : "Copy SHA-256"}
                </button>
              </div>
              <div className="break-all opacity-90">SHA-256: {transferReport.sha256}</div>
            </div>
          )}
        </div>

        <div className="px-5 py-3 border-t flex justify-end" style={{ borderColor: "var(--border-subtle)" }}>
          <button
            type="button"
            disabled={executing}
            onClick={() => {
              setConfirmRestore(false);
              setModal("showBackupModal", false);
            }}
            className="mac-btn-secondary"
          >
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
