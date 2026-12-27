import {
  ArrowsClockwise,
  Eject,
  Eraser,
  FirstAidKit,
  HardDrive,
  Info,
  ListChecks,
  Moon,
  Sun,
  Wrench,
} from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import { isDiskProtected, isPartitionProtected } from "../types/disk";

export function TopToolbar() {
  const {
    theme,
    toggleTheme,
    refreshAll,
    loading,
    stagedOps,
    selectedPartitionId,
    selectedDiskId,
    disks,
    simulated,
    mountSelected,
    unmountSelected,
    ejectSelected,
    setModal,
  } = useDiskStore();

  const activeDisk = simulated?.disk ?? disks.find((d) => d.id === selectedDiskId) ?? null;
  const selectedPart =
    activeDisk && selectedPartitionId
      ? activeDisk.partitions.find((p) => p.id === selectedPartitionId) ?? null
      : null;

  const diskProtected = isDiskProtected(activeDisk);
  const partProtected = isPartitionProtected(activeDisk, selectedPart);
  const canEraseDisk = !!activeDisk && !diskProtected;
  const isMounted = !!selectedPart?.mount_point;
  const canEject =
    !!activeDisk && !diskProtected && (activeDisk.kind === "external" || activeDisk.is_mounted);

  const breadcrumb = selectedPart && activeDisk
    ? `${activeDisk.name} › ${selectedPart.name}`
    : activeDisk?.name ?? "DiskExpert";

  return (
    <header
      data-tauri-drag-region
      className="h-[52px] shrink-0 px-4 flex items-center justify-between gap-3 border-b select-none backdrop-blur-xl"
      style={{
        backgroundColor: "var(--bg-toolbar)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Left: Single clean breadcrumb without duplicating DiskOverview stats */}
      <div className="min-w-0 flex items-center pointer-events-none">
        <span className="text-[13px] font-semibold tracking-tight truncate leading-tight">
          {breadcrumb}
        </span>
      </div>

      {/* Right: Authentic borderless Disk Utility icon-above-label toolbar */}
      <div className="flex items-center gap-0.5 shrink-0">
        <button
          disabled={!activeDisk}
          onClick={() => setModal("showFirstAidModal", true)}
          className="mac-toolbar-btn"
          title="First Aid (⌘⇧F)"
        >
          <FirstAidKit size={17} />
          <span>First Aid</span>
        </button>

        <button
          disabled={!canEraseDisk}
          onClick={() => setModal("showEraseDiskModal", true)}
          className="mac-toolbar-btn"
          title="Erase entire disk (⌘⇧E)"
        >
          <Eraser size={17} />
          <span>Erase Disk</span>
        </button>

        {selectedPart ? (
          <button
            disabled={isMounted && partProtected}
            onClick={() =>
              isMounted ? unmountSelected(selectedPart.id) : mountSelected(selectedPart.id)
            }
            className="mac-toolbar-btn"
            title={isMounted ? "Unmount volume" : "Mount volume"}
          >
            {isMounted ? <Eject size={17} /> : <HardDrive size={17} />}
            <span>{isMounted ? "Unmount" : "Mount"}</span>
          </button>
        ) : (
          <button
            disabled={!canEject || loading}
            onClick={ejectSelected}
            className="mac-toolbar-btn"
            title="Eject disk"
          >
            <Eject size={17} />
            <span>Eject</span>
          </button>
        )}

        <button
          disabled={!activeDisk}
          onClick={() => setModal("showInfoModal", true)}
          className="mac-toolbar-btn"
          title="Info Inspector (⌘I)"
        >
          <Info size={17} />
          <span>Info</span>
        </button>

        <div
          className="w-[1px] h-6 mx-1.5 shrink-0"
          style={{ backgroundColor: "var(--border-subtle)" }}
        />

        <button
          onClick={() => setModal("showQueueDrawer", true)}
          className="mac-toolbar-btn relative"
          style={{ color: stagedOps.length > 0 ? "var(--accent)" : "var(--text-primary)" }}
          title="Pending operations queue"
        >
          <div className="relative flex items-center justify-center">
            <ListChecks size={17} weight={stagedOps.length > 0 ? "bold" : "regular"} />
            {stagedOps.length > 0 && (
              <span
                className="absolute -top-1.5 -right-2.5 min-w-[15px] h-[15px] px-1 rounded-full text-[9px] font-bold flex items-center justify-center text-white tabular-nums"
                style={{ backgroundColor: "var(--accent)" }}
              >
                {stagedOps.length}
              </span>
            )}
          </div>
          <span>Queue</span>
        </button>

        <button
          onClick={() => setModal("showCapsModal", true)}
          className="w-7 h-7 rounded-[6px] flex items-center justify-center hover:bg-[var(--bg-hover)]"
          style={{ color: "var(--text-secondary)" }}
          title="Filesystem engines & tools"
        >
          <Wrench size={15} />
        </button>

        <button
          onClick={() => void refreshAll()}
          disabled={loading}
          className="w-7 h-7 rounded-[6px] flex items-center justify-center hover:bg-[var(--bg-hover)] disabled:opacity-45"
          style={{ color: "var(--text-secondary)" }}
          title="Refresh disks (⌘R)"
        >
          <ArrowsClockwise size={15} className={loading ? "animate-spin" : ""} />
        </button>

        <button
          onClick={toggleTheme}
          className="w-7 h-7 rounded-[6px] flex items-center justify-center hover:bg-[var(--bg-hover)]"
          style={{ color: "var(--text-secondary)" }}
          title="Toggle light / dark appearance"
        >
          {theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}
        </button>
      </div>
    </header>
  );
}
