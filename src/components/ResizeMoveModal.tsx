import { useEffect, useState } from "react";
import { ArrowsOutLineHorizontal, ShieldWarning, WarningCircle, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  formatBytes,
  getPartitionProtectionReason,
  isPartitionProtected,
  MIB,
  type DiskInfo,
  type FilesystemKind,
  type PartitionInfo,
} from "../types/disk";

function isMovablePartition(p: PartitionInfo): boolean {
  return (
    p.can_move &&
    ["exfat", "fat32", "ntfs", "ext2", "ext3", "ext4"].includes(p.filesystem) &&
    !p.is_boot_volume &&
    !p.is_system_reserved
  );
}

export function ResizeMoveModal({ disk }: { disk: DiskInfo }) {
  const {
    selectedPartitionId,
    resizeLimits,
    fetchResizeLimits,
    queueOperation,
    setModal,
  } = useDiskStore();
  const sortedParts = [...disk.partitions].sort((a, b) => a.start_lba - b.start_lba);
  const idx = sortedParts.findIndex((p) => p.id === selectedPartitionId);
  const part = idx >= 0 ? sortedParts[idx] : null;

  const [mode, setMode] = useState<"resize" | "split">("resize");
  const initialMib = part ? Math.max(1, Math.floor(part.size_bytes / MIB)) : 64;
  const [sizeMib, setSizeMib] = useState(initialMib);
  const [sizeInput, setSizeInput] = useState(String(initialMib));
  const [startLba, setStartLba] = useState(part ? part.start_lba : 2048);
  const [splitFs, setSplitFs] = useState<FilesystemKind>("exfat");
  const [splitLabel, setSplitLabel] = useState("NEWVOL");

  useEffect(() => {
    if (part) {
      const mib = Math.max(1, Math.floor(part.size_bytes / MIB));
      setMode("resize");
      setSizeMib(mib);
      setSizeInput(String(mib));
      setStartLba(part.start_lba);
      void fetchResizeLimits(part.id);
    }
  }, [part?.id]);

  if (!part) return null;
  const protectedPart = isPartitionProtected(disk, part);

  const ss = disk.sector_size;
  const alignUnit = Math.max(1, Math.floor(MIB / ss));
  const alignUpLba = (lba: number) => Math.ceil(lba / alignUnit) * alignUnit;
  const alignDownLba = (lba: number) => Math.floor(lba / alignUnit) * alignUnit;

  const currentMib = Math.max(1, Math.floor(part.size_bytes / MIB));
  const prevEnd = idx > 0 ? sortedParts[idx - 1].end_lba : disk.first_usable_lba - 1;
  const movable = isMovablePartition(part);
  const minStartLba = movable ? Math.min(alignUpLba(prevEnd + 1), part.start_lba) : part.start_lba;
  const immediateMaxEndLba =
    idx + 1 < sortedParts.length ? sortedParts[idx + 1].start_lba - 1 : disk.last_usable_lba;

  // Compute full reachability including downstream movable partitions that can shift right
  let wallExclusive = idx + 1;
  while (wallExclusive < sortedParts.length && isMovablePartition(sortedParts[wallExclusive])) {
    wallExclusive++;
  }
  const rightWallEndLba =
    wallExclusive < sortedParts.length
      ? sortedParts[wallExclusive].start_lba - 1
      : disk.last_usable_lba;

  let limitEnd = rightWallEndLba;
  for (let j = wallExclusive - 1; j >= idx + 1; j--) {
    const pj = sortedParts[j];
    const lenJ = pj.end_lba - pj.start_lba + 1;
    const maxStartJ = Math.max(alignDownLba(limitEnd - (lenJ - 1)), pj.start_lba);
    limitEnd = maxStartJ - 1;
  }
  const reachableMaxEndLba = Math.max(limitEnd, immediateMaxEndLba, part.end_lba);
  const maxUnallocatedUpsizeMib = Math.max(
    currentMib,
    Math.floor(((reachableMaxEndLba - minStartLba + 1) * ss) / MIB)
  );

  // Safe neighbor space borrowing when adjacent shrinkable partition has free space
  const safeMinNeighborMib = (n: PartitionInfo): number | null => {
    if (n.used_bytes === null) return null;
    const floor = n.filesystem === "apfs" ? 512 : n.filesystem === "fat32" ? 34 : 32;
    return Math.max(floor, Math.ceil((n.used_bytes * 1.15 + 64 * MIB) / MIB));
  };
  const rightNeighbor = idx + 1 < sortedParts.length ? sortedParts[idx + 1] : null;
  const leftNeighbor = idx > 0 ? sortedParts[idx - 1] : null;
  const minRightMib =
    rightNeighbor &&
    !protectedPart &&
    part.can_grow &&
    !isPartitionProtected(disk, rightNeighbor) &&
    rightNeighbor.can_shrink &&
    isMovablePartition(rightNeighbor)
      ? safeMinNeighborMib(rightNeighbor)
      : null;
  const borrowRightMib =
    rightNeighbor && minRightMib !== null
      ? Math.max(0, Math.floor(rightNeighbor.size_bytes / MIB) - minRightMib)
      : 0;
  const minLeftMib =
    leftNeighbor &&
    !protectedPart &&
    part.can_grow &&
    !isPartitionProtected(disk, leftNeighbor) &&
    leftNeighbor.can_shrink &&
    isMovablePartition(part)
      ? safeMinNeighborMib(leftNeighbor)
      : null;
  const borrowLeftMib =
    leftNeighbor && minLeftMib !== null
      ? Math.max(0, Math.floor(leftNeighbor.size_bytes / MIB) - minLeftMib)
      : 0;

  const maxBorrowMib = Math.max(borrowRightMib, borrowLeftMib);
  const maxUpsizeMib = maxUnallocatedUpsizeMib + maxBorrowMib;
  const canGrowMore = maxUpsizeMib > currentMib;
  const extraBorrowMib = mode === "resize" ? Math.max(0, sizeMib - maxUnallocatedUpsizeMib) : 0;
  const borrowSide: "right" | "left" | null =
    extraBorrowMib > 0
      ? borrowRightMib >= extraBorrowMib
        ? "right"
        : borrowLeftMib >= extraBorrowMib
        ? "left"
        : null
      : null;

  const minMib = Math.max(
    16,
    Math.ceil((resizeLimits?.min_bytes ?? Math.max(part.used_bytes ?? 0, 16 * MIB)) / MIB)
  );
  const sliderMin = Math.min(minMib, currentMib);
  const sliderMax =
    mode === "split"
      ? Math.max(sliderMin, currentMib - 16)
      : Math.max(sliderMin, maxUpsizeMib);

  const precedingMib = Math.max(0, Math.round(((startLba - (prevEnd + 1)) * ss) / MIB));
  const maxSpanMib = Math.max(
    sizeMib,
    Math.floor(((reachableMaxEndLba - (prevEnd + 1) + 1) * ss) / MIB)
  );
  const followingMib = Math.max(0, maxSpanMib - precedingMib - sizeMib);
  const willMove = mode === "resize" && borrowSide === null && startLba !== part.start_lba;
  const deltaMib = sizeMib - currentMib;

  const chosenEndLba = startLba + Math.floor((sizeMib * MIB) / ss) - 1;
  const shiftedDownstreamNames: string[] = [];
  if (mode === "resize" && borrowSide === null && chosenEndLba > immediateMaxEndLba) {
    let reqMinStart = alignUpLba(chosenEndLba + 1);
    for (let j = idx + 1; j < wallExclusive; j++) {
      const pj = sortedParts[j];
      const lenJ = pj.end_lba - pj.start_lba + 1;
      if (pj.start_lba < reqMinStart) {
        shiftedDownstreamNames.push(pj.name);
        reqMinStart = alignUpLba(reqMinStart + lenJ);
      } else {
        break;
      }
    }
  }

  const blocker =
    !canGrowMore && wallExclusive < sortedParts.length ? sortedParts[wallExclusive] : null;
  const isVirtualImage = disk.image_path !== null;

  const applySizeMib = (nextRaw: number) => {
    const clamped = Math.max(sliderMin, Math.min(sliderMax, Math.round(nextRaw)));
    setSizeMib(clamped);
    setSizeInput(String(clamped));
    if (mode === "split") return;
    if (clamped > maxUnallocatedUpsizeMib) {
      setStartLba(part.start_lba);
      return;
    }
    const neededSectors = Math.floor((clamped * MIB) / ss);
    const neededEnd = startLba + neededSectors - 1;
    if (neededEnd > reachableMaxEndLba && movable) {
      const shiftedStart = Math.max(
        minStartLba,
        alignDownLba(reachableMaxEndLba - (neededSectors - 1))
      );
      setStartLba(shiftedStart);
    }
  };

  const handleModeSwitch = (next: "resize" | "split") => {
    setMode(next);
    if (next === "split") {
      setStartLba(part.start_lba);
      if (sizeMib >= currentMib - 16) {
        const next = Math.max(sliderMin, Math.floor(currentMib / 2));
        setSizeMib(next);
        setSizeInput(String(next));
      }
    }
  };

  const expandVirtualDiskBy = async (addMib: number) => {
    const nextTotal = disk.total_bytes + addMib * MIB;
    await queueOperation({
      op: "expand_virtual_disk",
      new_total_bytes: nextTotal,
    });
  };

  const submit = async () => {
    if (protectedPart) return;
    if (mode === "split") {
      await queueOperation({
        op: "split",
        partition_id: part.id,
        new_size_bytes: sizeMib * MIB,
        new_filesystem: splitFs,
        new_label: splitLabel.trim() || "NEWVOL",
      });
    } else if (borrowSide === "right" && rightNeighbor && minRightMib !== null) {
      const maxDiv = rightNeighbor.end_lba - Math.ceil((minRightMib * MIB) / ss);
      const minDiv = rightNeighbor.start_lba + alignUnit;
      const rawDiv = alignDownLba(part.start_lba + Math.floor((sizeMib * MIB) / ss));
      const newDividerLba = Math.max(minDiv, Math.min(maxDiv, rawDiv));
      await queueOperation({
        op: "drag_divider",
        left_partition_id: part.id,
        right_partition_id: rightNeighbor.id,
        new_divider_lba: newDividerLba,
      });
    } else if (borrowSide === "left" && leftNeighbor && minLeftMib !== null) {
      const minDiv = leftNeighbor.start_lba + Math.ceil((minLeftMib * MIB) / ss);
      const maxDiv = part.start_lba - alignUnit;
      const rawDiv = alignDownLba(part.end_lba + 1 - Math.floor((sizeMib * MIB) / ss));
      const newDividerLba = Math.max(minDiv, Math.min(maxDiv, rawDiv));
      await queueOperation({
        op: "drag_divider",
        left_partition_id: leftNeighbor.id,
        right_partition_id: part.id,
        new_divider_lba: newDividerLba,
      });
    } else if (willMove) {
      await queueOperation({
        op: "resize_and_move",
        partition_id: part.id,
        new_start_lba: startLba,
        new_size_bytes: sizeMib * MIB,
      });
    } else {
      await queueOperation({
        op: "resize",
        partition_id: part.id,
        new_size_bytes: sizeMib * MIB,
      });
    }
    setModal("showResizeModal", false);
  };

  const submitDisabled =
    protectedPart ||
    (mode === "resize" ? sizeMib === currentMib && !willMove : sizeMib >= currentMib - 15);
  const halfwayUpMib = Math.round(currentMib + (maxUpsizeMib - currentMib) / 2);

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) setModal("showResizeModal", false);
      }}
    >
      <div className="w-full max-w-lg mac-sheet overflow-hidden">
        <div
          className="px-5 py-4 border-b flex items-center justify-between gap-3"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="min-w-0">
            <h2 className="text-[15px] font-semibold m-0 truncate">
              Resize / Upsize — {part.name}
            </h2>
            <p className="text-[12px] font-mono-num m-0" style={{ color: "var(--text-muted)" }}>
              {FS_COLORS[part.filesystem].label} · Current {formatBytes(part.size_bytes)} · Max{" "}
              {formatBytes(maxUpsizeMib * MIB)}
            </p>
          </div>
          <button
            type="button"
            onClick={() => setModal("showResizeModal", false)}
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
              <span>{getPartitionProtectionReason(disk, part)} Resizing and moving are blocked.</span>
            </div>
          )}

          <div className="flex items-center justify-between gap-3">
            <div className="mac-segmented">
              <button
                type="button"
                data-active={mode === "resize"}
                onClick={() => handleModeSwitch("resize")}
              >
                Upsize / Downsize
              </button>
              <button
                type="button"
                data-active={mode === "split"}
                onClick={() => handleModeSwitch("split")}
              >
                Split Partition
              </button>
            </div>

            <span
              className="px-2 py-0.5 rounded-full text-[11px] font-semibold font-mono-num"
              style={{
                backgroundColor:
                  deltaMib > 0
                    ? "var(--success-soft)"
                    : deltaMib < 0
                    ? "var(--warning-soft)"
                    : "var(--bg-group)",
                color:
                  deltaMib > 0
                    ? "var(--success)"
                    : deltaMib < 0
                    ? "var(--warning)"
                    : "var(--text-muted)",
              }}
            >
              {deltaMib > 0
                ? `+${deltaMib} MiB Upsize`
                : deltaMib < 0
                ? `${deltaMib} MiB Downsize`
                : "Unchanged"}
            </span>
          </div>

          <div className="mac-group p-3.5 flex flex-col gap-3">
            <div className="flex items-center justify-between text-[12px]">
              <label className="font-medium">Target Size ({formatBytes(sizeMib * MIB)})</label>
              <span className="font-mono-num" style={{ color: "var(--text-muted)" }}>
                Range: {sliderMin} – {sliderMax} MiB
              </span>
            </div>

            <input
              type="range"
              min={sliderMin}
              max={sliderMax}
              value={Math.max(sliderMin, Math.min(sliderMax, sizeMib))}
              onChange={(e) => applySizeMib(Number(e.target.value))}
              className="w-full"
            />

            {mode === "resize" && (
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => applySizeMib(sliderMin)}
                  className="mac-btn-secondary h-[24px] px-2.5 text-[11px]"
                >
                  Min ({sliderMin} MiB)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setStartLba(part.start_lba);
                    setSizeMib(currentMib);
                    setSizeInput(String(currentMib));
                  }}
                  className="mac-btn-secondary h-[24px] px-2.5 text-[11px]"
                >
                  Current ({currentMib} MiB)
                </button>
                {canGrowMore && halfwayUpMib > currentMib && halfwayUpMib < maxUpsizeMib && (
                  <button
                    type="button"
                    onClick={() => applySizeMib(halfwayUpMib)}
                    className="mac-btn-secondary h-[24px] px-2.5 text-[11px]"
                  >
                    +50% Free ({halfwayUpMib} MiB)
                  </button>
                )}
                {canGrowMore && (
                  <button
                    type="button"
                    onClick={() => applySizeMib(maxUpsizeMib)}
                    className="mac-btn-secondary h-[24px] px-2.5 text-[11px] font-semibold"
                    style={{
                      color: "var(--accent)",
                      borderColor: "rgba(10, 132, 255, 0.42)",
                      backgroundColor: "var(--accent-soft)",
                    }}
                  >
                    Max Available ({maxUpsizeMib} MiB)
                  </button>
                )}
              </div>
            )}

            <div className="grid grid-cols-3 gap-2.5 pt-1">
              <div className="flex flex-col gap-1">
                <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  Free Preceding (MiB)
                </label>
                <input
                  type="number"
                  min={0}
                  disabled={!movable || mode === "split"}
                  value={precedingMib}
                  onChange={(e) => {
                    const m = Math.max(
                      0,
                      Math.min(maxSpanMib - sizeMib, Number(e.target.value) || 0)
                    );
                    const nextLba = alignUpLba(prevEnd + 1 + Math.floor((m * MIB) / ss));
                    setStartLba(nextLba);
                  }}
                  className="mac-field font-mono-num w-full"
                />
              </div>
              <div className="flex flex-col gap-1">
                <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  New Size (MiB)
                </label>
                <input
                  type="number"
                  min={sliderMin}
                  max={sliderMax}
                  value={sizeInput}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setSizeInput(raw);
                    const parsed = Number(raw);
                    if (raw.trim() !== "" && Number.isFinite(parsed) && parsed >= sliderMin && parsed <= sliderMax) {
                      applySizeMib(parsed);
                    }
                  }}
                  onBlur={() => {
                    const parsed = Number(sizeInput);
                    applySizeMib(Number.isFinite(parsed) && sizeInput.trim() !== "" ? parsed : currentMib);
                  }}
                  className="mac-field font-mono-num w-full"
                />
              </div>
              <div className="flex flex-col gap-1">
                <label className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  Free Following (MiB)
                </label>
                <input
                  type="number"
                  readOnly
                  value={followingMib}
                  className="mac-field font-mono-num w-full opacity-70"
                />
              </div>
            </div>
          </div>

          {/* Expand Virtual Disk bar for .img images (prominent when full) */}
          {isVirtualImage && mode === "resize" && (
            <div
              className="p-3 rounded-[10px] border flex flex-wrap items-center justify-between gap-2 text-[12px]"
              style={{
                backgroundColor: canGrowMore ? "var(--bg-group)" : "var(--accent-soft)",
                borderColor: canGrowMore ? "var(--border-subtle)" : "rgba(10, 132, 255, 0.35)",
              }}
            >
              <div className="flex items-center gap-2 min-w-0">
                <ArrowsOutLineHorizontal
                  size={15}
                  style={{ color: canGrowMore ? "var(--text-secondary)" : "var(--accent)" }}
                />
                <span className="truncate font-medium">
                  {canGrowMore
                    ? "Need more room? Expand virtual disk:"
                    : "Virtual disk is full — expand image to upsize:"}
                </span>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {[256, 512, 1024].map((addMib) => (
                  <button
                    key={addMib}
                    type="button"
                    onClick={() => expandVirtualDiskBy(addMib)}
                    className={
                      !canGrowMore && addMib === 512
                        ? "mac-btn-primary h-[24px] px-2 text-[11px]"
                        : "mac-btn-secondary h-[24px] px-2 text-[11px]"
                    }
                  >
                    +{addMib >= 1024 ? "1 GiB" : `${addMib} MiB`}
                  </button>
                ))}
              </div>
            </div>
          )}

          {!isVirtualImage && !canGrowMore && mode === "resize" && (
            <div
              className="p-2.5 rounded-[9px] text-[11.5px] flex items-center gap-2"
              style={{ backgroundColor: "var(--bg-group)", color: "var(--text-secondary)" }}
            >
              <WarningCircle size={15} className="shrink-0" />
              <span>
                {blocker
                  ? `Cannot upsize further: blocked by immovable partition '${blocker.name}' (${FS_COLORS[blocker.filesystem].label}).`
                  : "Cannot upsize further: no unallocated space or eligible shrinkable neighbor remains."}
              </span>
            </div>
          )}

          {borrowSide !== null && mode === "resize" && (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <WarningCircle size={16} className="shrink-0 mt-0.5" weight="fill" />
              <span>
                {borrowSide === "left" && leftNeighbor
                  ? `Upsizing ${part.name} by +${formatBytes(
                      Math.max(0, deltaMib) * MIB
                    )} will automatically shrink '${leftNeighbor.name}' and shift ${part.name} left via WAL recovery journal.`
                  : rightNeighbor
                  ? `Upsizing ${part.name} by +${formatBytes(
                      Math.max(0, deltaMib) * MIB
                    )} will automatically shrink '${rightNeighbor.name}' and shift it right via WAL recovery journal.`
                  : ""}
              </span>
            </div>
          )}

          {mode === "split" && (
            <div className="mac-group p-3.5 grid grid-cols-2 gap-3">
              <div className="flex flex-col gap-1">
                <label className="text-[11px] font-medium" style={{ color: "var(--text-secondary)" }}>
                  New Partition Filesystem
                </label>
                <select
                  value={splitFs}
                  onChange={(e) => setSplitFs(e.target.value as FilesystemKind)}
                  className="mac-field w-full"
                >
                  <option value="exfat">exFAT (Native Rust)</option>
                  <option value="fat32">FAT32 (Native Rust)</option>
                  <option value="ext4">ext4 (e2fsprogs)</option>
                  <option value="ntfs">NTFS (ntfsprogs)</option>
                  <option value="apfs">APFS (macOS diskutil)</option>
                </select>
              </div>
              <div className="flex flex-col gap-1">
                <label className="text-[11px] font-medium" style={{ color: "var(--text-secondary)" }}>
                  Volume Label
                </label>
                <input
                  value={splitLabel}
                  onChange={(e) => setSplitLabel(e.target.value)}
                  className="mac-field w-full"
                />
              </div>
            </div>
          )}

          {resizeLimits?.note && mode === "resize" && (
            <p className="text-[11px] m-0 leading-relaxed" style={{ color: "var(--text-muted)" }}>
              {resizeLimits.note}
            </p>
          )}

          {(willMove || shiftedDownstreamNames.length > 0) && mode === "resize" && (
            <div
              className="p-3 rounded-[9px] text-[12px] flex items-start gap-2"
              style={{ backgroundColor: "var(--warning-soft)", color: "var(--warning)" }}
            >
              <WarningCircle size={16} className="shrink-0 mt-0.5" weight="fill" />
              <span>
                {shiftedDownstreamNames.length > 0
                  ? `Upsizing will automatically shift ${shiftedDownstreamNames.join(
                      ", "
                    )} right using an out-of-band WAL crash-recovery journal before growing ${
                      part.name
                    }.`
                  : "Changing the start offset shifts this partition using an out-of-band WAL crash-recovery journal and patches boot offset metadata."}
              </span>
            </div>
          )}

          <div
            className="flex justify-between items-center gap-2 pt-3 border-t"
            style={{ borderColor: "var(--border-subtle)" }}
          >
            <button
              type="button"
              onClick={() => setModal("showResizeModal", false)}
              className="mac-btn-secondary"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={submitDisabled}
              onClick={submit}
              className="mac-btn-primary"
            >
              Stage Operation
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
