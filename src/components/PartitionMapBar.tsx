import { useRef, useState } from "react";
import { Lock } from "@phosphor-icons/react";
import {
  FS_COLORS,
  formatBytes,
  getPartitionProtectionReason,
  isDiskProtected,
  isPartitionProtected,
  MIB,
  type DiskInfo,
  type PartitionInfo,
} from "../types/disk";
import { useDiskStore } from "../store/useDiskStore";

interface Segment {
  kind: "partition" | "free";
  id: string;
  startLba: number;
  endLba: number;
  sizeBytes: number;
  partition?: PartitionInfo;
}

export function PartitionMapBar({ disk }: { disk: DiskInfo }) {
  const { selectedPartitionId, selectPartition, queueOperation, openCreateModal } = useDiskStore();
  const trackRef = useRef<HTMLDivElement>(null);
  const [dragInfo, setDragInfo] = useState<{
    label: string;
  } | null>(null);

  const ss = disk.sector_size;
  const totalSectors = Math.max(disk.total_sectors, 1);
  const diskProtected = isDiskProtected(disk);

  const segments: Segment[] = [];
  const sorted = [...disk.partitions].sort((a, b) => a.start_lba - b.start_lba);
  let cursor = disk.first_usable_lba;

  for (const p of sorted) {
    if (p.start_lba > cursor) {
      const gapBytes = (p.start_lba - cursor) * ss;
      if (gapBytes >= MIB) {
        segments.push({
          kind: "free",
          id: `free-${cursor}`,
          startLba: cursor,
          endLba: p.start_lba - 1,
          sizeBytes: gapBytes,
        });
      }
    }
    segments.push({
      kind: "partition",
      id: p.id,
      startLba: p.start_lba,
      endLba: p.end_lba,
      sizeBytes: p.size_bytes,
      partition: p,
    });
    cursor = Math.max(cursor, p.end_lba + 1);
  }
  if (cursor <= disk.last_usable_lba) {
    const gapBytes = (disk.last_usable_lba - cursor + 1) * ss;
    if (gapBytes >= MIB) {
      segments.push({
        kind: "free",
        id: `free-${cursor}`,
        startLba: cursor,
        endLba: disk.last_usable_lba,
        sizeBytes: gapBytes,
      });
    }
  }

  const alignMibLba = (lba: number) => {
    const unit = Math.max(1, Math.floor(MIB / ss));
    return Math.round(lba / unit) * unit;
  };

  const clientXToLba = (clientX: number) => {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return disk.first_usable_lba;
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    return alignMibLba(ratio * totalSectors);
  };

  const startDividerDrag = (e: React.PointerEvent, left: PartitionInfo, right: PartitionInfo) => {
    e.stopPropagation();
    e.preventDefault();
    const minLeftLba =
      left.start_lba +
      Math.ceil((left.min_size_bytes ?? Math.max(left.used_bytes ?? 0, 16 * MIB)) / ss);
    const maxRightStart =
      right.end_lba -
      Math.ceil((right.min_size_bytes ?? Math.max(right.used_bytes ?? 0, 16 * MIB)) / ss);

    const onMove = (ev: PointerEvent) => {
      const raw = clientXToLba(ev.clientX);
      const clamped = Math.max(minLeftLba, Math.min(maxRightStart, raw));
      setDragInfo({
        label: `Divider → ${formatBytes((clamped - left.start_lba) * ss)} / ${formatBytes(
          (right.end_lba - clamped + 1) * ss
        )}`,
      });
    };

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      const raw = clientXToLba(ev.clientX);
      const clamped = Math.max(minLeftLba, Math.min(maxRightStart, raw));
      setDragInfo(null);
      if (Math.abs(clamped - right.start_lba) * ss >= MIB) {
        queueOperation({
          op: "drag_divider",
          left_partition_id: left.id,
          right_partition_id: right.id,
          new_divider_lba: clamped,
        });
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const startRightEdgeDrag = (e: React.PointerEvent, p: PartitionInfo, maxEndLba: number) => {
    e.stopPropagation();
    e.preventDefault();
    const minSize = Math.max(p.min_size_bytes ?? 0, p.used_bytes ?? 0, 16 * MIB);

    const onMove = (ev: PointerEvent) => {
      const rawEnd = clientXToLba(ev.clientX);
      const newSize = Math.max(
        minSize,
        Math.min((maxEndLba - p.start_lba + 1) * ss, (rawEnd - p.start_lba) * ss)
      );
      const delta = newSize - p.size_bytes;
      const deltaStr =
        delta > 0 ? ` (+${formatBytes(delta)})` : delta < 0 ? ` (-${formatBytes(-delta)})` : "";
      setDragInfo({
        label: `${p.name} → ${formatBytes(newSize)}${deltaStr}`,
      });
    };

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      const rawEnd = clientXToLba(ev.clientX);
      const newSize = Math.max(
        minSize,
        Math.min((maxEndLba - p.start_lba + 1) * ss, (rawEnd - p.start_lba) * ss)
      );
      setDragInfo(null);
      if (Math.abs(newSize - p.size_bytes) >= MIB) {
        queueOperation({
          op: "resize",
          partition_id: p.id,
          new_size_bytes: Math.round(newSize / MIB) * MIB,
        });
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const startLeftEdgeDrag = (e: React.PointerEvent, p: PartitionInfo, minStartLba: number) => {
    e.stopPropagation();
    e.preventDefault();
    const minSize = Math.max(p.min_size_bytes ?? 0, p.used_bytes ?? 0, 16 * MIB);
    const maxStartLba = Math.max(
      minStartLba,
      p.end_lba - Math.ceil(minSize / ss) + 1
    );

    const onMove = (ev: PointerEvent) => {
      const rawStart = clientXToLba(ev.clientX);
      const clampedStart = Math.max(minStartLba, Math.min(maxStartLba, rawStart));
      const newSize = (p.end_lba - clampedStart + 1) * ss;
      const delta = newSize - p.size_bytes;
      const deltaStr =
        delta > 0 ? ` (+${formatBytes(delta)})` : delta < 0 ? ` (-${formatBytes(-delta)})` : "";
      setDragInfo({
        label: `${p.name} → ${formatBytes(newSize)}${deltaStr}`,
      });
    };

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      const rawStart = clientXToLba(ev.clientX);
      const clampedStart = Math.max(minStartLba, Math.min(maxStartLba, rawStart));
      const newSize = Math.round(((p.end_lba - clampedStart + 1) * ss) / MIB) * MIB;
      setDragInfo(null);
      if (Math.abs(clampedStart - p.start_lba) * ss >= MIB) {
        queueOperation({
          op: "resize_and_move",
          partition_id: p.id,
          new_start_lba: clampedStart,
          new_size_bytes: Math.max(minSize, newSize),
        });
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <div className="flex flex-col gap-2">
      {dragInfo && (
        <div className="flex justify-end">
          <span
            className="px-2 py-0.5 rounded-md text-[11px] font-mono-num font-semibold text-white"
            style={{ backgroundColor: "var(--accent)" }}
          >
            {dragInfo.label}
          </span>
        </div>
      )}

      {/* Apple Disk Utility smooth rounded segmented storage bar */}
      <div
        ref={trackRef}
        className="relative h-[42px] w-full rounded-[9px] overflow-hidden flex border select-none"
        style={{
          backgroundColor: "var(--bg-group)",
          borderColor: "var(--border-strong)",
          boxShadow: "inset 0 1px 2px rgba(0,0,0,0.08)",
        }}
      >
        {segments.map((seg, i) => {
          const pct = Math.max(2, (seg.sizeBytes / Math.max(disk.total_bytes, 1)) * 100);
          const isLast = i === segments.length - 1;

          if (seg.kind === "free") {
            return (
              <button
                type="button"
                key={seg.id}
                disabled={diskProtected}
                onClick={() =>
                  !diskProtected &&
                  openCreateModal({
                    id: seg.id,
                    start_lba: seg.startLba,
                    end_lba: seg.endLba,
                    size_bytes: seg.sizeBytes,
                  })
                }
                style={{
                  width: `${pct}%`,
                  borderRight: isLast ? "none" : "1.5px solid var(--bg-window)",
                }}
                className={`h-full unallocated-hatch flex items-center justify-center px-2 min-w-[44px] transition-opacity ${
                  diskProtected ? "opacity-75 cursor-default" : "hover:brightness-95 dark:hover:brightness-110 group"
                }`}
                title={
                  diskProtected
                    ? "Protected disk — cannot create partitions"
                    : `Click to create a partition in ${formatBytes(seg.sizeBytes)} free space`
                }
              >
                <span
                  className="text-[11px] font-medium truncate group-hover:hidden tabular-nums"
                  style={{ color: "var(--text-muted)" }}
                >
                  Free · {formatBytes(seg.sizeBytes)}
                </span>
                <span
                  className="text-[11px] font-semibold truncate hidden group-hover:inline"
                  style={{ color: "var(--accent)" }}
                >
                  + New Partition ({formatBytes(seg.sizeBytes)})
                </span>
              </button>
            );
          }

          const p = seg.partition!;
          const partProtected = isPartitionProtected(disk, p);
          const palette = FS_COLORS[p.filesystem] ?? FS_COLORS.unknown;
          const isSelected = p.id === selectedPartitionId;
          const usedPct =
            p.used_bytes !== null && p.size_bytes > 0
              ? Math.min(100, (p.used_bytes / p.size_bytes) * 100)
              : 0;

          const prevSeg = i > 0 ? segments[i - 1] : null;
          const nextSeg = segments[i + 1];
          const adjacentRightPart = nextSeg?.kind === "partition" ? nextSeg.partition! : null;
          const maxRightEdge = nextSeg?.kind === "free" ? nextSeg.endLba : p.end_lba;
          const minLeftEdge =
            prevSeg?.kind === "free"
              ? Math.max(disk.first_usable_lba, alignMibLba(prevSeg.startLba))
              : p.start_lba;

          return (
            <div
              key={p.id}
              onClick={() => selectPartition(p.id)}
              style={{
                width: `${pct}%`,
                backgroundColor: palette.soft,
                borderRight: isLast ? "none" : "1.5px solid var(--bg-window)",
                boxShadow: isSelected ? `inset 0 0 0 2px ${palette.solid}` : "none",
              }}
              className="relative h-full flex items-center px-2.5 min-w-[48px] cursor-pointer group transition-colors"
              title={`${p.name} (${palette.label}) · ${formatBytes(p.size_bytes)}`}
            >
              {/* Proportional used-space fill */}
              {usedPct > 0 && (
                <div
                  className="absolute inset-y-0 left-0 pointer-events-none"
                  style={{ width: `${usedPct}%`, backgroundColor: palette.solid, opacity: 0.72 }}
                />
              )}

              {/* Subtle Apple top glass sheen */}
              <div
                className="absolute inset-x-0 top-0 h-1/2 pointer-events-none"
                style={{
                  background: "linear-gradient(180deg, rgba(255,255,255,0.18) 0%, rgba(255,255,255,0) 100%)",
                }}
              />

              <div className="relative z-10 flex items-center gap-1.5 min-w-0">
                <span className="text-[11px] font-semibold truncate">{p.name}</span>
                {partProtected && (
                  <span title={getPartitionProtectionReason(disk, p)} className="shrink-0 flex items-center">
                    <Lock size={11} weight="fill" style={{ color: "var(--warning)" }} />
                  </span>
                )}
              </div>

              {/* Left-edge upsize handle into preceding free space */}
              {prevSeg?.kind === "free" &&
                !diskProtected &&
                !partProtected &&
                p.can_move && (
                  <div
                    onPointerDown={(e) => startLeftEdgeDrag(e, p, minLeftEdge)}
                    title={`Drag left to upsize ${p.name} into preceding free space`}
                    className="absolute left-0.5 inset-y-1.5 w-[6px] rounded-full z-20 cursor-col-resize opacity-65 group-hover:opacity-100 transition-opacity"
                    style={{ backgroundColor: "var(--accent)" }}
                  />
                )}

              {/* Shared divider drag handle */}
              {adjacentRightPart &&
                !diskProtected &&
                !partProtected &&
                !isPartitionProtected(disk, adjacentRightPart) &&
                adjacentRightPart.can_move && (
                  <div
                    onPointerDown={(e) => startDividerDrag(e, p, adjacentRightPart)}
                    title={`Drag boundary between ${p.name} and ${adjacentRightPart.name}`}
                    className="absolute right-[-5px] inset-y-1 w-[9px] rounded-full z-20 cursor-col-resize opacity-65 group-hover:opacity-100 hover:opacity-100 transition-opacity flex items-center justify-center"
                    style={{
                      backgroundColor: "var(--bg-surface)",
                      border: "1.5px solid var(--accent)",
                      boxShadow: "0 1px 4px rgba(0,0,0,0.25)",
                    }}
                  >
                    <div className="w-[1.5px] h-4 rounded-full" style={{ backgroundColor: "var(--accent)" }} />
                  </div>
                )}

              {/* Right-edge resize handle into trailing free space */}
              {!adjacentRightPart &&
                !diskProtected &&
                !partProtected &&
                (p.can_shrink || p.can_grow) && (
                  <div
                    onPointerDown={(e) => startRightEdgeDrag(e, p, maxRightEdge)}
                    title={`Drag to upsize or downsize ${p.name}`}
                    className="absolute right-0.5 inset-y-1.5 w-[7px] rounded-full z-20 cursor-col-resize opacity-65 group-hover:opacity-100 transition-opacity"
                    style={{ backgroundColor: "var(--accent)" }}
                  />
                )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
