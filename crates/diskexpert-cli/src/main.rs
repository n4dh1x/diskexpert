use clap::{Parser, Subcommand};
use diskexpert_core::block::FileBlockDevice;
use diskexpert_core::fs::tools::build_capability_report;
use diskexpert_core::fs::NoopProgress;
use diskexpert_core::lab::{create_lab_disk, default_lab_dir, delete_lab_disk, list_lab_disks, verify_lab_disk};
use diskexpert_core::mover::journal::{default_journal_dir, list_incomplete_journals};
use diskexpert_core::mover::resume_move_data;
use diskexpert_core::planner::{
    backup_partition_to_image, build_plan, compute_resize_limits, execute_plan,
    inspect_disk_image, run_first_aid,
};
use diskexpert_core::platform::list_physical_disks;
use diskexpert_core::types::{
    ExecutionPlan, FilesystemKind, LabPreset, PartitionScheme, ProgressEvent, StagedOperation,
};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "diskexpert-cli", about = "Multi-filesystem partition & disk utility engine")]
struct Cli {
    /// Run as newline-delimited JSON-RPC worker for elevated Tauri execution
    #[arg(long)]
    worker: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// List physical disks and virtual capabilities
    ListDisks,
    /// Inspect a disk image (.img)
    Inspect { path: PathBuf },
    /// Show detected filesystem engines and CLI tools
    Capabilities,
    /// Query resize limits for a partition on an image
    Limits {
        path: PathBuf,
        partition_id: String,
    },
    /// Generate an ExecutionPlan JSON from a target (.img or /dev/diskN) and a StagedOperation[] JSON file
    Plan {
        target: String,
        ops_json: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Execute a JSON ExecutionPlan file
    Apply {
        plan_json: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// Virtual Disk Lab management
    Lab {
        #[command(subcommand)]
        action: LabCmd,
    },
    /// WAL crash recovery journal commands
    Recover {
        #[command(subcommand)]
        action: RecoverCmd,
    },
    /// Verify or repair partition table and filesystem(s)
    FirstAid {
        path: PathBuf,
        #[arg(long)]
        partition: Option<String>,
        #[arg(long)]
        repair: bool,
    },
    /// Erase an entire disk image/device to a new GPT/MBR scheme and optional format
    Erase {
        path: PathBuf,
        #[arg(long, default_value = "gpt")]
        scheme: String,
        #[arg(long)]
        fs: Option<String>,
        #[arg(long, default_value = "UNTITLED")]
        label: String,
        #[arg(long)]
        zero_headers: bool,
    },
    /// Rename a partition's volume label & GPT entry name
    Rename {
        path: PathBuf,
        partition_id: String,
        new_label: String,
    },
    /// Backup a partition slice to a raw .img file with SHA-256
    Backup {
        path: PathBuf,
        partition_id: String,
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum LabCmd {
    List,
    Create {
        #[arg(default_value = "cross_platform_mix")]
        preset: String,
        #[arg(default_value = "Test Disk")]
        name: String,
        #[arg(long, default_value_t = 384)]
        size_mib: u64,
    },
    Verify { id: String },
    Delete { id: String },
}

#[derive(Subcommand)]
enum RecoverCmd {
    List,
    Resume { id: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
enum WorkerRequest {
    ApplyPlan {
        target_path: String,
        is_image: bool,
        plan: ExecutionPlan,
        dry_run: bool,
    },
    ResumeJournal {
        journal_id: String,
        target_path: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[allow(dead_code)]
enum WorkerEvent {
    Progress { payload: ProgressEvent },
    Log { message: String },
    Done { summary: serde_json::Value },
    Error { message: String },
}

fn main() {
    let cli = Cli::parse();
    if cli.worker {
        run_worker_loop();
        return;
    }

    let res = match cli.command {
        Some(Commands::ListDisks) => {
            list_physical_disks().map(|d| println!("{}", serde_json::to_string_pretty(&d).unwrap()))
        }
        Some(Commands::Inspect { path }) => {
            inspect_disk_image(&path, None, None).map(|d| println!("{}", serde_json::to_string_pretty(&d).unwrap()))
        }
        Some(Commands::Capabilities) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&build_capability_report()).unwrap()
            );
            Ok(())
        }
        Some(Commands::Limits { path, partition_id }) => {
            inspect_disk_image(&path, None, None).and_then(|disk| {
                let lim = compute_resize_limits(&disk, &partition_id)?;
                println!("{}", serde_json::to_string_pretty(&lim).unwrap());
                Ok(())
            })
        }
        Some(Commands::Plan { target, ops_json, out }) => {
            let disk = if PathBuf::from(&target).is_file() {
                inspect_disk_image(&PathBuf::from(&target), None, None)
            } else {
                list_physical_disks().and_then(|disks| {
                    let norm = target.trim_start_matches("/dev/");
                    disks
                        .into_iter()
                        .find(|d| d.device_path == target || d.id == target || d.id == norm)
                        .ok_or_else(|| {
                            diskexpert_core::DiskExpertError::InvalidOperation(format!(
                                "Disk '{}' not found",
                                target
                            ))
                        })
                })
            };
            disk.and_then(|d| {
                let bytes = std::fs::read(&ops_json)?;
                let ops: Vec<StagedOperation> = serde_json::from_slice(&bytes)?;
                let plan = build_plan(&d, &ops)?;
                let json = serde_json::to_string_pretty(&plan)?;
                if let Some(out_path) = out {
                    std::fs::write(&out_path, &json)?;
                }
                println!("{}", json);
                Ok(())
            })
        }
        Some(Commands::Apply { plan_json, dry_run }) => {
            std::fs::read(&plan_json)
                .map_err(Into::into)
                .and_then(|bytes| serde_json::from_slice::<ExecutionPlan>(&bytes).map_err(Into::into))
                .and_then(|plan| {
                    let target = PathBuf::from(&plan.target_disk);
                    let is_img = target.extension().and_then(|e| e.to_str()) == Some("img");
                    let summary = execute_plan(&target, is_img, &plan, dry_run, |ev| {
                        eprintln!("[{:.0}%] {}: {}", ev.percent, ev.phase, ev.message);
                    })?;
                    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
                    Ok(())
                })
        }
        Some(Commands::Lab { action }) => {
            let dir = default_lab_dir();
            match action {
                LabCmd::List => list_lab_disks(&dir).map(|l| println!("{}", serde_json::to_string_pretty(&l).unwrap())),
                LabCmd::Create { preset, name, size_mib } => {
                    let p = match preset.as_str() {
                        "blank_gpt" => LabPreset::BlankGpt,
                        "exfat_ntfs_dual" => LabPreset::ExfatNtfsDual,
                        "apple_cross_platform" => LabPreset::AppleCrossPlatform,
                        "exfat_stress" => LabPreset::ExfatStress,
                        "fat32_stress" => LabPreset::Fat32Stress,
                        _ => LabPreset::CrossPlatformMix,
                    };
                    create_lab_disk(&dir, p, &name, size_mib)
                        .map(|s| println!("{}", serde_json::to_string_pretty(&s).unwrap()))
                }
                LabCmd::Verify { id } => verify_lab_disk(&dir, &id)
                    .map(|r| println!("{}", serde_json::to_string_pretty(&r).unwrap())),
                LabCmd::Delete { id } => delete_lab_disk(&dir, &id),
            }
        }
        Some(Commands::Recover { action }) => {
            let jdir = default_journal_dir();
            match action {
                RecoverCmd::List => list_incomplete_journals(&jdir)
                    .map(|l| println!("{}", serde_json::to_string_pretty(&l).unwrap())),
                RecoverCmd::Resume { id } => {
                    list_incomplete_journals(&jdir).and_then(|journals| {
                        let j = journals
                            .into_iter()
                            .find(|x| x.id == id)
                            .ok_or_else(|| diskexpert_core::DiskExpertError::InvalidOperation("Journal not found".into()))?;
                        let mut dev = FileBlockDevice::open_image(&j.target_path, false)?;
                        let updated = resume_move_data(&mut dev, &jdir, &id, &mut NoopProgress)?;
                        println!("{}", serde_json::to_string_pretty(&updated).unwrap());
                        Ok(())
                    })
                }
            }
        }
        Some(Commands::FirstAid { path, partition, repair }) => {
            let is_img = path.extension().and_then(|e| e.to_str()) == Some("img");
            run_first_aid(&path, is_img, partition.as_deref(), repair)
                .map(|r| println!("{}", serde_json::to_string_pretty(&r).unwrap()))
        }
        Some(Commands::Erase { path, scheme, fs, label, zero_headers }) => {
            let is_img = path.extension().and_then(|e| e.to_str()) == Some("img");
            let parsed_scheme = if scheme.eq_ignore_ascii_case("mbr") {
                PartitionScheme::Mbr
            } else {
                PartitionScheme::Gpt
            };
            let parsed_fs = fs.as_deref().map(|s| match s.to_ascii_lowercase().as_str() {
                "exfat" => FilesystemKind::ExFat,
                "fat32" => FilesystemKind::Fat32,
                "ntfs" => FilesystemKind::Ntfs,
                "ext4" => FilesystemKind::Ext4,
                "ext3" => FilesystemKind::Ext3,
                "ext2" => FilesystemKind::Ext2,
                "apfs" => FilesystemKind::Apfs,
                "hfsplus" | "hfs+" => FilesystemKind::HfsPlus,
                _ => FilesystemKind::ExFat,
            });
            inspect_disk_image(&path, None, None).and_then(|disk| {
                let plan = build_plan(
                    &disk,
                    &[StagedOperation::EraseDisk {
                        scheme: parsed_scheme,
                        filesystem: parsed_fs,
                        label,
                        zero_headers,
                    }],
                )?;
                let sum = execute_plan(&path, is_img, &plan, false, |ev| {
                    eprintln!("[{:.0}%] {}: {}", ev.percent, ev.phase, ev.message);
                })?;
                println!("{}", serde_json::to_string_pretty(&sum).unwrap());
                Ok(())
            })
        }
        Some(Commands::Rename { path, partition_id, new_label }) => {
            let is_img = path.extension().and_then(|e| e.to_str()) == Some("img");
            inspect_disk_image(&path, None, None).and_then(|disk| {
                let plan = build_plan(
                    &disk,
                    &[StagedOperation::Rename { partition_id, new_label }],
                )?;
                let sum = execute_plan(&path, is_img, &plan, false, |ev| {
                    eprintln!("[{:.0}%] {}: {}", ev.percent, ev.phase, ev.message);
                })?;
                println!("{}", serde_json::to_string_pretty(&sum).unwrap());
                Ok(())
            })
        }
        Some(Commands::Backup { path, partition_id, output }) => {
            inspect_disk_image(&path, None, None).and_then(|disk| {
                let p = disk
                    .partitions
                    .iter()
                    .find(|x| x.id == partition_id || x.name == partition_id)
                    .ok_or_else(|| diskexpert_core::DiskExpertError::InvalidOperation("Partition not found".into()))?;
                let rep = backup_partition_to_image(&path, p.start_lba, p.size_bytes, disk.sector_size, &output, |pct, msg| {
                    eprintln!("[{:.0}%] {}", pct, msg);
                })?;
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
                Ok(())
            })
        }
        None => {
            println!("Use --help for CLI commands or --worker for JSON-RPC mode.");
            Ok(())
        }
    };

    if let Err(e) = res {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

fn emit(ev: &WorkerEvent) {
    if let Ok(line) = serde_json::to_string(ev) {
        let mut out = io::stdout();
        let _ = writeln!(out, "{}", line);
        let _ = out.flush();
    }
}

fn run_worker_loop() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<WorkerRequest>(&line) {
            Ok(WorkerRequest::ApplyPlan {
                target_path,
                is_image,
                plan,
                dry_run,
            }) => {
                let p = PathBuf::from(&target_path);
                match execute_plan(&p, is_image, &plan, dry_run, |ev| {
                    emit(&WorkerEvent::Progress { payload: ev });
                }) {
                    Ok(summary) => emit(&WorkerEvent::Done {
                        summary: serde_json::to_value(summary).unwrap(),
                    }),
                    Err(e) => emit(&WorkerEvent::Error {
                        message: e.to_string(),
                    }),
                }
            }
            Ok(WorkerRequest::ResumeJournal {
                journal_id,
                target_path,
            }) => {
                let jdir = default_journal_dir();
                let res = FileBlockDevice::open_image(&target_path, false).and_then(|mut dev| {
                    resume_move_data(&mut dev, &jdir, &journal_id, &mut NoopProgress)
                });
                match res {
                    Ok(j) => emit(&WorkerEvent::Done {
                        summary: serde_json::to_value(j).unwrap(),
                    }),
                    Err(e) => emit(&WorkerEvent::Error {
                        message: e.to_string(),
                    }),
                }
            }
            Err(e) => emit(&WorkerEvent::Error {
                message: format!("Invalid worker request: {}", e),
            }),
        }
    }
}
