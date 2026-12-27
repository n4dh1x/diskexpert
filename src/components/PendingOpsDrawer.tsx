import { useState } from "react";
import {
  ArrowCounterClockwise,
  CheckCircle,
  Play,
  ShieldWarning,
  Trash,
  Warning,
  X,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import { describeOperation, describeStep, formatBytes, isDiskProtected } from "../types/disk";

export function PendingOpsDrawer() {
  const {
    showQueueDrawer,
    setModal,
    stagedOps,
    simulated,
    disks,
    selectedDiskId,
    undoOperation,
    clearOperations,
    runPlan,
  } = useDiskStore();
  const [confirmApply, setConfirmApply] = useState(false);

  if (!showQueueDrawer) return null;

  const plan = simulated?.plan;
  const activeDisk = disks.find((d) => d.id === selectedDiskId) ?? null;
  const diskProtected = isDiskProtected(activeDisk);
  const hasErrors = (simulated?.errors.length ?? 0) > 0;

  return (
    <div className="fixed inset-y-0 right-0 z-40 w-96 border-l shadow-2xl flex flex-col" style={{ backgroundColor: "var(--bg-surface)", borderColor: "var(--border-strong)" }}>
      <div className="px-4 py-3.5 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
        <div>
          <h3 className="text-[14px] font-semibold">Pending Operations ({stagedOps.length})</h3>
          {plan && (
            <p className="text-[11px] font-mono-num" style={{ color: "var(--text-muted)" }}>
              {plan.steps.length} atomic steps · ~{formatBytes(plan.estimated_bytes_moved)} moved
            </p>
          )}
        </div>
        <button onClick={() => setModal("showQueueDrawer", false)} className="p-1 rounded-lg">
          <X size={16} />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-4">
        {stagedOps.length === 0 ? (
          <div className="py-16 text-center text-[13px]" style={{ color: "var(--text-muted)" }}>
            No operations staged. Drag a divider or partition edge on the map to queue changes.
          </div>
        ) : (
          <>
            <section className="flex flex-col gap-2">
              <div className="text-[11px] font-semibold uppercase tracking-wider" style={{ color: "var(--text-muted)" }}>
                Staged Changes
              </div>
              {stagedOps.map((op, i) => (
                <div
                  key={i}
                  className="px-3 py-2 rounded-lg border text-[12px]"
                  style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-subtle)" }}
                >
                  {describeOperation(op)}
                </div>
              ))}
            </section>

            {hasErrors && (
              <div className="p-3 rounded-lg text-[12px] flex flex-col gap-1" style={{ backgroundColor: "var(--danger-soft)", color: "var(--danger)" }}>
                <div className="font-semibold flex items-center gap-1.5">
                  <Warning size={14} weight="fill" /> Validation Errors
                </div>
                {simulated!.errors.map((e, i) => (
                  <div key={i}>{e}</div>
                ))}
              </div>
            )}

            {plan && plan.warnings.length > 0 && (
              <div className="p-3 rounded-lg text-[12px] flex flex-col gap-1" style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}>
                <div className="font-semibold flex items-center gap-1.5">
                  <ShieldWarning size={14} weight="fill" /> Safety Notices
                </div>
                {plan.warnings.map((w, i) => (
                  <div key={i}>{w}</div>
                ))}
              </div>
            )}

            {plan && plan.steps.length > 0 && (
              <section className="flex flex-col gap-1.5">
                <div className="text-[11px] font-semibold uppercase tracking-wider" style={{ color: "var(--text-muted)" }}>
                  Auto-Synthesized Execution Steps
                </div>
                <ol className="flex flex-col gap-1.5">
                  {plan.steps.map((s, i) => (
                    <li
                      key={i}
                      className="px-2.5 py-2 rounded-lg border text-[11px] font-mono-num flex gap-2 items-start"
                      style={{ borderColor: "var(--border-subtle)", color: "var(--text-secondary)" }}
                    >
                      <span className="font-bold shrink-0" style={{ color: "var(--accent)" }}>
                        {i + 1}.
                      </span>
                      <span>{describeStep(s)}</span>
                    </li>
                  ))}
                </ol>
              </section>
            )}
          </>
        )}
      </div>

      {stagedOps.length > 0 && (
        <div className="p-4 border-t flex flex-col gap-2.5" style={{ borderColor: "var(--border-subtle)" }}>
          <div className="flex gap-2">
            <button
              onClick={undoOperation}
              className="flex-1 py-1.5 rounded-lg border text-[12px] font-medium flex items-center justify-center gap-1.5"
              style={{ borderColor: "var(--border-strong)" }}
            >
              <ArrowCounterClockwise size={13} />
              Undo
            </button>
            <button
              onClick={() => {
                clearOperations();
                setConfirmApply(false);
              }}
              className="flex-1 py-1.5 rounded-lg border text-[12px] font-medium flex items-center justify-center gap-1.5"
              style={{ borderColor: "var(--border-strong)" }}
            >
              <Trash size={13} />
              Clear
            </button>
          </div>

          <button
            disabled={hasErrors}
            onClick={() => runPlan(true)}
            className="w-full py-2 rounded-lg border text-[12px] font-semibold flex items-center justify-center gap-1.5 disabled:opacity-40"
            style={{ borderColor: "var(--accent)", color: "var(--accent)" }}
          >
            <CheckCircle size={15} />
            Run Dry-Run Simulation
          </button>

          {!confirmApply ? (
            <button
              disabled={hasErrors || diskProtected}
              onClick={() => setConfirmApply(true)}
              className="w-full py-2.5 rounded-lg text-[13px] font-semibold text-white flex items-center justify-center gap-1.5 disabled:opacity-40"
              style={{ backgroundColor: plan?.destructive ? "var(--danger)" : "var(--accent)" }}
            >
              <Play size={14} weight="fill" />
              {diskProtected
                ? "Blocked on Protected Disk"
                : `Apply Changes${plan?.requires_elevation ? " (Admin)" : ""}`}
            </button>
          ) : (
            <div className="p-3 rounded-lg border flex flex-col gap-2" style={{ borderColor: "var(--danger)", backgroundColor: "var(--danger-soft)" }}>
              <div className="text-[11px] font-semibold" style={{ color: "var(--danger)" }}>
                Confirm writing {plan?.steps.length ?? 0} steps to {plan?.target_disk}?
              </div>
              <div className="flex gap-2">
                <button
                  onClick={() => setConfirmApply(false)}
                  className="flex-1 py-1.5 rounded-md border text-[12px] font-medium"
                  style={{ backgroundColor: "var(--bg-surface)", borderColor: "var(--border-strong)" }}
                >
                  Cancel
                </button>
                <button
                  onClick={() => {
                    setConfirmApply(false);
                    runPlan(false);
                  }}
                  className="flex-1 py-1.5 rounded-md text-[12px] font-semibold text-white"
                  style={{ backgroundColor: "var(--danger)" }}
                >
                  Confirm & Execute
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
