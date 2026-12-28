use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;

const TASK_NAME: &str = "DDotDock_AutoStart";
const LEGACY_TASK_NAME: &str = "PersonalDock_AutoStart";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Escapes special XML characters so paths containing `&`, `<`, `>`, `"`, or `'` stay valid.
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds a Task Scheduler 1.2 XML definition for the current user:
/// - current user only (`InteractiveToken`, least privilege)
/// - no logon delay (`PT0S`)
/// - runs on battery and does not stop when switching to battery
/// - no execution time limit (`PT0S`)
/// - no duplicate instances (`IgnoreNew`)
/// - full executable path inside `<Command>` (handles spaces without splitting)
pub fn build_task_xml(exe_path: &str, user_id: &str) -> String {
    let cmd = xml_escape(exe_path);
    let user = xml_escape(user_id);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Author>{user}</Author>\r\n\
    <Description>Start D-Dot Dock at user sign-in</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>\r\n\
      <UserId>{user}</UserId>\r\n\
      <Delay>PT0S</Delay>\r\n\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <UserId>{user}</UserId>\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>LeastPrivilege</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>5</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>{cmd}</Command>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

fn current_user_id() -> String {
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    if !domain.is_empty() && !user.is_empty() {
        format!("{domain}\\{user}")
    } else {
        user
    }
}

/// Returns true if the current-user Task Scheduler logon entry exists.
/// Never call on the UI thread (spawns `schtasks.exe`).
pub fn is_enabled() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Registers or removes the current-user logon trigger via Task Scheduler XML import.
/// Works from a standard (non-admin) session and preserves spaces in executable paths.
pub fn set_enabled(enable: bool) -> Result<(), String> {
    if !enable {
        let out = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Failed to run schtasks.exe: {e}"))?;
        // Also clean up any legacy task from before the rename to D-Dot Dock.
        let _ = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", LEGACY_TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if out.status.success() || !is_enabled() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }

    let exe = std::env::current_exe().map_err(|e| format!("Cannot resolve exe path: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let user_id = current_user_id();
    if user_id.is_empty() {
        return Err("Cannot determine current Windows user name.".into());
    }

    let xml = build_task_xml(&exe_str, &user_id);
    // Write UTF-16LE with BOM (required by schtasks /XML).
    let mut utf16_bytes = Vec::with_capacity(2 + xml.len() * 2);
    utf16_bytes.extend_from_slice(&0xFEFFu16.to_le_bytes());
    for unit in xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&unit.to_le_bytes());
    }

    let tmp_path =
        std::env::temp_dir().join(format!("d_dot_dock_task_{}.xml", std::process::id()));
    fs::write(&tmp_path, &utf16_bytes)
        .map_err(|e| format!("Failed to write temp task XML: {e}"))?;

    let tmp_str = tmp_path.to_string_lossy().into_owned();
    let out = Command::new("schtasks.exe")
        .args(["/Create", "/TN", TASK_NAME, "/XML", &tmp_str, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = fs::remove_file(&tmp_path);

    let out = out.map_err(|e| format!("Failed to run schtasks.exe: {e}"))?;
    if out.status.success() && is_enabled() {
        // Remove legacy task so sign-in never launches a duplicate/stale entry.
        let _ = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", LEGACY_TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(format!("Task Scheduler denied registration: {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_xml_preserves_spaces_and_required_settings() {
        let xml = build_task_xml(
            "C:\\Users\\Me\\Downloads\\D-Dot Dock\\d-dot-dock.exe",
            "PC\\Me",
        );
        assert!(
            xml.contains("<Command>C:\\Users\\Me\\Downloads\\D-Dot Dock\\d-dot-dock.exe</Command>")
        );
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<Priority>5</Priority>"));
        assert!(xml.contains("<Delay>PT0S</Delay>"));
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    }

    #[test]
    fn task_xml_escapes_special_chars() {
        let xml = build_task_xml("C:\\A & B\\dock.exe", "DOM\\user");
        assert!(xml.contains("<Command>C:\\A &amp; B\\dock.exe</Command>"));
    }
}
