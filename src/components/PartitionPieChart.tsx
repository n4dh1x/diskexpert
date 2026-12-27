import { Plus, Minus } from "@phosphor-icons/react";
import {
  FS_COLORS,
  formatBytes,
  isDiskProtected,
  isPartitionProtected,
  MIB,
  type DiskInfo,
  type FreeRegion,
} from "../types/disk";
import { useDiskStore } from "../store/useDiskStore";

function polarToCartesian(cx: number, cy: number, r: number, angleDeg: number) {
  const rad = ((angleDeg - 90) * Math.PI) / 180;
  return {
    x: cx + r * Math.cos(rad),
    y: cy + r * Math.sin(rad),
  };
}

function describeArc(cx: number, cy: number, r: number, startAngle: number, endAngle: number) {
  const span = endAngle - startAngle;
  if (span >= 359.99) {
    return [
      `M ${cx} ${cy - r}`,
      `A ${r} ${r} 0 1 1 ${cx} ${cy + r}`,
      `A ${r} ${r} 0 1 1 ${cx} ${cy - r}`,
      "Z",
    ].join(" ");
  }
  const start = polarToCartesian(cx, cy, r, endAngle);
  const end = polarToCartesian(cx, cy, r, startAngle);
  const large = span <= 180 ? "0" : "1";
  return `M ${cx} ${cy} L ${start.x} ${start.y} A ${r} ${r} 0 ${large} 0 ${end.x} ${end.y} Z`;
}

