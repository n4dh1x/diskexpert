use diskexpert_core::error::{DiskExpertError, Result};
use diskexpert_core::types::{ExecutionPlan, ExecutionSummary, ProgressEvent};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::Stdio;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::Command;

/// Locate the companion `diskexpert-cli` binary used for elevated physical disk operations.
pub fn find_worker_binary() -> Result<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bin_name = if cfg!(windows) {
                "diskexpert-cli.exe"
            } else {
                "diskexpert-cli"
            };
            let cand = dir.join(bin_name);
            if cand.is_file() {
                return Ok(cand);
            }
            let sidecar = dir.join("binaries").join(bin_name);
            if sidecar.is_file() {
                return Ok(sidecar);
            }
        }
    }
    if let Ok(cand) = std::env::var("DISKEXPERT_CLI_PATH") {
        let p = PathBuf::from(cand);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(DiskExpertError::ToolNotFound {
        tool: "diskexpert-cli".into(),
        install_hint: "Build the CLI worker alongside the app: cargo build -p diskexpert-cli".into(),
    })
}

/// Spawn `diskexpert-cli --worker` with OS-native privilege elevation for physical disk mutations.
/// Virtual Disk Lab `.img` files bypass elevation and run directly in-process.
pub fn run_elevated_plan<F: FnMut(ProgressEvent)>(
    target_path: &str,
    plan: &ExecutionPlan,
    dry_run: bool,
    mut on_progress: F,
) -> Result<ExecutionSummary> {
    diskexpert_core::platform::assert_device_writable(std::path::Path::new(target_path))?;
    let worker = find_worker_binary()?;
    let request = serde_json::json!({
        "method": "apply_plan",
        "target_path": target_path,
        "is_image": false,
        "plan": plan,
        "dry_run": dry_run,
    });
    let req_line = serde_json::to_string(&request)?;

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;

        struct TempFileGuard(PathBuf);
        impl Drop for TempFileGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        // Use `sudo -A` with an ephemeral 0700 SUDO_ASKPASS script instead of
        // `osascript ... with administrator privileges` (security_authtrampoline),
        // so macOS preserves the caller's TCC (Full Disk Access) attribution and
        // streams JSONL progress events line-by-line in real time.
        let askpass_path =
            std::env::temp_dir().join(format!("diskexpert-askpass-{}.sh", plan.plan_id));
        let _askpass_guard = TempFileGuard(askpass_path.clone());
        let askpass_script = concat!(
            "#!/bin/sh\n",
            "/usr/bin/osascript ",
            "-e 'display dialog \"DiskExpert needs your administrator password to modify the selected disk.\" ",
            "default answer \"\" with hidden answer with title \"DiskExpert\" ",
            "buttons {\"Cancel\", \"OK\"} default button \"OK\" with icon caution' ",
            "-e 'text returned of result'\n",
        );
        std::fs::write(&askpass_path, askpass_script)?;
        std::fs::set_permissions(&askpass_path, std::fs::Permissions::from_mode(0o700))?;

        let mut child = Command::new("sudo")
            .arg("-A")
            .arg(&worker)
            .arg("--worker")
            .env("SUDO_ASKPASS", &askpass_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "{}", req_line)?;
            stdin.flush()?;
        }

        let stderr = child.stderr.take();
        let stderr_handle = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(err_stream) = stderr {
                let _ = std::io::Read::read_to_string(&mut BufReader::new(err_stream), &mut buf);
            }
            buf
        });

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| DiskExpertError::InvalidOperation("No worker stdout".into()))?;
        let mut summary: Option<ExecutionSummary> = None;
        let mut err_msg: Option<String> = None;
        for line in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
            handle_worker_line(&line, &mut on_progress, &mut summary, &mut err_msg);
        }

        let status = child.wait()?;
        let stderr_str = stderr_handle.join().unwrap_or_default().trim().to_string();

        if let Some(msg) = err_msg {
            return Err(DiskExpertError::CommandFailed {
                cmd: "diskexpert-cli --worker".into(),
                stderr: msg,
            });
        }
        if !status.success() {
            return Err(DiskExpertError::CommandFailed {
                cmd: "sudo -A diskexpert-cli".into(),
                stderr: if stderr_str.is_empty() {
                    format!("Process exited with status {}", status)
                } else {
                    stderr_str
                },
            });
        }
        summary.ok_or_else(|| {
            DiskExpertError::InvalidOperation(
                "Elevated worker exited without returning a summary".into(),
            )
        })
    }

    #[cfg(target_os = "linux")]
    {
        let mut child = Command::new("pkexec")
            .arg(&worker)
            .arg("--worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "{}", req_line)?;
            stdin.flush()?;
        }
        let stdout = child.stdout.take().ok_or_else(|| DiskExpertError::InvalidOperation("No worker stdout".into()))?;
        let mut summary: Option<ExecutionSummary> = None;
        let mut err_msg: Option<String> = None;
        for line in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
            handle_worker_line(&line, &mut on_progress, &mut summary, &mut err_msg);
        }
        let _ = child.wait()?;
        if let Some(msg) = err_msg {
            return Err(DiskExpertError::CommandFailed { cmd: "pkexec diskexpert-cli".into(), stderr: msg });
        }
        summary.ok_or_else(|| DiskExpertError::InvalidOperation("Worker exited without summary".into()))
    }

    #[cfg(target_os = "windows")]
    {
        let _ = (worker, req_line, &mut on_progress);
        Err(DiskExpertError::InvalidOperation(
            "Windows UAC elevated worker launch requires running as Administrator".into(),
        ))
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn handle_worker_line<F: FnMut(ProgressEvent)>(
    line: &str,
    on_progress: &mut F,
    summary: &mut Option<ExecutionSummary>,
    err_msg: &mut Option<String>,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    match val.get("event").and_then(|v| v.as_str()) {
        Some("progress") => {
            if let Some(payload) = val.get("payload") {
                if let Ok(ev) = serde_json::from_value::<ProgressEvent>(payload.clone()) {
                    on_progress(ev);
                }
            }
        }
        Some("done") => {
            if let Some(s) = val.get("summary") {
                if let Ok(parsed) = serde_json::from_value::<ExecutionSummary>(s.clone()) {
                    *summary = Some(parsed);
                }
            }
        }
        Some("error") => {
            *err_msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
        }
        _ => {}
    }
}
