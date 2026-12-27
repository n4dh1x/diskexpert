import { CheckCircle, FirstAidKit, ShieldWarning, WarningCircle, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  getDiskProtectionReason,
  isDiskProtected,
  isPartitionProtected,
  type DiskInfo,
} from "../types/disk";

export function FirstAidModal({ disk }: { disk: DiskInfo }) {
  const {
    showFirstAidModal,
    setModal,
    firstAidReport,
    selectedPartitionId,
    runFirstAid,
    loading,
  } = useDiskStore();

  if (!showFirstAidModal) return null;

  const selectedPart = disk.partitions.find((p) => p.id === selectedPartitionId);
  const diskProtected = isDiskProtected(disk);
  const selectedPartProtected = isPartitionProtected(disk, selectedPart);

  return (
    <div className="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px] flex items-center justify-center p-4">
      <div className="w-full max-w-xl mac-sheet overflow-hidden flex flex-col max-h-[82vh]">
        <div
          className="px-5 py-4 border-b flex items-center justify-between"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="flex items-center gap-2">
            <FirstAidKit size={18} weight="fill" style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="text-[15px] font-semibold m-0">First Aid — {disk.name}</h2>
              <p className="text-[11px] m-0" style={{ color: "var(--text-muted)" }}>
                Verify or repair GPT/MBR checksums and filesystem metadata
              </p>
            </div>
          </div>
          <button onClick={() => setModal("showFirstAidModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 overflow-y-auto flex flex-col gap-4">
          {diskProtected && (
            <div
              className="p-3 rounded-xl text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                {getDiskProtectionReason(disk)} Read-only Verify is enabled; Repair is locked.
              </span>
            </div>
          )}

          <div className="flex flex-wrap gap-2">
            <button
              disabled={loading}
              onClick={() => runFirstAid(null, false)}
              className="px-3.5 py-2 rounded-lg border text-[12px] font-medium disabled:opacity-50"
              style={{ borderColor: "var(--accent)", color: "var(--accent)" }}
            >
              Verify Entire Disk
            </button>
            <button
              disabled={loading || diskProtected}
              onClick={() => runFirstAid(null, true)}
              className="px-3.5 py-2 rounded-lg text-[12px] font-semibold text-white disabled:opacity-45"
              style={{ backgroundColor: "var(--accent)" }}
            >
              Repair Entire Disk
            </button>
            {selectedPart && (
              <button
                disabled={loading || selectedPartProtected}
                onClick={() => runFirstAid(selectedPart.id, true)}
                className="px-3.5 py-2 rounded-lg border text-[12px] font-medium disabled:opacity-45"
                style={{ borderColor: "var(--border-strong)" }}
              >
                Repair '{selectedPart.name}'
              </button>
            )}
          </div>

          {loading && (
            <div className="p-4 rounded-xl border text-[12px] font-mono-num" style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-subtle)" }}>
              Running partition table CRC32 check and fsck utilities…
            </div>
          )}

          {firstAidReport && !loading && (
            <div className="flex flex-col gap-3">
              <div
                className="p-3.5 rounded-xl border flex items-center gap-2.5 text-[13px] font-semibold"
                style={{
                  backgroundColor: firstAidReport.overall_ok ? "var(--success-soft)" : "var(--danger-soft)",
                  borderColor: firstAidReport.overall_ok ? "var(--success)" : "var(--danger)",
                  color: firstAidReport.overall_ok ? "var(--success)" : "var(--danger)",
                }}
              >
                {firstAidReport.overall_ok ? (
                  <CheckCircle size={18} weight="fill" />
                ) : (
                  <WarningCircle size={18} weight="fill" />
                )}
                <span>
                  {firstAidReport.overall_ok
                    ? "First Aid completed — disk and volumes appear healthy."
                    : "First Aid found errors that need attention."}
                </span>
              </div>

              <div
                className="px-3.5 py-2.5 rounded-xl border text-[12px] font-mono-num"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-subtle)" }}
              >
                <div className="font-semibold mb-0.5">
                  Partition Map: {firstAidReport.table_ok ? "PASS" : "FAIL"}
                </div>
                <div style={{ color: "var(--text-secondary)" }}>{firstAidReport.table_details}</div>
              </div>

              {firstAidReport.partitions.map((p) => {
                const pal = FS_COLORS[p.filesystem] ?? FS_COLORS.unknown;
                return (
                  <div
                    key={p.partition_id}
                    className="p-3 rounded-xl border flex flex-col gap-1.5"
                    style={{ backgroundColor: "var(--bg-surface)", borderColor: "var(--border-subtle)" }}
                  >
                    <div className="flex items-center justify-between text-[12px]">
                      <div className="flex items-center gap-2">
                        <span
                          className="px-1.5 py-0.5 rounded text-[10px] font-mono-num font-semibold text-white"
                          style={{ backgroundColor: pal.solid }}
                        >
                          {pal.label}
                        </span>
                        <span className="font-semibold">{p.name}</span>
                      </div>
                      <span
                        className="text-[11px] font-semibold"
                        style={{ color: p.clean ? "var(--success)" : "var(--danger)" }}
                      >
                        {p.clean ? (p.repaired ? "Repaired" : "Clean") : "Errors"}
                      </span>
                    </div>
                    <pre
                      className="text-[10px] font-mono-num whitespace-pre-wrap break-all m-0 max-h-28 overflow-y-auto"
                      style={{ color: "var(--text-secondary)" }}
                    >
                      {p.details}
                    </pre>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="px-5 py-3 border-t flex justify-end" style={{ borderColor: "var(--border-subtle)" }}>
          <button
            onClick={() => setModal("showFirstAidModal", false)}
            className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white"
            style={{ backgroundColor: "var(--accent)" }}
          >
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
