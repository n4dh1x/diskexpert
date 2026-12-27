import { create } from "zustand";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api } from "../lib/tauri";
import type {
  ApfsContainerInfo,
  CapabilityReport,
  DiskInfo,
  ExecutionSummary,
  FirstAidReport,
  FreeRegion,
  ImageTransferReport,
  IntegrityReport,
  LabDiskSummary,
  LabPreset,
  MoveJournal,
  ProgressEvent,
  ResizeLimits,
  SimulatedDiskLayout,
  StagedOperation,
} from "../types/disk";

export type VizMode = "bar" | "pie";
export type ThemeMode = "light" | "dark";

interface DiskStore {
  disks: DiskInfo[];
  externalImages: DiskInfo[];
  labs: LabDiskSummary[];
  selectedDiskId: string | null;
  selectedPartitionId: string | null;
  stagedOps: StagedOperation[];
  simulated: SimulatedDiskLayout | null;
  capabilities: CapabilityReport | null;
  journals: MoveJournal[];
  resizeLimits: ResizeLimits | null;
  integrityReports: Record<string, IntegrityReport>;
  firstAidReport: FirstAidReport | null;
  transferReport: ImageTransferReport | null;
  toast: string | null;
  vizMode: VizMode;
  theme: ThemeMode;
  loading: boolean;
  error: string | null;
  executing: boolean;
  progress: ProgressEvent | null;
  logs: string[];
  lastSummary: ExecutionSummary | null;

  // Modals
  showCreateModal: boolean;
  selectedFreeRegion: FreeRegion | null;
  showResizeModal: boolean;
  showFormatModal: boolean;
  showEraseDiskModal: boolean;
  showFirstAidModal: boolean;
  showRenameModal: boolean;
  showInfoModal: boolean;
  showBackupModal: boolean;
  showLabModal: boolean;
  showCapsModal: boolean;
  showQueueDrawer: boolean;
  showExecModal: boolean;
  showApfsVolumesModal: boolean;
  apfsContainer: ApfsContainerInfo | null;
  apfsLoading: boolean;

  setVizMode: (m: VizMode) => void;
  toggleTheme: () => void;
  openCreateModal: (region?: FreeRegion | null) => void;
  closeAllModals: () => void;
  setModal: (
    key:
      | "showCreateModal"
      | "showResizeModal"
      | "showFormatModal"
      | "showEraseDiskModal"
      | "showFirstAidModal"
      | "showRenameModal"
      | "showInfoModal"
      | "showBackupModal"
      | "showLabModal"
      | "showCapsModal"
      | "showQueueDrawer"
      | "showExecModal"
      | "showApfsVolumesModal",
    open: boolean
  ) => void;
  clearError: () => void;
  clearToast: () => void;

  refreshAll: (opts?: { preserveError?: boolean }) => Promise<void>;
  selectDisk: (diskId: string) => void;
  selectPartition: (partId: string | null) => Promise<void>;
  fetchResizeLimits: (partId?: string) => Promise<void>;
  queueOperation: (op: StagedOperation) => Promise<void>;
  undoOperation: () => Promise<void>;
  clearOperations: () => void;
  runPlan: (dryRun: boolean) => Promise<void>;
  createLab: (preset: LabPreset, name: string, sizeMib: number) => Promise<void>;
  deleteLab: (labId: string) => Promise<void>;
  verifyLab: (labId: string) => Promise<IntegrityReport | null>;
  resumeJournal: (journalId: string, targetPath: string) => Promise<void>;
  openImageDialog: () => Promise<void>;
  runFirstAid: (partitionId: string | null, repair: boolean) => Promise<void>;
  mountSelected: (partitionId?: string) => Promise<void>;
  unmountSelected: (partitionId?: string) => Promise<void>;
  ejectSelected: () => Promise<void>;
  revealPath: (path: string) => Promise<void>;
  backupSelectedPartition: () => Promise<void>;
  restoreSelectedPartition: () => Promise<void>;
  openApfsVolumesModal: (partitionId?: string) => Promise<void>;
  addApfsVolume: (
    name: string,
    caseSensitive: boolean,
    reserveMib: number | null,
    quotaMib: number | null
  ) => Promise<void>;
  deleteApfsVolume: (volumeDeviceId: string) => Promise<void>;
}

