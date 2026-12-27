export type FilesystemKind =
  | "apfs"
  | "hfsplus"
  | "exfat"
  | "fat32"
  | "ntfs"
  | "ext2"
  | "ext3"
  | "ext4"
  | "efi"
  | "unknown"
  | "unallocated";

export type DiskKind = "internal" | "external" | "virtualimage";
export type PartitionScheme = "gpt" | "mbr" | "raw";

export interface PartitionInfo {
  id: string;
  index: number;
  name: string;
  label: string | null;
  uuid: string;
  type_guid: string | null;
  start_lba: number;
  end_lba: number;
  size_bytes: number;
  used_bytes: number | null;
  free_bytes: number | null;
  filesystem: FilesystemKind;
  device_node: string | null;
  mount_point: string | null;
  is_boot_volume: boolean;
  is_system_reserved: boolean;
  is_dirty: boolean;
  can_shrink: boolean;
  can_grow: boolean;
  can_move: boolean;
  min_size_bytes: number | null;
  protection_reason?: string | null;
}

export interface FreeRegion {
  id: string;
  start_lba: number;
  end_lba: number;
  size_bytes: number;
}

export interface DiskInfo {
  id: string;
  name: string;
  device_path: string;
  image_path: string | null;
  kind: DiskKind;
  scheme: PartitionScheme;
  sector_size: number;
  total_bytes: number;
  total_sectors: number;
  first_usable_lba: number;
  last_usable_lba: number;
  disk_guid: string | null;
  is_boot_disk: boolean;
  is_read_only: boolean;
  is_mounted: boolean;
  partitions: PartitionInfo[];
  free_regions: FreeRegion[];
  lab_id: string | null;
  protection_reason?: string | null;
}

export function isDiskProtected(disk: DiskInfo | null | undefined): boolean {
  if (!disk) return false;
  return (
    disk.is_boot_disk ||
    disk.kind === "internal" ||
    disk.is_read_only ||
    Boolean(disk.protection_reason)
  );
}

export function isPartitionProtected(
  disk: DiskInfo | null | undefined,
  part: PartitionInfo | null | undefined
): boolean {
  if (!part) return false;
  return (
    isDiskProtected(disk) ||
    part.is_boot_volume ||
    part.is_system_reserved ||
    Boolean(part.protection_reason)
  );
}

export function getDiskProtectionReason(disk: DiskInfo): string {
  if (disk.protection_reason) return disk.protection_reason;
  if (disk.is_boot_disk) return "Active boot disk is write-protected to protect your OS.";
  if (disk.kind === "internal") {
    return "Internal SSD is write-protected against accidental modification.";
  }
  if (disk.is_read_only) return "This disk is mounted read-only.";
  return "Disk is write-protected.";
}

export function getPartitionProtectionReason(disk: DiskInfo, part: PartitionInfo): string {
  if (part.protection_reason) return part.protection_reason;
  if (isDiskProtected(disk)) return getDiskProtectionReason(disk);
  if (part.is_boot_volume) return "Active boot/system volume is write-protected.";
  if (part.is_system_reserved) return "Reserved EFI / firmware / recovery partition is write-protected.";
  return "Partition is write-protected.";
}

export interface ResizeLimits {
  min_bytes: number;
  max_bytes: number;
  current_bytes: number;
  used_bytes: number;
  cluster_size: number;
  note: string | null;
}

export interface FsCapabilities {
  filesystem: FilesystemKind;
  engine_name: string;
  can_detect: boolean;
  can_shrink: boolean;
  can_grow: boolean;
  can_move: boolean;
  can_format: boolean;
  can_check: boolean;
  handles_partition_table: boolean;
  available: boolean;
  notes: string;
}

export interface ToolStatus {
  name: string;
  path: string | null;
  version: string | null;
  installed: boolean;
  purpose: string;
  install_hint: string;
}

export interface CapabilityReport {
  platform: string;
  filesystems: FsCapabilities[];
  tools: ToolStatus[];
}

export type StagedOperation =
  | { op: "resize"; partition_id: string; new_size_bytes: number }
  | { op: "move"; partition_id: string; new_start_lba: number }
  | { op: "resize_and_move"; partition_id: string; new_start_lba: number; new_size_bytes: number }
  | { op: "drag_divider"; left_partition_id: string; right_partition_id: string; new_divider_lba: number }
  | {
      op: "split";
      partition_id: string;
      new_size_bytes: number;
      new_filesystem: FilesystemKind;
      new_label: string;
    }
  | { op: "create"; start_lba: number; size_bytes: number; filesystem: FilesystemKind; label: string }
  | { op: "delete"; partition_id: string }
  | { op: "format"; partition_id: string; filesystem: FilesystemKind; label: string }
  | { op: "merge_into_left"; left_partition_id: string; right_partition_id: string }
  | {
      op: "erase_disk";
      scheme: PartitionScheme;
      filesystem: FilesystemKind | null;
      label: string;
      zero_headers: boolean;
    }
  | { op: "rename"; partition_id: string; new_label: string }
  | { op: "expand_virtual_disk"; new_total_bytes: number };

