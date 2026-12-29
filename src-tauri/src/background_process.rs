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
}
