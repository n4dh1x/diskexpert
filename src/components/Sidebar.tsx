import { useState } from "react";
import {
  CaretDown,
  CaretRight,
  Disc,
  Flask,
  FolderOpen,
  HardDrive,
  HardDrives,
  Plus,
  ShieldCheck,
  Usb,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import {
  FS_COLORS,
  getDiskProtectionReason,
  getPartitionProtectionReason,
  isDiskProtected,
  isPartitionProtected,
  type DiskInfo,
  type PartitionInfo,
} from "../types/disk";

function PartitionChildRow({
  disk,
  part,
  selected,
  onSelect,
}: {
  disk: DiskInfo;
  part: PartitionInfo;
  selected: boolean;
  onSelect: () => void;
}) {
  const pal = FS_COLORS[part.filesystem] ?? FS_COLORS.unknown;
  const protectedPart = isPartitionProtected(disk, part);
  return (
    <button
      onClick={onSelect}
      className="w-full h-[27px] pl-9 pr-2.5 rounded-[6px] flex items-center gap-2 text-left transition-colors"
      style={{
        backgroundColor: selected ? "var(--accent)" : "transparent",
        color: selected ? "#ffffff" : "var(--text-primary)",
      }}
      title={
        protectedPart
          ? `${part.name} (${pal.label}) — Protected: ${getPartitionProtectionReason(disk, part)}`
          : `${part.name} (${pal.label}) on ${disk.name}`
      }
    >
      <span
        className="w-2.5 h-2.5 rounded-[3px] shrink-0"
        style={{ backgroundColor: selected ? "rgba(255,255,255,0.88)" : pal.solid }}
      />
      <span className="text-[12px] font-medium truncate flex-1">{part.name}</span>
      {protectedPart && (
        <ShieldCheck
          size={12}
          weight="fill"
          style={{ color: selected ? "rgba(255,255,255,0.85)" : "var(--warning)", flexShrink: 0 }}
        />
      )}
    </button>
  );
}

function DiskTreeItem({ disk }: { disk: DiskInfo }) {
  const { selectedDiskId, selectedPartitionId, selectDisk, selectPartition } = useDiskStore();
  const [expanded, setExpanded] = useState(true);

  const isDiskActive = disk.id === selectedDiskId;
  const isDiskHeaderSelected = isDiskActive && selectedPartitionId === null;

  const Icon =
    disk.lab_id !== null
      ? Flask
      : disk.kind === "virtualimage"
      ? Disc
      : disk.kind === "external"
      ? Usb
      : HardDrive;

  const handleSelectDisk = () => {
    selectDisk(disk.id);
    // Clicking the physical/parent disk row selects the disk overview (not a child partition)
    selectPartition(null);
  };

  const handleSelectChild = (partId: string) => {
    if (selectedDiskId !== disk.id) {
      selectDisk(disk.id);
    }
    selectPartition(partId);
  };

  return (
    <div className="flex flex-col gap-[1px]">
      <div
        className="w-full h-[29px] px-1.5 rounded-[6px] flex items-center gap-1 transition-colors"
        style={{
          backgroundColor: isDiskHeaderSelected ? "var(--accent)" : "transparent",
          color: isDiskHeaderSelected ? "#ffffff" : "var(--text-primary)",
        }}
      >
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            setExpanded((v) => !v);
          }}
          className="w-4 h-4 flex items-center justify-center rounded opacity-60 hover:opacity-100 shrink-0"
          style={{ color: isDiskHeaderSelected ? "#ffffff" : "var(--text-secondary)" }}
          aria-label={expanded ? "Collapse partitions" : "Expand partitions"}
        >
          {disk.partitions.length > 0 ? (
            expanded ? (
              <CaretDown size={10} weight="bold" />
            ) : (
              <CaretRight size={10} weight="bold" />
            )
          ) : (
            <span className="w-2.5" />
          )}
        </button>

        <button
          type="button"
          onClick={handleSelectDisk}
          className="flex-1 min-w-0 h-full flex items-center gap-2 text-left"
        >
          <Icon
            size={15}
            weight={isDiskHeaderSelected ? "fill" : "regular"}
            style={{
              color: isDiskHeaderSelected ? "#ffffff" : "var(--text-secondary)",
              flexShrink: 0,
            }}
          />
          <span className="truncate text-[12.5px] font-medium flex-1">{disk.name}</span>
          {isDiskProtected(disk) && (
            <span title={getDiskProtectionReason(disk)} className="shrink-0 flex items-center">
              <ShieldCheck
                size={12}
                weight="fill"
                style={{ color: isDiskHeaderSelected ? "rgba(255,255,255,0.88)" : "var(--warning)" }}
              />
            </span>
          )}
        </button>
      </div>

      {expanded &&
        disk.partitions.map((p) => (
          <PartitionChildRow
            key={p.id}
            disk={disk}
            part={p}
            selected={isDiskActive && selectedPartitionId === p.id}
            onSelect={() => handleSelectChild(p.id)}
          />
        ))}
    </div>
  );
}

function SidebarSection({ title, disks }: { title: string; disks: DiskInfo[] }) {
  if (disks.length === 0) return null;
  return (
    <section className="flex flex-col gap-0.5">
      <div
        className="px-2.5 pb-1 text-[10.5px] font-semibold tracking-wide"
        style={{ color: "var(--text-muted)" }}
      >
        {title}
      </div>
      {disks.map((d) => (
        <DiskTreeItem key={d.id} disk={d} />
      ))}
    </section>
  );
}

export function Sidebar() {
  const { disks, setModal, openImageDialog } = useDiskStore();

  const internal = disks.filter((d) => d.kind === "internal");
  const external = disks.filter((d) => d.kind === "external");
  const labDisks = disks.filter((d) => d.lab_id !== null);
  const mountedImages = disks.filter((d) => d.kind === "virtualimage" && d.lab_id === null);

  return (
    <aside
      className="w-[252px] shrink-0 h-full flex flex-col border-r select-none backdrop-blur-2xl"
      style={{
        backgroundColor: "var(--bg-sidebar)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Traffic-light safe-area bar matching macOS Disk Utility */}
      <div
        data-tauri-drag-region
        className="h-[52px] shrink-0 pl-[78px] pr-2.5 flex items-center justify-end gap-1"
      >
        <button
          onClick={openImageDialog}
          className="w-7 h-7 rounded-[6px] flex items-center justify-center transition-colors hover:bg-[var(--bg-hover)]"
          style={{ color: "var(--text-secondary)" }}
          title="Open Disk Image (.img)"
        >
          <FolderOpen size={15} />
        </button>
        <button
          onClick={() => setModal("showLabModal", true)}
          className="w-7 h-7 rounded-[6px] flex items-center justify-center transition-colors hover:bg-[var(--bg-hover)]"
          style={{ color: "var(--text-secondary)" }}
          title="New Virtual Disk Lab Image"
        >
          <Plus size={15} weight="bold" />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto px-2 pb-3 flex flex-col gap-4">
        <SidebarSection title="Internal" disks={internal} />
        <SidebarSection title="External" disks={external} />
        <SidebarSection title="Virtual Lab" disks={labDisks} />
        <SidebarSection title="Disk Images" disks={mountedImages} />

        {disks.length === 0 && (
          <div className="px-3 py-8 text-center flex flex-col items-center gap-2" style={{ color: "var(--text-muted)" }}>
            <HardDrives size={24} />
            <span className="text-[12px]">No drives detected</span>
          </div>
        )}
      </div>
    </aside>
  );
}