export interface PlanStep {
  kind: string;
  partition_id?: string;
  filesystem?: FilesystemKind | null;
  scheme?: PartitionScheme;
  zero_headers?: boolean;
  target_bytes?: number;
  new_start_lba?: number;
  new_end_lba?: number;
  old_start_lba?: number;
  len_bytes?: number;
  start_lba?: number;
  end_lba?: number;
  label?: string;
  new_filesystem?: FilesystemKind;
  new_label?: string;
  new_total_bytes?: number;
  repair?: boolean;
}

export interface ExecutionPlan {
  plan_id: string;
  target_disk: string;
  operations: StagedOperation[];
  steps: PlanStep[];
  estimated_bytes_moved: number;
  estimated_seconds: number;
  requires_elevation: boolean;
  warnings: string[];
  destructive: boolean;
}

export interface SimulatedDiskLayout {
  disk: DiskInfo;
  plan: ExecutionPlan;
  errors: string[];
}

export interface ProgressEvent {
  job_id: string;
  step_index: number;
  total_steps: number;
  percent: number;
  phase: string;
  message: string;
  throughput_bps: number | null;
  wal_checkpoint: string | null;
}

export interface ExecutionSummary {
  job_id: string;
  dry_run: boolean;
  success: boolean;
  steps_completed: number;
  total_steps: number;
  logs: string[];
  verification_passed: boolean;
}

export interface MoveJournal {
  id: string;
  created_at: string;
  updated_at: string;
  target_path: string;
  partition_index: number;
  filesystem: FilesystemKind;
  old_start_lba: number;
  new_start_lba: number;
  len_bytes: number;
  completed_chunks: number;
  total_chunks: number;
  direction: "right" | "left";
  state: string;
}

export type LabPreset =
  | "blank_gpt"
  | "cross_platform_mix"
  | "exfat_ntfs_dual"
  | "apple_cross_platform"
  | "exfat_stress"
  | "fat32_stress";

export interface LabDiskSummary {
  id: string;
  name: string;
  preset: LabPreset;
  image_path: string;
  size_bytes: number;
  created_at: string;
  partitions: string[];
  file_count: number;
}

export interface PartitionIntegrityResult {
  partition_index: number;
  label: string;
  filesystem: FilesystemKind;
  fsck_passed: boolean;
  fsck_output: string;
  files_checked: number;
  files_matched: number;
  mismatches: string[];
  verified_mount: boolean;
}

export interface IntegrityReport {
  lab_id: string;
  all_passed: boolean;
  partitions: PartitionIntegrityResult[];
  checked_at: string;
}

export interface FirstAidPartitionResult {
  partition_id: string;
  partition_index: number;
  name: string;
  filesystem: FilesystemKind;
  clean: boolean;
  repaired: boolean;
  details: string;
}

export interface FirstAidReport {
  target_name: string;
  table_ok: boolean;
  table_details: string;
  overall_ok: boolean;
  partitions: FirstAidPartitionResult[];
  checked_at: string;
}

export interface ImageTransferReport {
  source: string;
  destination: string;
  bytes_transferred: number;
  sha256: string;
}

export const FS_COLORS: Record<FilesystemKind, { solid: string; soft: string; label: string }> = {
  apfs: { solid: "#0A84FF", soft: "rgba(10, 132, 255, 0.22)", label: "APFS" },
  exfat: { solid: "#30B0C7", soft: "rgba(48, 176, 199, 0.22)", label: "exFAT" },
  ntfs: { solid: "#5E5CE6", soft: "rgba(94, 92, 230, 0.22)", label: "NTFS" },
  fat32: { solid: "#FF9F0A", soft: "rgba(255, 159, 10, 0.22)", label: "FAT32" },
  ext4: { solid: "#30D158", soft: "rgba(48, 209, 88, 0.22)", label: "ext4" },
  ext3: { solid: "#32D74B", soft: "rgba(50, 215, 75, 0.22)", label: "ext3" },
  ext2: { solid: "#64D2FF", soft: "rgba(100, 210, 255, 0.22)", label: "ext2" },
  hfsplus: { solid: "#FF375F", soft: "rgba(255, 55, 95, 0.22)", label: "HFS+" },
  efi: { solid: "#8E8E93", soft: "rgba(142, 142, 147, 0.22)", label: "EFI" },
  unknown: { solid: "#8E8E93", soft: "rgba(142, 142, 147, 0.18)", label: "Raw" },
  unallocated: { solid: "#8E8E93", soft: "rgba(142, 142, 147, 0.14)", label: "Free" },
};

