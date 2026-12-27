import { useEffect } from "react";
import { CheckCircle, Flask, X } from "@phosphor-icons/react";
import { useDiskStore } from "./store/useDiskStore";
import { isDiskProtected } from "./types/disk";
import { Sidebar } from "./components/Sidebar";
import { TopToolbar } from "./components/TopToolbar";
import { DiskOverview } from "./components/DiskOverview";
import { RecoveryBanner } from "./components/RecoveryBanner";
import { CreatePartitionModal } from "./components/CreatePartitionModal";
import { ResizeMoveModal } from "./components/ResizeMoveModal";
import { FormatCreateModal } from "./components/FormatCreateModal";
import { EraseDiskModal } from "./components/EraseDiskModal";
import { FirstAidModal } from "./components/FirstAidModal";
import { RenameModal } from "./components/RenameModal";
import { DiskInfoModal } from "./components/DiskInfoModal";
import { BackupRestoreModal } from "./components/BackupRestoreModal";
import { ApfsVolumesModal } from "./components/ApfsVolumesModal";
import { PendingOpsDrawer } from "./components/PendingOpsDrawer";
import { ExecutionProgressModal } from "./components/ExecutionProgressModal";
import { VirtualDiskLabModal } from "./components/VirtualDiskLabModal";
import { CapabilityMatrixModal } from "./components/CapabilityMatrixModal";

export default function App() {
  const {
    disks,
    selectedDiskId,
    refreshAll,
    error,
    clearError,
    toast,
    clearToast,
    simulated,
    showCreateModal,
    showResizeModal,
    showFormatModal,
    showEraseDiskModal,
    showRenameModal,
    showApfsVolumesModal,
    setModal,
    openCreateModal,
    closeAllModals,
  } = useDiskStore();

  useEffect(() => {
    refreshAll();
  }, []);

  // macOS HIG global keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (e.key === "Escape") {
        if (!useDiskStore.getState().executing) {
          closeAllModals();
        }
        return;
      }
      if (!mod) return;
      const k = e.key.toLowerCase();
      if (k === "z" && !e.shiftKey) {
        const tag = (e.target as HTMLElement | null)?.tagName;
        const isEditable =
          tag === "INPUT" ||
          tag === "TEXTAREA" ||
          tag === "SELECT" ||
          Boolean((e.target as HTMLElement | null)?.isContentEditable);
        if (!isEditable && useDiskStore.getState().stagedOps.length > 0) {
          e.preventDefault();
          void useDiskStore.getState().undoOperation();
        }
      } else if (k === "r") {
        e.preventDefault();
        refreshAll();
      } else if (k === "n" && !e.shiftKey) {
        e.preventDefault();
        const st = useDiskStore.getState();
        const cur = st.simulated?.disk ?? st.disks.find((d) => d.id === st.selectedDiskId);
        if (cur && !isDiskProtected(cur)) {
          openCreateModal();
        }
      } else if (k === "e" && e.shiftKey) {
        e.preventDefault();
        const st = useDiskStore.getState();
        const cur = st.simulated?.disk ?? st.disks.find((d) => d.id === st.selectedDiskId);
        if (cur && !isDiskProtected(cur)) {
          setModal("showEraseDiskModal", true);
        }
      } else if (k === "f" && e.shiftKey) {
        e.preventDefault();
        setModal("showFirstAidModal", true);
      } else if (k === "i" && !e.shiftKey) {
        e.preventDefault();
        setModal("showInfoModal", true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(clearToast, 3600);
    return () => clearTimeout(t);
  }, [toast]);

  const selectedDisk = disks.find((d) => d.id === selectedDiskId) ?? null;
  const activeDisk = simulated?.disk ?? selectedDisk;

  return (
    <div className="h-full w-full flex overflow-hidden">
      <Sidebar />

      <div
        className="flex-1 min-w-0 flex flex-col h-full overflow-hidden"
        style={{ backgroundColor: "var(--bg-window)" }}
      >
        <TopToolbar />
        <RecoveryBanner />

        {error && (
          <div
            className="px-5 py-2 border-b text-[12px] flex items-center justify-between gap-3"
            style={{ backgroundColor: "var(--danger-soft)", borderColor: "var(--danger)", color: "var(--danger)" }}
          >
            <span className="truncate font-mono-num">{error}</span>
            <button onClick={clearError} className="shrink-0 p-0.5">
              <X size={14} />
            </button>
          </div>
        )}

        {toast && (
          <div
            className="px-5 py-2 border-b text-[12px] flex items-center justify-between gap-3"
            style={{ backgroundColor: "var(--success-soft)", borderColor: "var(--success)", color: "var(--success)" }}
          >
            <span className="flex items-center gap-1.5 font-medium">
              <CheckCircle size={14} weight="fill" /> {toast}
            </span>
            <button onClick={clearToast} className="shrink-0 p-0.5">
              <X size={14} />
            </button>
          </div>
        )}

        <main className="flex-1 overflow-y-auto">
          {selectedDisk ? (
            <DiskOverview disk={selectedDisk} />
          ) : (
            <div className="h-full flex flex-col items-center justify-center gap-4 p-8 text-center">
              <Flask size={42} weight="duotone" style={{ color: "var(--accent)" }} />
              <div className="flex flex-col gap-1 max-w-md">
                <h2 className="text-[18px] font-semibold m-0">Welcome to DiskExpert</h2>
                <p className="text-[13px] m-0" style={{ color: "var(--text-secondary)" }}>
                  Select a drive from the sidebar or spin up a real multi-filesystem GPT virtual disk in the Virtual Disk Lab to test seamless shrinking, growing, and moving.
                </p>
              </div>
              <button
                onClick={() => setModal("showLabModal", true)}
                className="px-4 py-2.5 rounded-xl text-[13px] font-semibold text-white"
                style={{ backgroundColor: "var(--accent)" }}
              >
                Create Virtual Test Disk
              </button>
            </div>
          )}
        </main>
      </div>

      {showCreateModal && activeDisk && <CreatePartitionModal disk={activeDisk} />}
      {showResizeModal && activeDisk && <ResizeMoveModal disk={activeDisk} />}
      {showFormatModal && activeDisk && <FormatCreateModal disk={activeDisk} />}
      {showEraseDiskModal && activeDisk && <EraseDiskModal disk={activeDisk} />}
      {activeDisk && <FirstAidModal disk={activeDisk} />}
      {showRenameModal && activeDisk && <RenameModal disk={activeDisk} />}
      {showApfsVolumesModal && activeDisk && <ApfsVolumesModal disk={activeDisk} />}
      {activeDisk && <DiskInfoModal disk={activeDisk} />}
      {activeDisk && <BackupRestoreModal disk={activeDisk} />}
      <PendingOpsDrawer />
      <ExecutionProgressModal />
      <VirtualDiskLabModal />
      <CapabilityMatrixModal />
    </div>
  );
}