const initialTheme: ThemeMode =
  typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";

export const useDiskStore = create<DiskStore>((set, get) => ({
  disks: [],
  externalImages: [],
  labs: [],
  selectedDiskId: null,
  selectedPartitionId: null,
  stagedOps: [],
  simulated: null,
  capabilities: null,
  journals: [],
  resizeLimits: null,
  integrityReports: {},
  firstAidReport: null,
  transferReport: null,
  toast: null,
  vizMode: "bar",
  theme: initialTheme,
  loading: false,
  error: null,
  executing: false,
  progress: null,
  logs: [],
  lastSummary: null,
  showCreateModal: false,
  selectedFreeRegion: null,
  showResizeModal: false,
  showFormatModal: false,
  showEraseDiskModal: false,
  showFirstAidModal: false,
  showRenameModal: false,
  showInfoModal: false,
  showBackupModal: false,
  showLabModal: false,
  showCapsModal: false,
  showQueueDrawer: false,
  showExecModal: false,
  showApfsVolumesModal: false,
  apfsContainer: null,
  apfsLoading: false,

  setVizMode: (vizMode) => set({ vizMode }),
  toggleTheme: () => {
    const next = get().theme === "light" ? "dark" : "light";
    document.documentElement.setAttribute("data-theme", next);
    set({ theme: next });
  },
  openCreateModal: (region) => {
    const disk = get().simulated?.disk ?? get().disks.find((d) => d.id === get().selectedDiskId);
    const fallback =
      region ??
      (disk?.free_regions.length
        ? [...disk.free_regions].sort((a, b) => b.size_bytes - a.size_bytes)[0]
        : null);
    set({ selectedFreeRegion: fallback, showCreateModal: true });
  },
  closeAllModals: () =>
    set({
      showCreateModal: false,
      showResizeModal: false,
      showFormatModal: false,
      showEraseDiskModal: false,
      showFirstAidModal: false,
      showRenameModal: false,
      showInfoModal: false,
      showBackupModal: false,
      showLabModal: false,
      showCapsModal: false,
      showQueueDrawer: false,
      showApfsVolumesModal: false,
    }),
  setModal: (key, open) => set({ [key]: open } as Partial<DiskStore>),
  clearError: () => set({ error: null }),
  clearToast: () => set({ toast: null }),

  refreshAll: async (opts) => {
    set((s) => ({ loading: true, error: opts?.preserveError ? s.error : null }));
    try {
      const [baseDisks, labs, capabilities, journals] = await Promise.all([
        api.listDisks(),
        api.labList(),
        api.getCapabilities(),
        api.listRecoveryJournals(),
      ]);
      // Re-inspect any user-opened external `.img` files
      const refreshedExt: DiskInfo[] = [];
      for (const ext of get().externalImages) {
        if (ext.image_path) {
          try {
            refreshedExt.push(await api.openDiskImage(ext.image_path));
          } catch {
            // file may have been moved/deleted
          }
        }
      }
      const disks = [...baseDisks, ...refreshedExt];
      const currentId = get().selectedDiskId;
      const nextSelected =
        disks.find((d) => d.id === currentId)?.id ??
        disks.find((d) => d.lab_id !== null)?.id ??
        disks[0]?.id ??
        null;
      const nextDisk = disks.find((d) => d.id === nextSelected) ?? null;
      const currentPart = get().selectedPartitionId;
      const nextPart =
        nextDisk?.partitions.find((p) => p.id === currentPart)?.id ??
        nextDisk?.partitions[0]?.id ??
        null;
      set({
        disks,
        externalImages: refreshedExt,
        labs,
        capabilities,
        journals,
        selectedDiskId: nextSelected,
        selectedPartitionId: nextPart,
        loading: false,
      });
    } catch (e) {
      set((s) => ({ loading: false, error: opts?.preserveError ? s.error : String(e) }));
    }
  },

  selectDisk: (diskId) => {
    const disk = get().disks.find((d) => d.id === diskId);
    const firstPartId = disk?.partitions[0]?.id ?? null;
    set({
      selectedDiskId: diskId,
      selectedPartitionId: firstPartId,
      stagedOps: [],
      simulated: null,
      resizeLimits: null,
      firstAidReport: null,
      transferReport: null,
      apfsContainer: null,
    });
    if (firstPartId) {
      void get().fetchResizeLimits(firstPartId);
    }
  },

  fetchResizeLimits: async (partId) => {
    const pid = partId ?? get().selectedPartitionId;
    if (!pid) return;
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    if (!disk) return;
    if (!disk.partitions.some((p) => p.id === pid)) return;
    try {
      const limits = await api.getResizeLimits(disk, pid);
      if (get().selectedPartitionId === pid) {
        set({ resizeLimits: limits });
      }
    } catch {
      // Limits optional for unknown/protected partitions
    }
  },

  selectPartition: async (partId) => {
    set({ selectedPartitionId: partId, resizeLimits: null });
    if (!partId) return;
    await get().fetchResizeLimits(partId);
  },

  queueOperation: async (op) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    if (!disk) return;
    const ops = [...get().stagedOps, op];
    try {
      const sim = await api.simulatePlan(disk, ops);
      set({
        stagedOps: ops,
        simulated: sim,
        showQueueDrawer: true,
        error: sim.errors.length > 0 ? sim.errors.join("; ") : null,
      });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  undoOperation: async () => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const ops = get().stagedOps.slice(0, -1);
    if (!disk || ops.length === 0) {
      set({ stagedOps: [], simulated: null });
      return;
    }
    const sim = await api.simulatePlan(disk, ops);
    set({ stagedOps: ops, simulated: sim });
  },

  clearOperations: () => set({ stagedOps: [], simulated: null, error: null }),

  runPlan: async (dryRun) => {
    const sim = get().simulated;
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    if (!sim || !disk) return;

    set({
      executing: true,
      showQueueDrawer: false,
      showExecModal: true,
      progress: {
        job_id: sim.plan.plan_id,
        step_index: 0,
        total_steps: sim.plan.steps.length,
        percent: 0,
        phase: dryRun ? "Starting dry-run" : "Starting execution",
        message: "Preparing disk and pre-flight checks",
        throughput_bps: null,
        wal_checkpoint: null,
      },
      logs: [],
      lastSummary: null,
      error: null,
    });

    const unlistenProg = await api.onProgress((ev) => {
      set((s) => ({
        progress: ev,
        logs: s.logs.length > 300 ? [...s.logs.slice(-250), `[${ev.phase}] ${ev.message}`] : [...s.logs, `[${ev.phase}] ${ev.message}`],
      }));
    });

    try {
      const target = disk.image_path ?? disk.device_path;
      const isImage = disk.image_path !== null;
      const summary = dryRun
        ? await api.dryRunPlan(target, isImage, sim.plan)
        : await api.applyPlan(target, isImage, sim.plan);
      set({ executing: false, lastSummary: summary });
      if (!dryRun && summary.success) {
        set({ stagedOps: [], simulated: null });
        await get().refreshAll();
      }
    } catch (e) {
      const errMsg = String(e);
      set({ executing: false, error: errMsg });
      if (!dryRun) {
        await get().refreshAll({ preserveError: true });
        const freshDisk = get().disks.find((d) => d.id === get().selectedDiskId);
        const ops = get().stagedOps;
        if (freshDisk && ops.length > 0) {
          try {
            const reSim = await api.simulatePlan(freshDisk, ops);
            if (reSim.errors.length === 0) {
              set({ simulated: reSim });
            } else {
              set({ stagedOps: [], simulated: null });
            }
          } catch {
            set({ stagedOps: [], simulated: null });
          }
        }
      }
    } finally {
      unlistenProg();
    }
  },

  createLab: async (preset, name, sizeMib) => {
    set({ loading: true, error: null });
    try {
      const created = await api.labCreate(preset, name, sizeMib);
      await get().refreshAll();
      set({ selectedDiskId: created.id, showLabModal: false, loading: false });
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  deleteLab: async (labId) => {
    set({ loading: true, error: null });
    try {
      await api.labDelete(labId);
      await get().refreshAll();
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  verifyLab: async (labId) => {
    set({ loading: true, error: null });
    try {
      const rep = await api.labVerify(labId);
      set((s) => ({
        loading: false,
        integrityReports: { ...s.integrityReports, [labId]: rep },
      }));
      return rep;
    } catch (e) {
      set({ loading: false, error: String(e) });
      return null;
    }
  },

  resumeJournal: async (journalId, targetPath) => {
    set({ loading: true, error: null });
    try {
      await api.resumeRecoveryJournal(journalId, targetPath);
      await get().refreshAll();
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  openImageDialog: async () => {
    try {
      const picked = await open({
        multiple: false,
        title: "Open Disk Image (.img)",
        filters: [{ name: "Disk Images", extensions: ["img", "raw", "iso"] }],
      });
      if (!picked || Array.isArray(picked)) return;
      set({ loading: true, error: null });
      const info = await api.openDiskImage(picked);
      set((s) => ({
        externalImages: [...s.externalImages.filter((x) => x.id !== info.id), info],
        disks: [...s.disks.filter((x) => x.id !== info.id), info],
        selectedDiskId: info.id,
        selectedPartitionId: info.partitions[0]?.id ?? null,
        stagedOps: [],
        simulated: null,
        loading: false,
      }));
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  runFirstAid: async (partitionId, repair) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    if (!disk) return;
    set({ loading: true, error: null, firstAidReport: null, showFirstAidModal: true });
    try {
      const rep = await api.runFirstAid(disk, partitionId, repair);
      set({ loading: false, firstAidReport: rep });
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  mountSelected: async (partitionId) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = partitionId ?? get().selectedPartitionId;
    if (!disk || !pid) return;
    set({ loading: true, error: null });
    try {
      const mp = await api.mountVolume(disk, pid);
      set({ loading: false, toast: `Mounted at ${mp}` });
      await get().refreshAll();
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  unmountSelected: async (partitionId) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = partitionId ?? get().selectedPartitionId;
    if (!disk || !pid) return;
    set({ loading: true, error: null });
    try {
      await api.unmountVolume(disk, pid);
      set({ loading: false, toast: "Volume unmounted" });
      await get().refreshAll();
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  ejectSelected: async () => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    if (!disk) return;
    set({ loading: true, error: null });
    try {
      await api.ejectDisk(disk);
      set({ loading: false, toast: `Ejected ${disk.name}` });
      await get().refreshAll();
    } catch (e) {
      set({ loading: false, error: String(e) });
    }
  },

  revealPath: async (path) => {
    try {
      await api.revealPath(path);
    } catch (e) {
      set({ error: String(e) });
    }
  },

  backupSelectedPartition: async () => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = get().selectedPartitionId;
    const part = disk?.partitions.find((p) => p.id === pid);
    if (!disk || !pid || !part) return;
    try {
      const output = await save({
        title: `Backup ${part.name} to Image`,
        defaultPath: `${part.name.replace(/[^a-zA-Z0-9_-]/g, "_")}.img`,
        filters: [{ name: "Raw Partition Image", extensions: ["img"] }],
      });
      if (!output) return;
      set({ executing: true, error: null, transferReport: null, progress: { job_id: "backup", step_index: 0, total_steps: 1, percent: 0, phase: "Backing up partition", message: part.name, throughput_bps: null, wal_checkpoint: null } });
      const unlisten = await api.onProgress((ev) => set({ progress: ev }));
      try {
        const rep = await api.backupPartition(disk, pid, output);
        set({ executing: false, transferReport: rep, toast: `Backup saved (${rep.sha256.slice(0, 12)}…)` });
      } finally {
        unlisten();
      }
    } catch (e) {
      set({ executing: false, error: String(e) });
    }
  },

  restoreSelectedPartition: async () => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = get().selectedPartitionId;
    const part = disk?.partitions.find((p) => p.id === pid);
    if (!disk || !pid || !part) return;
    try {
      const source = await open({
        multiple: false,
        title: `Restore Image into ${part.name}`,
        filters: [{ name: "Raw Partition Image", extensions: ["img", "raw"] }],
      });
      if (!source || Array.isArray(source)) return;
      set({ executing: true, error: null, transferReport: null, progress: { job_id: "restore", step_index: 0, total_steps: 1, percent: 0, phase: "Restoring partition", message: part.name, throughput_bps: null, wal_checkpoint: null } });
      const unlisten = await api.onProgress((ev) => set({ progress: ev }));
      try {
        const rep = await api.restorePartition(disk, pid, source);
        set({ executing: false, transferReport: rep, toast: `Restore complete (${rep.sha256.slice(0, 12)}…)` });
        await get().refreshAll();
      } finally {
        unlisten();
      }
    } catch (e) {
      set({ executing: false, error: String(e) });
    }
  },

  openApfsVolumesModal: async (partitionId) => {
    const disk = get().simulated?.disk ?? get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = partitionId ?? get().selectedPartitionId;
    if (!disk || !pid) return;
    set({
      selectedPartitionId: pid,
      showApfsVolumesModal: true,
      apfsContainer: null,
      apfsLoading: true,
      error: null,
    });
    try {
      const container = await api.listApfsVolumes(disk, pid);
      set({ apfsContainer: container, apfsLoading: false });
    } catch (e) {
      set({ apfsLoading: false, error: String(e) });
    }
  },

  addApfsVolume: async (name, caseSensitive, reserveMib, quotaMib) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = get().selectedPartitionId;
    if (!disk || !pid) return;
    set({ apfsLoading: true, error: null });
    try {
      const MIB_BYTES = 1024 * 1024;
      const created = await api.addApfsVolume(
        disk,
        pid,
        name,
        caseSensitive,
        reserveMib && reserveMib > 0 ? Math.floor(reserveMib * MIB_BYTES) : null,
        quotaMib && quotaMib > 0 ? Math.floor(quotaMib * MIB_BYTES) : null
      );
      const container = await api.listApfsVolumes(disk, pid);
      set({
        apfsContainer: container,
        apfsLoading: false,
        toast: `Added APFS volume '${created.name}'`,
      });
      await get().refreshAll();
    } catch (e) {
      set({ apfsLoading: false, error: String(e) });
    }
  },

  deleteApfsVolume: async (volumeDeviceId) => {
    const disk = get().disks.find((d) => d.id === get().selectedDiskId);
    const pid = get().selectedPartitionId;
    if (!disk || !pid) return;
    set({ apfsLoading: true, error: null });
    try {
      await api.deleteApfsVolume(disk, pid, volumeDeviceId);
      const container = await api.listApfsVolumes(disk, pid);
      set({
        apfsContainer: container,
        apfsLoading: false,
        toast: `Deleted APFS volume ${volumeDeviceId}`,
      });
      await get().refreshAll();
    } catch (e) {
      set({ apfsLoading: false, error: String(e) });
    }
  },
}));
