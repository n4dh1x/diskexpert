import { Copy, FolderOpen, Info, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import { FS_COLORS, formatBytes, type DiskInfo } from "../types/disk";

function Row({ label, value, copyable }: { label: string; value: string; copyable?: boolean }) {
  return (
    <div
      className="px-3.5 py-2 flex items-center justify-between gap-4 border-b last:border-b-0 text-[12px]"
      style={{ borderColor: "var(--border-subtle)" }}
    >
      <span className="shrink-0" style={{ color: "var(--text-muted)" }}>
        {label}
      </span>
      <div className="flex items-center gap-1.5 min-w-0">
        <span className="font-mono-num truncate text-right">{value}</span>
        {copyable && (
          <button
            onClick={() => navigator.clipboard?.writeText(value)}
            className="p-0.5 rounded opacity-60 hover:opacity-100 shrink-0"
            title="Copy value"
          >
            <Copy size={12} />
          </button>
        )}
      </div>
    </div>
  );
}

export function DiskInfoModal({ disk }: { disk: DiskInfo }) {
  const { showInfoModal, setModal, selectedPartitionId, revealPath } = useDiskStore();
  if (!showInfoModal) return null;

  const part = disk.partitions.find((p) => p.id === selectedPartitionId);

  return (
    <div className="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px] flex items-center justify-center p-4">
      <div className="w-full max-w-lg mac-sheet overflow-hidden flex flex-col max-h-[82vh]">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div className="flex items-center gap-2">
            <Info size={18} weight="fill" style={{ color: "var(--accent)" }} />
            <h2 className="text-[15px] font-semibold m-0">Inspector — {part ? part.name : disk.name}</h2>
          </div>
          <button onClick={() => setModal("showInfoModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 overflow-y-auto flex flex-col gap-4">
          <section className="flex flex-col gap-1.5">
            <h3 className="text-[11px] font-semibold uppercase tracking-wider m-0 px-1" style={{ color: "var(--text-muted)" }}>
              Disk Details
            </h3>
            <div className="rounded-xl border overflow-hidden" style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-subtle)" }}>
              <Row label="Device" value={disk.device_path} copyable />
              <Row label="Scheme" value={disk.scheme.toUpperCase()} />
              <Row label="Capacity" value={`${formatBytes(disk.total_bytes)} (${disk.total_sectors.toLocaleString()} LBAs)`} />
              <Row label="Sector Size" value={`${disk.sector_size} bytes`} />
              <Row label="Usable LBAs" value={`${disk.first_usable_lba.toLocaleString()} – ${disk.last_usable_lba.toLocaleString()}`} />
              {disk.disk_guid && <Row label="Disk GUID" value={disk.disk_guid} copyable />}
              <Row label="Boot Protected" value={disk.is_boot_disk ? "Yes" : "No"} />
            </div>
          </section>

          {part && (
            <section className="flex flex-col gap-1.5">
              <h3 className="text-[11px] font-semibold uppercase tracking-wider m-0 px-1" style={{ color: "var(--text-muted)" }}>
                Selected Partition
              </h3>
              <div className="rounded-xl border overflow-hidden" style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-subtle)" }}>
                <Row label="Name" value={part.name} />
                <Row label="Filesystem" value={FS_COLORS[part.filesystem]?.label ?? part.filesystem} />
                <Row label="Size" value={formatBytes(part.size_bytes)} />
                {part.used_bytes !== null && <Row label="Used" value={formatBytes(part.used_bytes)} />}
                <Row label="UUID" value={part.uuid} copyable />
                {part.type_guid && <Row label="Type GUID" value={part.type_guid} copyable />}
                <Row label="Start / End LBA" value={`${part.start_lba.toLocaleString()} .. ${part.end_lba.toLocaleString()}`} />
                {part.device_node && <Row label="Device Node" value={part.device_node} copyable />}
                {part.mount_point && <Row label="Mount Point" value={part.mount_point} copyable />}
                <Row
                  label="Capabilities"
                  value={[
                    part.can_shrink && "Shrink",
                    part.can_grow && "Grow",
                    part.can_move && "Move",
                  ]
                    .filter(Boolean)
                    .join(" · ") || "Inspect only"}
                />
              </div>

              {part.mount_point && (
                <button
                  onClick={() => revealPath(part.mount_point!)}
                  className="self-start px-3 py-1.5 rounded-lg border text-[12px] font-medium flex items-center gap-1.5"
                  style={{ borderColor: "var(--border-strong)" }}
                >
                  <FolderOpen size={14} />
                  Reveal in Finder
                </button>
              )}
            </section>
          )}
        </div>

        <div className="px-5 py-3 border-t flex justify-end" style={{ borderColor: "var(--border-subtle)" }}>
          <button
            onClick={() => setModal("showInfoModal", false)}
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
