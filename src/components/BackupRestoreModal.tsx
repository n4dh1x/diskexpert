import {
  CheckCircle,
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

  if (!showBackupModal) return null;

  const part = disk.partitions.find((p) => p.id === selectedPartitionId);
  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  return (
    <div className="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px] flex items-center justify-center p-4">
      <div className="w-full max-w-md mac-sheet overflow-hidden">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div>
            <h2 className="text-[15px] font-semibold m-0">Backup / Restore — {part.name}</h2>
            <p className="text-[11px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
              Slice size: {formatBytes(part.size_bytes)} · SHA-256 verified
            </p>
          </div>
          {!executing && (
            <button onClick={() => setModal("showBackupModal", false)} className="p-1 rounded-lg">
              <X size={18} />
            </button>
          )}
        </div>

        <div className="p-5 flex flex-col gap-4">
          <button
            disabled={executing}
            onClick={backupSelectedPartition}
            className="p-3.5 rounded-xl border text-left flex items-start gap-3 disabled:opacity-50"
            style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
          >
            <DownloadSimple size={20} style={{ color: "var(--accent)" }} className="shrink-0 mt-0.5" />
            <div>
              <div className="text-[13px] font-semibold">Backup Partition to Image (.img)</div>
              <div className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                Stream a byte-for-byte raw image of this partition and compute its SHA-256 checksum.
              </div>
            </div>
          </button>

          <button
            disabled={executing || protectedPart}
            onClick={restoreSelectedPartition}
            className="p-3.5 rounded-xl border text-left flex items-start gap-3 disabled:opacity-45"
            style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--danger)" }}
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

          {protectedPart ? (
            <div className="text-[11px] flex items-center gap-1.5" style={{ color: "var(--warning)" }}>
              <ShieldWarning size={14} weight="fill" />
              <span>{getPartitionProtectionReason(disk, part)} Restore is locked; read-only Backup remains available.</span>
            </div>
          ) : (
            <div className="text-[11px] flex items-center gap-1.5" style={{ color: "var(--warning)" }}>
              <Warning size={14} weight="fill" />
              <span>Restore overwrites existing partition data immediately.</span>
            </div>
          )}

          {executing && progress && (
            <div className="flex flex-col gap-1.5">
              <div className="flex justify-between text-[11px] font-mono-num">
                <span>{progress.message}</span>
                <span>{progress.percent.toFixed(0)}%</span>
              </div>
              <div className="h-2 rounded-full overflow-hidden" style={{ backgroundColor: "var(--bg-muted)" }}>
                <div className="h-full rounded-full" style={{ width: `${progress.percent}%`, backgroundColor: "var(--accent)" }} />
              </div>
            </div>
          )}

          {transferReport && !executing && (
            <div
              className="p-3 rounded-xl text-[11px] font-mono-num flex flex-col gap-1"
              style={{ backgroundColor: "var(--success-soft)", color: "var(--success)" }}
            >
              <div className="font-semibold flex items-center gap-1.5">
                <CheckCircle size={15} weight="fill" />
                Transferred {formatBytes(transferReport.bytes_transferred)}
              </div>
              <div className="break-all opacity-90">SHA-256: {transferReport.sha256}</div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
