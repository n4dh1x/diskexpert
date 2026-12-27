import { useEffect, useRef, useState } from "react";
import {
  Archive,
  ArrowsMerge,
  ArrowsOutLineHorizontal,
  CheckCircle,
  DotsThree,
  Eject,
  Eraser,
  Flask,
  FolderOpen,
  HardDrive,
  PencilSimple,
  Plus,
  ShieldCheck,
  Stack,
  Trash,
  Warning,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  formatBytes,
  getDiskProtectionReason,
  getPartitionProtectionReason,
  isDiskProtected,
  isPartitionProtected,
  MIB,
  type DiskInfo,
} from "../types/disk";
import { PartitionMapBar } from "./PartitionMapBar";
import { PartitionPieChart } from "./PartitionPieChart";

function StatCell({ label, value }: { label: string; value: string }) {
  return (
    <div className="px-4 py-3 flex flex-col gap-0.5 min-w-0">
      <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
        {label}
      </span>
      <span className="text-[13.5px] font-semibold tabular-nums truncate">{value}</span>
    </div>
  );
}

export function DiskOverview({ disk }: { disk: DiskInfo }) {
  const {
    vizMode,
    setVizMode,
    selectedPartitionId,
    selectPartition,
    openCreateModal,
    openApfsVolumesModal,
    queueOperation,
    setModal,
    simulated,
    verifyLab,
    deleteLab,
    mountSelected,
    unmountSelected,
    ejectSelected,
    revealPath,
    integrityReports,
    loading,
  } = useDiskStore();

  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [menuOpen]);

  const activeDisk = simulated?.disk ?? disk;
  const report = disk.lab_id ? integrityReports[disk.lab_id] : undefined;
  const selectedIdx = activeDisk.partitions.findIndex((p) => p.id === selectedPartitionId);
  const selectedPart = selectedIdx >= 0 ? activeDisk.partitions[selectedIdx] : null;
  const leftNeighbor = selectedIdx > 0 ? activeDisk.partitions[selectedIdx - 1] : null;

  const diskProtected = isDiskProtected(activeDisk);
  const selectedPartProtected = isPartitionProtected(activeDisk, selectedPart);
  const leftNeighborProtected = isPartitionProtected(activeDisk, leftNeighbor);

  const canMergeLeft =
    !!selectedPart &&
    !!leftNeighbor &&
    !diskProtected &&
    !selectedPartProtected &&
    !leftNeighborProtected &&
    leftNeighbor.can_grow;
  const canEject =
    !diskProtected &&
    (disk.kind === "external" || (disk.kind === "virtualimage" && disk.is_mounted));

  const totalUsed = activeDisk.partitions.reduce((acc, p) => acc + (p.used_bytes ?? 0), 0);
  const totalFree = Math.max(0, activeDisk.total_bytes - totalUsed);
  const focusCapacity = selectedPart ? selectedPart.size_bytes : activeDisk.total_bytes;
  const focusUsed = selectedPart
    ? selectedPart.used_bytes !== null
      ? formatBytes(selectedPart.used_bytes)
      : "—"
    : formatBytes(totalUsed);
  const focusFree = selectedPart
    ? selectedPart.free_bytes !== null
      ? formatBytes(selectedPart.free_bytes)
      : "—"
    : formatBytes(totalFree);
  const focusFormat = selectedPart
    ? FS_COLORS[selectedPart.filesystem]?.label ?? selectedPart.filesystem
    : activeDisk.scheme.toUpperCase();

  const focusName = selectedPart ? selectedPart.name : disk.name;
  const focusSub = selectedPart
    ? `${focusFormat} · ${formatBytes(selectedPart.size_bytes)}`
    : `${
        disk.scheme === "gpt"
          ? "GUID Partition Map"
          : disk.scheme === "mbr"
          ? "Master Boot Record"
          : "Raw Media"
      } · ${formatBytes(disk.total_bytes)}`;

  return (
    <div className="px-7 py-6 flex flex-col gap-5 max-w-5xl mx-auto w-full">
      {/* Calm Apple Disk Utility Hero Header */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-center gap-3.5 min-w-0">
          <div
            className="w-11 h-11 rounded-[11px] shrink-0 flex items-center justify-center border"
            style={{
              background:
                "linear-gradient(160deg, rgba(160,160,170,0.34) 0%, rgba(110,110,118,0.18) 100%)",
              borderColor: "var(--border-strong)",
              boxShadow: "inset 0 1px 0 rgba(255,255,255,0.28), 0 2px 6px rgba(0,0,0,0.10)",
            }}
          >
            {disk.lab_id ? (
              <Flask size={22} weight="duotone" style={{ color: "var(--accent)" }} />
            ) : (
              <HardDrive size={22} weight="duotone" style={{ color: "var(--text-primary)" }} />
            )}
          </div>

          <div className="min-w-0 flex flex-col gap-0.5">
            <div className="flex items-center gap-2 flex-wrap">
              <h1 className="text-[20px] font-semibold tracking-tight m-0 leading-tight truncate">
                {focusName}
              </h1>
              {disk.lab_id && (
                <span
                  className="px-2 py-0.5 rounded-full text-[10px] font-semibold"
                  style={{ backgroundColor: "var(--accent-soft)", color: "var(--accent)" }}
                >
                  Lab
                </span>
              )}
              {(diskProtected || selectedPartProtected) && (
                <span
                  className="px-2 py-0.5 rounded-full text-[10px] font-semibold inline-flex items-center gap-1"
                  style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
                >
                  <ShieldCheck size={11} weight="fill" /> Protected
                </span>
              )}
            </div>
            <div className="text-[12px] tabular-nums" style={{ color: "var(--text-secondary)" }}>
              {focusSub}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <div className="mac-segmented">
            <button type="button" data-active={vizMode === "bar"} onClick={() => setVizMode("bar")}>
              Bar
            </button>
            <button type="button" data-active={vizMode === "pie"} onClick={() => setVizMode("pie")}>
              Pie
            </button>
          </div>

          {disk.lab_id && (
            <button
              disabled={loading}
              onClick={() => verifyLab(disk.lab_id!)}
              className="mac-btn-secondary"
              style={{ color: "var(--accent)" }}
            >
              <CheckCircle size={14} weight="bold" />
              Verify
            </button>
          )}

          {/* Consolidated More Actions Popover */}
          <div className="relative" ref={menuRef}>
            <button
              type="button"
              onClick={() => setMenuOpen((v) => !v)}
              className="mac-btn-secondary px-2"
              title="More actions"
            >
              <DotsThree size={16} weight="bold" />
            </button>
            {menuOpen && (
              <div
                className="absolute right-0 mt-1.5 w-52 mac-sheet py-1.5 z-30 flex flex-col"
                style={{ fontSize: "12.5px" }}
              >
                {selectedPart && (
                  <>
                    <button
                      disabled={selectedPartProtected}
                      onClick={() => {
                        setMenuOpen(false);
                        setModal("showRenameModal", true);
                      }}
                      className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)] disabled:opacity-40"
                    >
                      <PencilSimple size={14} /> Rename Volume
                    </button>
                    <button
                      disabled={!canMergeLeft}
                      onClick={() => {
                        setMenuOpen(false);
                        if (leftNeighbor) {
                          queueOperation({
                            op: "merge_into_left",
                            left_partition_id: leftNeighbor.id,
                            right_partition_id: selectedPart.id,
                          });
                        }
                      }}
                      className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)] disabled:opacity-40"
                    >
                      <ArrowsMerge size={14} /> Merge Into Left
                    </button>
                    <button
                      onClick={() => {
                        setMenuOpen(false);
                        setModal("showBackupModal", true);
                      }}
                      className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                    >
                      <Archive size={14} /> Backup / Restore…
                    </button>
                    {selectedPart.filesystem === "apfs" && (
                      <button
                        onClick={() => {
                          setMenuOpen(false);
                          void openApfsVolumesModal(selectedPart.id);
                        }}
                        className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                      >
                        <Stack size={14} /> APFS Volumes…
                      </button>
                    )}
                    {selectedPart.mount_point ? (
                      <>
                        <button
                          onClick={() => {
                            setMenuOpen(false);
                            revealPath(selectedPart.mount_point!);
                          }}
                          className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                        >
                          <FolderOpen size={14} /> Reveal in Finder
                        </button>
                        <button
                          disabled={selectedPartProtected}
                          onClick={() => {
                            setMenuOpen(false);
                            unmountSelected(selectedPart.id);
                          }}
                          className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)] disabled:opacity-40"
                        >
                          <Eject size={14} /> Unmount Volume
                        </button>
                      </>
                    ) : (
                      <button
                        onClick={() => {
                          setMenuOpen(false);
                          mountSelected(selectedPart.id);
                        }}
                        className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                      >
                        <HardDrive size={14} /> Mount Volume
                      </button>
                    )}
                    <div className="my-1 border-t" style={{ borderColor: "var(--border-subtle)" }} />
                  </>
                )}

                {activeDisk.image_path !== null && (
                  <button
                    disabled={loading}
                    onClick={() => {
                      setMenuOpen(false);
                      queueOperation({
                        op: "expand_virtual_disk",
                        new_total_bytes: activeDisk.total_bytes + 512 * MIB,
                      });
                    }}
                    className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                  >
                    <ArrowsOutLineHorizontal size={14} /> Expand Disk +512 MiB
                  </button>
                )}

                {canEject && (
                  <button
                    disabled={loading}
                    onClick={() => {
                      setMenuOpen(false);
                      ejectSelected();
                    }}
                    className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                  >
                    <Eject size={14} /> Eject Disk
                  </button>
                )}

                {disk.lab_id && (
                  <button
                    onClick={() => {
                      setMenuOpen(false);
                      deleteLab(disk.lab_id!);
                    }}
                    className="px-3 py-1.5 text-left flex items-center gap-2 hover:bg-[var(--bg-hover)]"
                    style={{ color: "var(--danger)" }}
                  >
                    <Trash size={14} /> Delete Lab Image
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Protection Banner (shown only on protected disks / system partitions) */}
      {(diskProtected || selectedPartProtected) && (
        <div
          className="px-3.5 py-2.5 rounded-[10px] text-[12px] flex items-center gap-2.5 border"
          style={{
            backgroundColor: "var(--warning-soft)",
            borderColor: "rgba(255, 159, 10, 0.35)",
            color: "var(--warning)",
          }}
        >
          <ShieldCheck size={15} weight="fill" className="shrink-0" />
          <span className="truncate font-medium">
            {selectedPartProtected && selectedPart
              ? getPartitionProtectionReason(activeDisk, selectedPart)
              : getDiskProtectionReason(activeDisk)}{" "}
            — read-only inspection & backup enabled.
          </span>
        </div>
      )}

      {/* Simulated preview notice */}
      {simulated && (
        <div
          className="px-3.5 py-2 rounded-[9px] text-[12px] flex items-center gap-2 border"
          style={{
            backgroundColor: "var(--accent-soft)",
            borderColor: "rgba(10,132,255,0.28)",
            color: "var(--accent)",
          }}
        >
          <Warning size={14} weight="fill" />
          <span>
            Previewing {simulated.plan.steps.length} staged step(s) — apply in Queue to write changes.
          </span>
        </div>
      )}

      {/* Storage Visualization */}
      <section className="py-2">
        {vizMode === "bar" ? (
          <PartitionMapBar disk={activeDisk} />
        ) : (
          <PartitionPieChart disk={activeDisk} />
        )}
      </section>

      {/* Clean 4-Stat Summary Bar */}
      <section
        className="mac-group grid grid-cols-2 sm:grid-cols-4 divide-x"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <StatCell label="Capacity" value={formatBytes(focusCapacity)} />
        <StatCell label="Used" value={focusUsed} />
        <StatCell label="Available" value={focusFree} />
        <StatCell label="Format" value={focusFormat} />
      </section>

      {/* Integrity Verification Result Banner */}
      {report && (
        <div
          className="p-3 rounded-[10px] border flex items-center justify-between gap-3 text-[12px]"
          style={{
            backgroundColor: report.all_passed ? "var(--success-soft)" : "var(--danger-soft)",
            borderColor: report.all_passed ? "var(--success)" : "var(--danger)",
            color: report.all_passed ? "var(--success)" : "var(--danger)",
          }}
        >
          <span className="font-semibold flex items-center gap-2">
            <CheckCircle size={15} weight="fill" />
            {report.all_passed
              ? "All partitions passed fsck & SHA-256 verification."
              : "Integrity verification detected issues."}
          </span>
        </div>
      )}

      {/* Streamlined 3-Action Strip for Selected Partition */}
      {selectedPart && (
        <section className="flex flex-wrap items-center justify-between gap-2 px-0.5">
          <div className="flex items-center gap-2 min-w-0">
            <span
              className="w-2.5 h-2.5 rounded-[3px] shrink-0"
              style={{ backgroundColor: FS_COLORS[selectedPart.filesystem]?.solid ?? "#8e8e93" }}
            />
            <span className="text-[12.5px] font-semibold truncate">{selectedPart.name}</span>
          </div>
          <div className="flex items-center gap-2">
            {selectedPart.filesystem === "apfs" && (
              <button
                type="button"
                onClick={() => void openApfsVolumesModal(selectedPart.id)}
                className="mac-btn-secondary h-[27px] text-[12px] px-3"
              >
                <Stack size={12} /> Volumes…
              </button>
            )}
            <button
              disabled={selectedPartProtected}
              onClick={() => setModal("showResizeModal", true)}
              className="mac-btn-primary h-[27px] text-[12px] px-3"
            >
              Upsize / Downsize
            </button>
            <button
              disabled={selectedPartProtected}
              onClick={() => setModal("showFormatModal", true)}
              className="mac-btn-secondary h-[27px] text-[12px] px-3"
            >
              <Eraser size={12} /> Format
            </button>
            <button
              disabled={selectedPartProtected}
              onClick={() => queueOperation({ op: "delete", partition_id: selectedPart.id })}
              className="mac-btn-secondary h-[27px] text-[12px] px-3"
              style={{ color: "var(--danger)" }}
            >
              <Trash size={12} /> Delete
            </button>
          </div>
        </section>
      )}

      {/* Simplified 4-Column Inset-Grouped Partition Table */}
      <section className="flex flex-col gap-2">
        <div className="flex items-center justify-between px-1">
          <h2
            className="text-[11px] font-semibold uppercase tracking-wider m-0"
            style={{ color: "var(--text-muted)" }}
          >
            Partitions
          </h2>
          {activeDisk.free_regions.length > 0 && !diskProtected && (
            <button
              onClick={() => openCreateModal()}
              className="text-[12px] font-medium inline-flex items-center gap-1 hover:underline"
              style={{ color: "var(--accent)" }}
            >
              <Plus size={12} weight="bold" />
              New Partition
            </button>
          )}
        </div>

        <div className="mac-group overflow-x-auto">
          <table className="w-full text-[12.5px] border-collapse">
            <thead>
              <tr
                className="border-b text-left text-[11px] font-medium"
                style={{ borderColor: "var(--border-subtle)", color: "var(--text-muted)" }}
              >
                <th className="py-2 px-4">Volume</th>
                <th className="py-2 px-3">Format</th>
                <th className="py-2 px-3 text-right">Size</th>
                <th className="py-2 px-4 text-right">Status</th>
              </tr>
            </thead>
            <tbody>
              {activeDisk.partitions.map((p) => {
                const pal = FS_COLORS[p.filesystem] ?? FS_COLORS.unknown;
                const sel = p.id === selectedPartitionId;
                const partProt = isPartitionProtected(activeDisk, p);
                return (
                  <tr
                    key={p.id}
                    onClick={() => selectPartition(p.id)}
                    className="border-b last:border-b-0 cursor-pointer transition-colors"
                    style={{
                      borderColor: "var(--border-subtle)",
                      backgroundColor: sel ? "var(--accent-soft)" : "transparent",
                    }}
                  >
                    <td className="py-2.5 px-4 font-medium">
                      <div className="flex items-center gap-2">
                        <span
                          className="w-2.5 h-2.5 rounded-[3px] shrink-0"
                          style={{ backgroundColor: pal.solid }}
                        />
                        <span>{p.name}</span>
                      </div>
                    </td>
                    <td className="py-2.5 px-3" style={{ color: "var(--text-secondary)" }}>
                      {pal.label}
                    </td>
                    <td className="py-2.5 px-3 text-right font-mono-num">
                      {formatBytes(p.size_bytes)}
                    </td>
                    <td
                      className="py-2.5 px-4 text-right text-[11.5px]"
                      style={{ color: partProt ? "var(--warning)" : "var(--text-secondary)" }}
                    >
                      {partProt
                        ? p.filesystem === "efi"
                          ? "Protected · EFI"
                          : p.is_system_reserved
                          ? "Protected · System"
                          : "Protected"
                        : [p.can_shrink && "Shrink", p.can_grow && "Grow", p.can_move && "Move"]
                            .filter(Boolean)
                            .join(" · ") || "Inspect"}
                    </td>
                  </tr>
                );
              })}

              {activeDisk.free_regions.map((fr) => (
                <tr
                  key={fr.id}
                  onClick={() => !diskProtected && openCreateModal(fr)}
                  className={`border-b last:border-b-0 transition-colors ${
                    diskProtected ? "" : "cursor-pointer hover:bg-[var(--bg-hover)]"
                  }`}
                  style={{ borderColor: "var(--border-subtle)", color: "var(--text-muted)" }}
                >
                  <td className="py-2.5 px-4 italic">Free Space</td>
                  <td className="py-2.5 px-3">Unallocated</td>
                  <td className="py-2.5 px-3 text-right font-mono-num">
                    {formatBytes(fr.size_bytes)}
                  </td>
                  <td className="py-2.5 px-4 text-right">
                    {diskProtected ? (
                      <span className="text-[11px]" style={{ color: "var(--warning)" }}>
                        Protected
                      </span>
                    ) : (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          openCreateModal(fr);
                        }}
                        className="mac-btn-secondary h-[24px] px-2.5 text-[11px]"
                        style={{ color: "var(--accent)" }}
                      >
                        <Plus size={11} weight="bold" />
                        Create
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
