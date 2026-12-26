use std::process::Command;

const TASK_NAME: &str = "PersonalDock_AutoStart";

/// Returns true if the current-user Task Scheduler logon entry exists.
pub fn is_enabled() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Registers a least-privilege current-user logon trigger via Task Scheduler (`schtasks.exe`).
/// No delay, no duplicates (`/F`), interactive session only.
pub fn set_enabled(enable: bool) -> Result<(), String> {
    if !enable {
        let out = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .output()
            .map_err(|e| format!("Failed to run schtasks.exe: {e}"))?;
        if out.status.success() || !is_enabled() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }

    let exe = std::env::current_exe().map_err(|e| format!("Cannot resolve exe path: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let tr = format!("\"{exe_str}\"");

    let out = Command::new("schtasks.exe")
        .args([
            "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONLOGON", "/RL", "LIMITED", "/F",
        ])
        .output()
        .map_err(|e| format!("Failed to run schtasks.exe: {e}"))?;

    if out.status.success() && is_enabled() {
        Ok(())
    } else {
        Err(format!(
            "Task Scheduler denied registration: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
