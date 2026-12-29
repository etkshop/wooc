//! Shared launcher for non-interactive CLI helpers.
//! Explicit GUI actions (external document viewers) must not use this helper.
use std::{ffi::OsStr, process::Command};

pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    let cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Win32 CREATE_NO_WINDOW: run console applications without allocating
        // a console. Piped stdin/stdout/stderr, exit status and timeouts remain intact.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = cmd;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        cmd
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn background_command_preserves_captured_output() {
        #[cfg(target_os = "windows")]
        let output = super::command(std::env::var_os("COMSPEC").expect("Windows command interpreter"))
            .args(["/D", "/C", "echo barabachka-background-test"])
            .output()
            .unwrap();
        #[cfg(not(target_os = "windows"))]
        let output = super::command("/bin/echo")
            .arg("barabachka-background-test")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "barabachka-background-test");
    }
    #[cfg(target_os = "windows")]
    #[test]
    fn powershell_background_process_has_no_console() {
        let root = std::env::var_os("SystemRoot").expect("Windows system root");
        let powershell = std::path::PathBuf::from(root)
            .join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        // Test the launch flag itself, not PowerShell's own window-hiding option.
        let script = r#"$ErrorActionPreference='Stop'; Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class BarabachkaConsoleProbe { [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow(); }'; if ([BarabachkaConsoleProbe]::GetConsoleWindow() -ne [IntPtr]::Zero) { exit 1 }; Write-Output 'no-console'"#;
        let output = super::command(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output().expect("launch PowerShell");
        assert!(output.status.success(), "console probe: {}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "no-console");
    }

}
