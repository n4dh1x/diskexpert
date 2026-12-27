import { useState } from "react";
import { ArrowSquareOut, CaretDown, CaretRight, CheckCircle, ShieldWarning, WarningCircle, X } from "@phosphor-icons/react";
import { api } from "../lib/tauri";
import { useDiskStore } from "../store/useDiskStore";

export function ExecutionProgressModal() {
  const { showExecModal, setModal, executing, progress, logs, lastSummary, error } = useDiskStore();
  const [showLogs, setShowLogs] = useState(true);

  if (!showExecModal) return null;

  const pct = Math.max(0, Math.min(100, progress?.percent ?? 0));
  const displayStep =
    progress && progress.total_steps > 0
      ? Math.min(progress.step_index + (progress.phase === "Done" ? 0 : 1), progress.total_steps)
      : 0;
  const isTccError = Boolean(error && /Full Disk Access|Operation not permitted|os error 1/i.test(error));

  return (
    <div
      className="fixed inset-0 z-50 bg-black/50 flex items-center justify-center p-4"
      onClick={(e) => {
        if (!executing && e.target === e.currentTarget) setModal("showExecModal", false);
      }}
    >
      <div className="w-full max-w-xl mac-sheet overflow-hidden flex flex-col max-h-[80vh]">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div>
            <h2 className="text-[15px] font-semibold">
              {executing
                ? "Executing Partition Operations..."
                : error
                ? "Operation Failed"
                : lastSummary?.dry_run
                ? "Dry-Run Passed"
                : "Operations Completed"}
            </h2>
            <p className="text-[12px]" style={{ color: "var(--text-muted)" }}>
              {progress?.phase} — Step {displayStep} / {progress?.total_steps ?? 0}
            </p>
          </div>
          {!executing && (
            <button
              type="button"
              onClick={() => setModal("showExecModal", false)}
              className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
              style={{ color: "var(--text-secondary)" }}
            >
              <X size={16} />
            </button>
          )}
        </div>

        <div className="p-5 flex flex-col gap-4 overflow-y-auto">
          <div className="flex flex-col gap-1.5">
            <div className="flex justify-between text-[12px] font-mono-num">
              <span>{progress?.message}</span>
              <span className="font-semibold">{pct.toFixed(0)}%</span>
            </div>
            <div className="h-2.5 w-full rounded-full overflow-hidden" style={{ backgroundColor: "var(--bg-muted)" }}>
              <div
                className="h-full rounded-full transition-all duration-200"
                style={{
                  width: `${pct}%`,
                  backgroundColor: error ? "var(--danger)" : "var(--accent)",
                }}
              />
            </div>
          </div>

          {error && (
            <div className="p-3 rounded-lg text-[12px] flex items-start gap-2" style={{ backgroundColor: "var(--danger-soft)", color: "var(--danger)" }}>
              <WarningCircle size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span className="font-mono-num break-all">{error}</span>
            </div>
          )}

          {isTccError && (
            <div
              className="mac-group p-3.5 flex flex-col gap-2.5 text-[12px]"
              style={{
                backgroundColor: "var(--warning-soft)",
                borderColor: "color-mix(in srgb, var(--warning) 35%, transparent)",
              }}
            >
              <div className="flex items-start gap-2" style={{ color: "var(--warning)" }}>
                <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
                <div className="flex flex-col gap-1">
                  <span className="font-semibold">Full Disk Access Required</span>
                  <span style={{ color: "var(--text-secondary)" }}>
                    macOS blocked raw access to this disk. Grant Full Disk Access to{" "}
                    <strong>DiskExpert</strong> (or your terminal when running in dev mode) in{" "}
                    <strong>System Settings → Privacy &amp; Security → Full Disk Access</strong>,
                    then relaunch and retry.
                  </span>
                </div>
              </div>
              <div>
                <button
                  type="button"
                  onClick={() => void api.openFullDiskAccessSettings()}
                  className="mac-btn-secondary inline-flex items-center gap-1.5 text-[12px]"
                >
                  <ArrowSquareOut size={14} />
                  <span>Open Full Disk Access Settings…</span>
                </button>
              </div>
            </div>
          )}

          {lastSummary && !error && (
            <div
              className="p-3 rounded-lg text-[12px] flex items-center gap-2"
              style={{ backgroundColor: "var(--success-soft)", color: "var(--success)" }}
            >
              <CheckCircle size={18} weight="fill" />
              <span>
                {lastSummary.dry_run
                  ? "Dry-run simulation validated every step with zero errors."
                  : `All ${lastSummary.steps_completed} steps completed & verified (fsck + GPT CRC32 clean).`}
              </span>
            </div>
          )}

          <div className="border rounded-xl overflow-hidden" style={{ borderColor: "var(--border-subtle)" }}>
            <button
              onClick={() => setShowLogs((v) => !v)}
              className="w-full px-3 py-2 flex items-center justify-between text-[12px] font-medium"
              style={{ backgroundColor: "var(--bg-window)" }}
            >
              <span>Engine Log ({(lastSummary?.logs ?? logs).length} lines)</span>
              {showLogs ? <CaretDown size={14} /> : <CaretRight size={14} />}
            </button>
            {showLogs && (
              <pre
                className="p-3 text-[11px] font-mono-num overflow-x-auto max-h-56 overflow-y-auto m-0 leading-relaxed"
                style={{ backgroundColor: "var(--bg-surface)", color: "var(--text-secondary)" }}
              >
                {(lastSummary?.logs ?? logs).join("\n") || "Waiting for engine events..."}
              </pre>
            )}
          </div>
        </div>

        {!executing && (
          <div className="px-5 py-3 border-t flex justify-end" style={{ borderColor: "var(--border-subtle)" }}>
            <button
              type="button"
              onClick={() => setModal("showExecModal", false)}
              className="mac-btn-primary"
            >
              Close
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