export const MIB = 1024 * 1024;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i++;
  }
  return i === 0 ? `${Math.round(value)} B` : `${value.toFixed(value >= 100 ? 0 : 1)} ${units[i]}`;
}

export function describeStep(step: PlanStep): string {
  const fsName = step.filesystem ? FS_COLORS[step.filesystem]?.label ?? step.filesystem : "";
  switch (step.kind) {
    case "check_fs":
      return `Pre-flight ${fsName} check on ${step.partition_id}`;
    case "shrink_fs":
      return `Shrink ${fsName} filesystem to ${formatBytes(step.target_bytes ?? 0)}`;
    case "grow_fs":
      return `Grow ${fsName} filesystem to ${formatBytes(step.target_bytes ?? 0)}`;
    case "update_partition_bounds":
      return `Update GPT/MBR bounds to LBA ${step.new_start_lba}..${step.new_end_lba}`;
    case "move_partition_data":
      return `Move ${fsName} (${formatBytes(step.len_bytes ?? 0)}) LBA ${step.old_start_lba} → ${step.new_start_lba}`;
    case "fixup_after_move":
      return `Patch ${fsName} boot offset metadata for LBA ${step.new_start_lba}`;
    case "create_partition":
      return `Create ${fsName} '${step.label}' at LBA ${step.start_lba}..${step.end_lba}`;
    case "delete_partition":
      return `Delete partition '${step.label}'`;
    case "format_partition":
      return `Format as ${fsName} ('${step.label}')`;
    case "erase_disk":
      return `Erase entire disk as ${(step.scheme ?? "gpt").toUpperCase()}${step.filesystem ? ` + ${fsName} '${step.label}'` : " (blank)"}`;
    case "rename_partition":
      return `Rename ${fsName} volume to '${step.new_label}'`;
    case "apple_resize":
      return `Resize ${fsName} container via diskutil to ${formatBytes(step.target_bytes ?? 0)}`;
    case "apple_split":
      return `Split ${fsName} at ${formatBytes(step.target_bytes ?? 0)} → ${step.new_label}`;
    case "verify_fs":
      return `Post-flight verify ${fsName} filesystem`;
    case "verify_partition_table":
      return "Verify GPT/MBR CRC32 checksums and bounds";
    case "expand_virtual_disk":
      return `Expand virtual disk image to ${formatBytes(step.new_total_bytes ?? 0)} and relocate partition table`;
    default:
      return step.kind;
  }
}

export function describeOperation(op: StagedOperation): string {
  switch (op.op) {
    case "resize":
      return `Resize partition to ${formatBytes(op.new_size_bytes)}`;
    case "move":
      return `Move partition start to LBA ${op.new_start_lba}`;
    case "resize_and_move":
      return `Move to LBA ${op.new_start_lba} & resize to ${formatBytes(op.new_size_bytes)}`;
    case "drag_divider":
      return `Drag shared divider to LBA ${op.new_divider_lba} (auto shrink → move → grow)`;
    case "split":
      return `Split partition at ${formatBytes(op.new_size_bytes)} + create ${FS_COLORS[op.new_filesystem].label} '${op.new_label}'`;
    case "create":
      return `Create ${FS_COLORS[op.filesystem].label} '${op.label}' (${formatBytes(op.size_bytes)})`;
    case "delete":
      return "Delete partition";
    case "format":
      return `Format as ${FS_COLORS[op.filesystem].label} ('${op.label}')`;
    case "merge_into_left":
      return "Merge right partition into left";
    case "erase_disk":
      return `Erase entire disk as ${op.scheme.toUpperCase()}${op.filesystem ? ` + ${FS_COLORS[op.filesystem].label} '${op.label}'` : " (blank)"}`;
    case "rename":
      return `Rename volume to '${op.new_label}'`;
    case "expand_virtual_disk":
      return `Expand virtual disk image to ${formatBytes(op.new_total_bytes)}`;
  }
}

export interface ApfsVolumeInfo {
  device_id: string;
  name: string;
  uuid: string;
  mount_point: string | null;
  capacity_in_use: number;
  capacity_reserve: number;
  capacity_quota: number;
  roles: string[];
  encrypted: boolean;
  filevault: boolean;
  locked: boolean;
}

export interface ApfsContainerInfo {
  container_ref: string;
  physical_store: string;
  capacity_ceiling: number;
  capacity_free: number;
  volumes: ApfsVolumeInfo[];
}