export function PartitionPieChart({ disk }: { disk: DiskInfo }) {
  const { selectedPartitionId, selectPartition, queueOperation, openCreateModal, setModal } =
    useDiskStore();
  const cx = 124;
  const cy = 124;
  const outerR = 112;

  const sorted = [...disk.partitions].sort((a, b) => a.start_lba - b.start_lba);
  const totalBytes = Math.max(disk.total_bytes, 1);

  const slices: {
    key: string;
    label: string;
    fsLabel: string;
    color: string;
    soft: string;
    startAngle: number;
    endAngle: number;
    usedEndAngle: number;
    sizeBytes: number;
    partId?: string;
    freeRegion?: FreeRegion;
    isFree: boolean;
  }[] = [];

  let cursorLba = disk.first_usable_lba;
  let angle = 0;

  for (const p of sorted) {
    if (p.start_lba > cursorLba) {
      const gap = (p.start_lba - cursorLba) * disk.sector_size;
      if (gap >= MIB) {
        const span = (gap / totalBytes) * 360;
        slices.push({
          key: `free-${cursorLba}`,
          label: "Free Space",
          fsLabel: "Unallocated",
          color: "#8E8E93",
          soft: "rgba(142,142,147,0.20)",
          startAngle: angle,
          endAngle: angle + span,
          usedEndAngle: angle,
          sizeBytes: gap,
          freeRegion: {
            id: `free-${cursorLba}`,
            start_lba: cursorLba,
            end_lba: p.start_lba - 1,
            size_bytes: gap,
          },
          isFree: true,
        });
        angle += span;
      }
    }
    const span = (p.size_bytes / totalBytes) * 360;
    const usedRatio =
      p.used_bytes !== null && p.size_bytes > 0 ? Math.min(1, p.used_bytes / p.size_bytes) : 0;
    const pal = FS_COLORS[p.filesystem] ?? FS_COLORS.unknown;
    slices.push({
      key: p.id,
      label: p.name,
      fsLabel: pal.label,
      color: pal.solid,
      soft: pal.soft,
      startAngle: angle,
      endAngle: angle + span,
      usedEndAngle: angle + span * usedRatio,
      sizeBytes: p.size_bytes,
      partId: p.id,
      isFree: false,
    });
    angle += span;
    cursorLba = Math.max(cursorLba, p.end_lba + 1);
  }

  if (angle < 359.5) {
    const rem = totalBytes * ((360 - angle) / 360);
    const tailRegion = disk.free_regions[disk.free_regions.length - 1];
    slices.push({
      key: "free-tail",
      label: "Free Space",
      fsLabel: "Unallocated",
      color: "#8E8E93",
      soft: "rgba(142,142,147,0.18)",
      startAngle: angle,
      endAngle: 360,
      usedEndAngle: angle,
      sizeBytes: rem,
      freeRegion: tailRegion,
      isFree: true,
    });
  }

  const selected = sorted.find((p) => p.id === selectedPartitionId);
  const diskProtected = isDiskProtected(disk);
  const selectedProtected = isPartitionProtected(disk, selected);
  const canAdd = !diskProtected && disk.free_regions.length > 0;
  const canRemove = !!selected && !selectedProtected;

  return (
    <div className="flex flex-col md:flex-row items-start gap-8 py-2">
      {/* Left: Classic Apple Disk Utility Pie + [ + | - ] stepper underneath */}
      <div className="flex flex-col items-start gap-3 shrink-0">
        <svg width={248} height={248} viewBox="0 0 248 248">
          <defs>
            <linearGradient id="diskexpert-pie-sheen" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#ffffff" stopOpacity="0.16" />
              <stop offset="100%" stopColor="#000000" stopOpacity="0.06" />
            </linearGradient>
          </defs>
          {slices.map((s) => {
            const isSel = s.partId && s.partId === selectedPartitionId;
            return (
              <g
                key={s.key}
                onClick={() =>
                  s.partId
                    ? selectPartition(s.partId)
                    : !diskProtected && s.freeRegion && openCreateModal(s.freeRegion)
                }
                className={s.partId || (!diskProtected && s.freeRegion) ? "cursor-pointer" : ""}
              >
                <path
                  d={describeArc(cx, cy, outerR, s.startAngle, s.endAngle)}
                  fill={s.soft}
                  stroke={isSel ? s.color : "var(--bg-window)"}
                  strokeWidth={isSel ? 3 : 2}
                />
                {!s.isFree && s.usedEndAngle > s.startAngle + 0.5 && (
                  <path
                    d={describeArc(cx, cy, outerR - 4, s.startAngle, s.usedEndAngle)}
                    fill={s.color}
                    opacity={0.78}
                  />
                )}
              </g>
            );
          })}
          <circle cx={cx} cy={cy} r={outerR} fill="url(#diskexpert-pie-sheen)" pointerEvents="none" />
          <circle
            cx={cx}
            cy={cy}
            r={outerR}
            fill="none"
            stroke="var(--border-strong)"
            strokeWidth={1}
            pointerEvents="none"
          />
        </svg>

        {/* Authentic macOS [ + | − ] segmented control below the pie */}
        <div className="flex items-center gap-3 w-full justify-between px-1">
          <div className="inline-flex rounded-[6px] border overflow-hidden" style={{ borderColor: "var(--border-strong)", backgroundColor: "var(--bg-group)" }}>
            <button
              type="button"
              disabled={!canAdd && (!selected || selectedProtected)}
              onClick={() => (canAdd ? openCreateModal() : setModal("showResizeModal", true))}
              className="w-7 h-6 flex items-center justify-center hover:bg-[var(--bg-hover)] disabled:opacity-35 border-r"
              style={{ borderColor: "var(--border-subtle)" }}
              title={canAdd ? "Add partition in free space" : "Split selected partition"}
            >
              <Plus size={13} weight="bold" />
            </button>
            <button
              type="button"
              disabled={!canRemove}
              onClick={() =>
                selected && queueOperation({ op: "delete", partition_id: selected.id })
              }
              className="w-7 h-6 flex items-center justify-center hover:bg-[var(--bg-hover)] disabled:opacity-35"
              title="Delete selected partition"
            >
              <Minus size={13} weight="bold" />
            </button>
          </div>
          <span className="text-[11px] tabular-nums" style={{ color: "var(--text-muted)" }}>
            {disk.partitions.length} partition{disk.partitions.length === 1 ? "" : "s"}
          </span>
        </div>
      </div>

      {/* Right: SwiftUI Inset-Grouped Partition Information Card */}
      <div className="flex-1 w-full flex flex-col gap-3 min-w-0">
        <div className="text-[11px] font-semibold uppercase tracking-wider px-1" style={{ color: "var(--text-muted)" }}>
          Partition Layout
        </div>
        <div className="mac-group divide-y" style={{ borderColor: "var(--border-subtle)" }}>
          {slices.map((s) => {
            const isSel = s.partId && s.partId === selectedPartitionId;
            return (
              <div
                key={s.key}
                onClick={() =>
                  s.partId
                    ? selectPartition(s.partId)
                    : !diskProtected && s.freeRegion && openCreateModal(s.freeRegion)
                }
                className="flex items-center justify-between px-3.5 py-2.5 transition-colors"
                style={{
                  backgroundColor: isSel ? "var(--accent-soft)" : "transparent",
                  borderColor: "var(--border-subtle)",
                  cursor: s.partId || (!diskProtected && s.freeRegion) ? "pointer" : "default",
                }}
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <span
                    className="w-3 h-3 rounded-[3px] shrink-0"
                    style={{ backgroundColor: s.color }}
                  />
                  <span className="text-[12.5px] font-medium truncate">{s.label}</span>
                  <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                    {s.fsLabel}
                  </span>
                </div>
                <div className="flex items-center gap-3 shrink-0">
                  {s.isFree && !diskProtected && (
                    <span className="text-[11px] font-medium" style={{ color: "var(--accent)" }}>
                      + Create
                    </span>
                  )}
                  <span className="text-[12px] font-mono-num font-medium">
                    {formatBytes(s.sizeBytes)}
                  </span>
                </div>
              </div>
            );
          })}
        </div>

        <div className="flex items-center gap-2 pt-1 flex-wrap">
          <button
            disabled={!canAdd}
            onClick={() => openCreateModal()}
            className="mac-btn-primary"
          >
            <Plus size={13} weight="bold" />
            New Partition
          </button>
          <button
            disabled={!selected || selectedProtected}
            onClick={() => setModal("showResizeModal", true)}
            className="mac-btn-secondary"
          >
            Upsize / Downsize
          </button>
        </div>
      </div>
    </div>
  );
}
