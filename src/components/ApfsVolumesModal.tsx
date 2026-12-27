import { useState } from "react";
import {
  FolderOpen,
  Lock,
  Plus,
  ShieldWarning,
  Stack,
  Trash,
  WarningCircle,
  X,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  formatBytes,
  getPartitionProtectionReason,
  isPartitionProtected,
  type DiskInfo,
} from "../types/disk";

const SYSTEM_ROLES = new Set([
  "System",
  "Data",
  "Preboot",
  "Recovery",
  "VM",
  "Update",
  "xART",
  "Hardware",
]);

export function ApfsVolumesModal({ disk }: { disk: DiskInfo }) {
  const {
    selectedPartitionId,
    apfsContainer,
    apfsLoading,
    setModal,
    addApfsVolume,
    deleteApfsVolume,
    revealPath,
  } = useDiskStore();

  const part = disk.partitions.find((p) => p.id === selectedPartitionId) ?? null;
  const protectedPart = isPartitionProtected(disk, part);

  const [name, setName] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [reserveMib, setReserveMib] = useState("");
  const [quotaMib, setQuotaMib] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  if (!part) return null;

  const canAdd = !protectedPart && !apfsLoading && name.trim().length > 0 && Boolean(apfsContainer);

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!canAdd) return;
    const r = reserveMib.trim() ? Math.max(0, Number(reserveMib) || 0) : null;
    const q = quotaMib.trim() ? Math.max(0, Number(quotaMib) || 0) : null;
    await addApfsVolume(name.trim(), caseSensitive, r && r > 0 ? r : null, q && q > 0 ? q : null);
    setName("");
    setReserveMib("");
    setQuotaMib("");
    setCaseSensitive(false);
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (!apfsLoading && e.target === e.currentTarget) setModal("showApfsVolumesModal", false);
      }}
    >
      <div className="w-full max-w-lg mac-sheet overflow-hidden flex flex-col max-h-[85vh]">
        <div
          className="px-5 py-4 border-b flex items-center justify-between gap-3"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="flex items-center gap-2.5 min-w-0">
            <Stack size={18} weight="duotone" style={{ color: "var(--accent)" }} />
            <div className="min-w-0">
              <h2 className="text-[15px] font-semibold m-0 truncate">
                APFS Volumes — {part.name}
              </h2>
              <p className="text-[11.5px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
                {apfsContainer
                  ? `Container ${apfsContainer.container_ref} · ${formatBytes(
                      apfsContainer.capacity_ceiling
                    )} shared pool · ${formatBytes(apfsContainer.capacity_free)} free`
                  : "All volumes inside an APFS container share space dynamically"}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={() => setModal("showApfsVolumesModal", false)}
            className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
            style={{ color: "var(--text-secondary)" }}
          >
            <X size={16} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4 overflow-y-auto">
          {protectedPart && (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <ShieldWarning size={16} weight="fill" className="shrink-0 mt-0.5" />
              <span>
                {getPartitionProtectionReason(disk, part)} Showing read-only container volumes.
              </span>
            </div>
          )}

          {apfsLoading && !apfsContainer ? (
            <div className="py-10 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
              Loading APFS container volumes…
            </div>
          ) : !apfsContainer ? (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--bg-group)", color: "var(--text-secondary)" }}
            >
              <WarningCircle size={16} className="shrink-0 mt-0.5" />
              <span>No synthesized APFS container was found for this partition.</span>
            </div>
          ) : (
            <>
              <div className="flex flex-col gap-1.5">
                <div className="flex items-center justify-between px-1">
                  <span
                    className="text-[11px] font-semibold uppercase tracking-wider"
                    style={{ color: "var(--text-muted)" }}
                  >
                    Volumes ({apfsContainer.volumes.length})
                  </span>
                  <span className="text-[11px] font-mono-num" style={{ color: "var(--text-muted)" }}>
                    Store: {apfsContainer.physical_store}
                  </span>
                </div>

                <div className="mac-group divide-y" style={{ borderColor: "var(--border-subtle)" }}>
                  {apfsContainer.volumes.map((v) => {
                    const isSystemRole = v.roles.some((r) => SYSTEM_ROLES.has(r));
                    const isLast = apfsContainer.volumes.length <= 1;
                    const canDelete = !protectedPart && !isSystemRole && !isLast && !apfsLoading;
                    const confirming = confirmDeleteId === v.device_id;

                    return (
                      <div key={v.device_id} className="px-3.5 py-2.5 flex items-center justify-between gap-3">
                        <div className="min-w-0 flex flex-col gap-0.5">
                          <div className="flex items-center gap-2 flex-wrap">
                            <span className="text-[13px] font-medium truncate">
                              {v.name || v.device_id}
                            </span>
                            <span
                              className="text-[11px] font-mono-num"
                              style={{ color: "var(--text-muted)" }}
                            >
                              {v.device_id}
                            </span>
                            {v.roles.map((role) => (
                              <span
                                key={role}
                                className="px-1.5 py-0.5 rounded text-[10px] font-medium"
                                style={{
                                  backgroundColor: SYSTEM_ROLES.has(role)
                                    ? "var(--warning-soft)"
                                    : "var(--accent-soft)",
                                  color: SYSTEM_ROLES.has(role)
                                    ? "var(--warning)"
                                    : "var(--accent)",
                                }}
                              >
                                {role}
                              </span>
                            ))}
                            {(v.encrypted || v.locked) && (
                              <Lock size={12} style={{ color: "var(--text-muted)" }} />
                            )}
                          </div>
                          <div
                            className="text-[11px] font-mono-num flex items-center gap-2 flex-wrap"
                            style={{ color: "var(--text-secondary)" }}
                          >
                            <span>Used {formatBytes(v.capacity_in_use)}</span>
                            {v.capacity_reserve > 0 && (
                              <span>· Reserve {formatBytes(v.capacity_reserve)}</span>
                            )}
                            {v.capacity_quota > 0 && (
                              <span>· Quota {formatBytes(v.capacity_quota)}</span>
                            )}
                            {v.mount_point && <span>· {v.mount_point}</span>}
                          </div>
                        </div>

                        <div className="flex items-center gap-1.5 shrink-0">
                          {v.mount_point && (
                            <button
                              type="button"
                              onClick={() => void revealPath(v.mount_point!)}
                              className="mac-btn-secondary h-[24px] px-2 text-[11px]"
                              title="Reveal in Finder"
                            >
                              <FolderOpen size={12} />
                            </button>
                          )}
                          {confirming ? (
                            <div className="flex items-center gap-1">
                              <button
                                type="button"
                                onClick={() => setConfirmDeleteId(null)}
                                className="mac-btn-secondary h-[24px] px-2 text-[11px]"
                              >
                                Cancel
                              </button>
                              <button
                                type="button"
                                disabled={!canDelete}
                                onClick={() => {
                                  setConfirmDeleteId(null);
                                  void deleteApfsVolume(v.device_id);
                                }}
                                className="h-[24px] px-2 rounded-[6px] text-[11px] font-semibold text-white disabled:opacity-40"
                                style={{ backgroundColor: "var(--danger)" }}
                              >
                                Delete
                              </button>
                            </div>
                          ) : (
                            <button
                              type="button"
                              disabled={!canDelete}
                              onClick={() => setConfirmDeleteId(v.device_id)}
                              className="mac-btn-secondary h-[24px] px-2 text-[11px]"
                              style={{ color: canDelete ? "var(--danger)" : undefined }}
                              title={
                                isLast
                                  ? "Cannot delete the last volume in a container"
                                  : isSystemRole
                                  ? "System volume is protected"
                                  : protectedPart
                                  ? "Protected disk"
                                  : `Delete ${v.name}`
                              }
                            >
                              <Trash size={12} />
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>

              <form onSubmit={handleAdd} className="mac-group p-3.5 flex flex-col gap-3">
                <div className="text-[12px] font-semibold flex items-center gap-1.5">
                  <Plus size={13} weight="bold" style={{ color: "var(--accent)" }} />
                  Add Space-Sharing Volume
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                      Volume Name
                    </label>
                    <input
                      value={name}
                      disabled={protectedPart || apfsLoading}
                      onChange={(e) => setName(e.target.value)}
                      placeholder="e.g. Projects"
                      className="mac-field w-full"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                      Format
                    </label>
                    <select
                      value={caseSensitive ? "apfsx" : "apfs"}
                      disabled={protectedPart || apfsLoading}
                      onChange={(e) => setCaseSensitive(e.target.value === "apfsx")}
                      className="mac-field w-full"
                    >
                      <option value="apfs">APFS</option>
                      <option value="apfsx">APFS (Case-sensitive)</option>
                    </select>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                      Reserve Size (MiB, optional)
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={reserveMib}
                      disabled={protectedPart || apfsLoading}
                      onChange={(e) => setReserveMib(e.target.value)}
                      placeholder="None"
                      className="mac-field font-mono-num w-full"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                      Quota Limit (MiB, optional)
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={quotaMib}
                      disabled={protectedPart || apfsLoading}
                      onChange={(e) => setQuotaMib(e.target.value)}
                      placeholder="Unlimited"
                      className="mac-field font-mono-num w-full"
                    />
                  </div>
                </div>

                <div className="flex items-center justify-between pt-1">
                  <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                    Applies immediately — no partition move needed.
                  </span>
                  <button
                    type="submit"
                    disabled={!canAdd}
                    className="mac-btn-primary h-[27px] px-3 text-[12px]"
                  >
                    {apfsLoading ? "Working…" : "Add Volume"}
                  </button>
                </div>
              </form>
            </>
          )}
        </div>

        <div
          className="px-5 py-3 border-t flex justify-end"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <button
            type="button"
            onClick={() => setModal("showApfsVolumesModal", false)}
            className="mac-btn-secondary"
          >
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
