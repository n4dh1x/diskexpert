mod elevation;

use diskexpert_core::block::FileBlockDevice;
use diskexpert_core::fs::tools::build_capability_report;
use diskexpert_core::fs::{NoopProgress};
use diskexpert_core::lab::{
    create_lab_disk, default_lab_dir, delete_lab_disk, list_lab_disks, verify_lab_disk,
};
use diskexpert_core::mover::journal::{default_journal_dir, list_incomplete_journals};
use diskexpert_core::mover::resume_move_data;
use diskexpert_core::planner::simulator::simulate_and_plan;
use diskexpert_core::planner::{
    backup_partition_to_image, compute_resize_limits, execute_plan, inspect_disk_image,
    restore_image_to_partition, run_first_aid as core_run_first_aid,
};
use diskexpert_core::platform::{
    add_apfs_volume as core_add_apfs_volume, assert_device_writable, attach_raw_image,
    delete_apfs_volume as core_delete_apfs_volume, detach_image, eject_disk as core_eject_disk,
    list_apfs_container_volumes, list_physical_disks, mount_partition, reveal_in_file_manager,
    unmount_partition,
};
use diskexpert_core::types::{
    ApfsContainerInfo, ApfsVolumeInfo, CapabilityReport, DiskInfo, ExecutionPlan,
    ExecutionSummary, FirstAidReport, ImageTransferReport, IntegrityReport, LabDiskSummary,
    LabPreset, MoveJournal, PartitionInfo, ResizeLimits, SimulatedDiskLayout, StagedOperation,
};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter};

fn map_err(e: diskexpert_core::DiskExpertError) -> String {
    e.to_string()
}

