import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ApfsContainerInfo,
  ApfsVolumeInfo,
  CapabilityReport,
  DiskInfo,
  ExecutionPlan,
  ExecutionSummary,
  FirstAidReport,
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

export const api = {
  listDisks: () => invoke<DiskInfo[]>("list_disks"),
  inspectDisk: (targetPath: string, labId?: string | null) =>
    invoke<DiskInfo>("inspect_disk", { targetPath, labId: labId ?? null }),
  getResizeLimits: (disk: DiskInfo, partitionId: string) =>
    invoke<ResizeLimits>("get_resize_limits", { disk, partitionId }),
  simulatePlan: (disk: DiskInfo, operations: StagedOperation[]) =>
    invoke<SimulatedDiskLayout>("simulate_plan", { disk, operations }),
  dryRunPlan: (targetPath: string, isImage: boolean, plan: ExecutionPlan) =>
    invoke<ExecutionSummary>("dry_run_plan", { targetPath, isImage, plan }),
  applyPlan: (targetPath: string, isImage: boolean, plan: ExecutionPlan) =>
    invoke<ExecutionSummary>("apply_plan", { targetPath, isImage, plan }),
  labList: () => invoke<LabDiskSummary[]>("lab_list"),
  labCreate: (preset: LabPreset, name: string, sizeMib: number) =>
    invoke<LabDiskSummary>("lab_create", { preset, name, sizeMib }),
  labDelete: (labId: string) => invoke<void>("lab_delete", { labId }),
  labVerify: (labId: string) => invoke<IntegrityReport>("lab_verify", { labId }),
  getCapabilities: () => invoke<CapabilityReport>("get_capabilities"),
  listRecoveryJournals: () => invoke<MoveJournal[]>("list_recovery_journals"),
  resumeRecoveryJournal: (journalId: string, targetPath: string) =>
    invoke<MoveJournal>("resume_recovery_journal", { journalId, targetPath }),
  runFirstAid: (disk: DiskInfo, partitionId: string | null, repair: boolean) =>
    invoke<FirstAidReport>("run_first_aid", { disk, partitionId, repair }),
  mountVolume: (disk: DiskInfo, partitionId: string) =>
    invoke<string>("mount_volume", { disk, partitionId }),
  unmountVolume: (disk: DiskInfo, partitionId: string) =>
    invoke<void>("unmount_volume", { disk, partitionId }),
  ejectDisk: (disk: DiskInfo) => invoke<void>("eject_disk", { disk }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  openFullDiskAccessSettings: () => invoke<void>("open_full_disk_access_settings"),
  listApfsVolumes: (disk: DiskInfo, partitionId: string) =>
    invoke<ApfsContainerInfo>("list_apfs_volumes", { disk, partitionId }),
  addApfsVolume: (
    disk: DiskInfo,
    partitionId: string,
    name: string,
    caseSensitive: boolean,
    reserveBytes: number | null,
    quotaBytes: number | null
  ) =>
    invoke<ApfsVolumeInfo>("add_apfs_volume", {
      disk,
      partitionId,
      name,
      caseSensitive,
      reserveBytes,
      quotaBytes,
    }),
  deleteApfsVolume: (disk: DiskInfo, partitionId: string, volumeDeviceId: string) =>
    invoke<void>("delete_apfs_volume", { disk, partitionId, volumeDeviceId }),
  openDiskImage: (path: string) => invoke<DiskInfo>("open_disk_image", { path }),
  backupPartition: (disk: DiskInfo, partitionId: string, outputPath: string) =>
    invoke<ImageTransferReport>("backup_partition", { disk, partitionId, outputPath }),
  restorePartition: (disk: DiskInfo, partitionId: string, sourcePath: string) =>
    invoke<ImageTransferReport>("restore_partition", { disk, partitionId, sourcePath }),
  onProgress: (cb: (ev: ProgressEvent) => void): Promise<UnlistenFn> =>
    listen<ProgressEvent>("job:progress", (e) => cb(e.payload)),
  onLog: (cb: (line: string) => void): Promise<UnlistenFn> =>
    listen<string>("job:log", (e) => cb(e.payload)),
};