#[tauri::command]
async fn list_disks() -> Result<Vec<DiskInfo>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut all = list_physical_disks().unwrap_or_default();
        let lab_dir = default_lab_dir();
        if let Ok(labs) = list_lab_disks(&lab_dir) {
            for lab in labs {
                if let Ok(info) = inspect_disk_image(
                    &PathBuf::from(&lab.image_path),
                    Some(lab.id),
                    Some(lab.name),
                ) {
                    all.push(info);
                }
            }
        }
        Ok(all)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn inspect_disk(target_path: String, lab_id: Option<String>) -> Result<DiskInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&target_path);
        if p.is_file() {
            inspect_disk_image(&p, lab_id, None).map_err(map_err)
        } else {
            let disks = list_physical_disks().map_err(map_err)?;
            disks
                .into_iter()
                .find(|d| d.device_path == target_path || d.id == target_path)
                .ok_or_else(|| format!("Disk '{}' not found", target_path))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_resize_limits(
    disk: DiskInfo,
    partition_id: String,
) -> Result<ResizeLimits, String> {
    tauri::async_runtime::spawn_blocking(move || {
        compute_resize_limits(&disk, &partition_id).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn simulate_plan(disk: DiskInfo, operations: Vec<StagedOperation>) -> SimulatedDiskLayout {
    simulate_and_plan(&disk, &operations)
}

#[tauri::command]
async fn dry_run_plan(
    app: AppHandle,
    target_path: String,
    is_image: bool,
    plan: ExecutionPlan,
) -> Result<ExecutionSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&target_path);
        execute_plan(&p, is_image, &plan, true, |ev| {
            let _ = app.emit("job:progress", &ev);
        })
        .map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn apply_plan(
    app: AppHandle,
    target_path: String,
    is_image: bool,
    plan: ExecutionPlan,
) -> Result<ExecutionSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if is_image {
            let p = PathBuf::from(&target_path);
            execute_plan(&p, true, &plan, false, |ev| {
                let _ = app.emit("job:progress", &ev);
                let _ = app.emit("job:log", &ev.message);
            })
            .map_err(map_err)
        } else {
            assert_device_writable(&PathBuf::from(&target_path)).map_err(map_err)?;
            elevation::run_elevated_plan(&target_path, &plan, false, |ev| {
                let _ = app.emit("job:progress", &ev);
                let _ = app.emit("job:log", &ev.message);
            })
            .map_err(map_err)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn lab_list() -> Result<Vec<LabDiskSummary>, String> {
    tauri::async_runtime::spawn_blocking(|| list_lab_disks(&default_lab_dir()).map_err(map_err))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn lab_create(
    preset: LabPreset,
    name: String,
    size_mib: u64,
) -> Result<LabDiskSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        create_lab_disk(&default_lab_dir(), preset, &name, size_mib).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn lab_delete(lab_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        delete_lab_disk(&default_lab_dir(), &lab_id).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn lab_verify(lab_id: String) -> Result<IntegrityReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        verify_lab_disk(&default_lab_dir(), &lab_id).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_capabilities() -> CapabilityReport {
    build_capability_report()
}

#[tauri::command]
fn list_recovery_journals() -> Result<Vec<MoveJournal>, String> {
    list_incomplete_journals(&default_journal_dir()).map_err(map_err)
}

#[tauri::command]
async fn resume_recovery_journal(
    journal_id: String,
    target_path: String,
) -> Result<MoveJournal, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dev = FileBlockDevice::open_image(&target_path, false).map_err(map_err)?;
        resume_move_data(&mut dev, &default_journal_dir(), &journal_id, &mut NoopProgress)
            .map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn run_first_aid(
    disk: DiskInfo,
    partition_id: Option<String>,
    repair: bool,
) -> Result<FirstAidReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if repair && disk.is_protected() {
            return Err(
                "Repair is blocked on protected internal/boot disks. Use read-only Verify instead."
                    .to_string(),
            );
        }
        let target = PathBuf::from(disk.image_path.as_deref().unwrap_or(&disk.device_path));
        let is_image = disk.image_path.is_some();
        core_run_first_aid(&target, is_image, partition_id.as_deref(), repair).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn mount_volume(disk: DiskInfo, partition_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if let Some(node) = &p.device_node {
            mount_partition(node).map_err(map_err)
        } else if let Some(img) = &disk.image_path {
            let attached = attach_raw_image(&PathBuf::from(img)).map_err(map_err)?;
            let node = attached
                .partition_nodes
                .iter()
                .find(|(idx, _)| *idx == p.index)
                .map(|(_, n)| n.clone())
                .ok_or_else(|| "OS did not expose partition node for image".to_string())?;
            mount_partition(&node).map_err(map_err)
        } else {
            Err("No device node available for mount".to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn unmount_volume(disk: DiskInfo, partition_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if disk.is_protected() || p.is_protected() {
            return Err(
                "Cannot unmount a volume on a protected internal/boot disk or system partition."
                    .to_string(),
            );
        }
        let node = p
            .device_node
            .as_deref()
            .ok_or_else(|| "Partition has no active device node".to_string())?;
        if disk.image_path.is_none() {
            assert_device_writable(&PathBuf::from(node)).map_err(map_err)?;
        }
        unmount_partition(node).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn eject_disk(disk: DiskInfo) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(img) = &disk.image_path {
            diskexpert_core::platform::detach_if_attached(&PathBuf::from(img)).map_err(map_err)
        } else {
            if disk.is_protected() {
                return Err(
                    "Cannot eject a protected internal or active boot disk.".to_string(),
                );
            }
            assert_device_writable(&PathBuf::from(&disk.device_path)).map_err(map_err)?;
            core_eject_disk(&disk.device_path).map_err(map_err)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    reveal_in_file_manager(&PathBuf::from(path)).map_err(map_err)
}

#[tauri::command]
fn open_full_disk_access_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
            .status()
            .map_err(|e| format!("Failed to open System Settings: {}", e))?;
    }
    Ok(())
}

fn with_partition_node_for_apfs<T, F: FnOnce(&str) -> diskexpert_core::Result<T>>(
    disk: &DiskInfo,
    p: &PartitionInfo,
    f: F,
) -> Result<T, String> {
    if let Some(node) = &p.device_node {
        f(node).map_err(map_err)
    } else if let Some(img) = &disk.image_path {
        let attached = attach_raw_image(&PathBuf::from(img)).map_err(map_err)?;
        let node = attached
            .partition_nodes
            .iter()
            .find(|(idx, _)| *idx == p.index)
            .map(|(_, n)| n.clone());
        let res = match node {
            Some(n) => f(&n).map_err(map_err),
            None => Err("OS did not expose partition node for APFS image".to_string()),
        };
        let _ = detach_image(&attached.whole_disk_node);
        res
    } else {
        Err("No device node available for APFS container".to_string())
    }
}

#[tauri::command]
async fn list_apfs_volumes(
    disk: DiskInfo,
    partition_id: String,
) -> Result<ApfsContainerInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        with_partition_node_for_apfs(&disk, p, list_apfs_container_volumes)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn add_apfs_volume(
    disk: DiskInfo,
    partition_id: String,
    name: String,
    case_sensitive: bool,
    reserve_bytes: Option<u64>,
    quota_bytes: Option<u64>,
) -> Result<ApfsVolumeInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if disk.is_protected() || p.is_protected() {
            return Err(
                "Cannot add APFS volumes on a protected internal/boot disk or system partition."
                    .to_string(),
            );
        }
        if disk.image_path.is_none() {
            let check_path = p.device_node.as_deref().unwrap_or(&disk.device_path);
            assert_device_writable(&PathBuf::from(check_path)).map_err(map_err)?;
        }
        with_partition_node_for_apfs(&disk, p, |node| {
            core_add_apfs_volume(node, &name, case_sensitive, reserve_bytes, quota_bytes)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_apfs_volume(
    disk: DiskInfo,
    partition_id: String,
    volume_device_id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if disk.is_protected() || p.is_protected() {
            return Err(
                "Cannot delete APFS volumes on a protected internal/boot disk or system partition."
                    .to_string(),
            );
        }
        if disk.image_path.is_none() {
            let check_path = p.device_node.as_deref().unwrap_or(&disk.device_path);
            assert_device_writable(&PathBuf::from(check_path)).map_err(map_err)?;
        }
        with_partition_node_for_apfs(&disk, p, |node| {
            core_delete_apfs_volume(node, &volume_device_id)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn open_disk_image(path: String) -> Result<DiskInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        inspect_disk_image(&PathBuf::from(path), None, None).map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn backup_partition(
    app: AppHandle,
    disk: DiskInfo,
    partition_id: String,
    output_path: String,
) -> Result<ImageTransferReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if disk.is_protected() || p.is_protected() {
            return Err(
                "Restore is blocked on protected internal/boot disks and system partitions."
                    .to_string(),
            );
        }
        let target = PathBuf::from(disk.image_path.as_deref().unwrap_or(&disk.device_path));
        backup_partition_to_image(
            &target,
            p.start_lba,
            p.size_bytes,
            disk.sector_size,
            &PathBuf::from(output_path),
            |pct, msg| {
                let _ = app.emit(
                    "job:progress",
                    diskexpert_core::types::ProgressEvent {
                        job_id: "backup".to_string(),
                        step_index: 0,
                        total_steps: 1,
                        percent: pct,
                        phase: "Backing up partition".to_string(),
                        message: msg.to_string(),
                        throughput_bps: None,
                        wal_checkpoint: None,
                    },
                );
            },
        )
        .map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn restore_partition(
    app: AppHandle,
    disk: DiskInfo,
    partition_id: String,
    source_path: String,
) -> Result<ImageTransferReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = disk
            .partitions
            .iter()
            .find(|x| x.id == partition_id)
            .ok_or_else(|| "Partition not found".to_string())?;
        if disk.is_protected() || p.is_protected() {
            return Err(
                "Restore is blocked on protected internal/boot disks and system partitions."
                    .to_string(),
            );
        }
        let target = PathBuf::from(disk.image_path.as_deref().unwrap_or(&disk.device_path));
        let is_image = disk.image_path.is_some();
        restore_image_to_partition(
            &target,
            is_image,
            p.start_lba,
            p.size_bytes,
            disk.sector_size,
            &PathBuf::from(source_path),
            |pct, msg| {
                let _ = app.emit(
                    "job:progress",
                    diskexpert_core::types::ProgressEvent {
                        job_id: "restore".to_string(),
                        step_index: 0,
                        total_steps: 1,
                        percent: pct,
                        phase: "Restoring partition".to_string(),
                        message: msg.to_string(),
                        throughput_bps: None,
                        wal_checkpoint: None,
                    },
                );
            },
        )
        .map_err(map_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                use tauri::Manager;
                use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial};
                if let Some(window) = app.get_webview_window("main") {
                    let _ = apply_vibrancy(&window, NSVisualEffectMaterial::Sidebar, None, None);
                }
            }
            let _ = app;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_disks,
            inspect_disk,
            get_resize_limits,
            simulate_plan,
            dry_run_plan,
            apply_plan,
            lab_list,
            lab_create,
            lab_delete,
            lab_verify,
            get_capabilities,
            list_recovery_journals,
            resume_recovery_journal,
            run_first_aid,
            mount_volume,
            unmount_volume,
            eject_disk,
            reveal_path,
            open_full_disk_access_settings,
            list_apfs_volumes,
            add_apfs_volume,
            delete_apfs_volume,
            open_disk_image,
            backup_partition,
            restore_partition,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DiskExpert");
}
