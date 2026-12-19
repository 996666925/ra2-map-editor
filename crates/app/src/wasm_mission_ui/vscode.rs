//! Launch the desktop editor directly; egui's OpenUrl goes through the browser backend.

use crate::i18n::tr;
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(super) fn open_project(project: &Path) -> Result<()> {
    let mut command = project_command(project, candidates())?;
    let mut child = command
        .spawn()
        .context(tr!(scripting.could_not_start_vs_code))?;
    // Do not block the UI, and reap the launcher when it exits (also on Unix).
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn project_command(project: &Path, candidates: Vec<PathBuf>) -> Result<Command> {
    ensure!(
        project.is_dir(),
        tr!(scripting.extension_project_directory_no_longer_exists)
    );
    let project =
        std::path::absolute(project).context(tr!(scripting.could_not_resolve_extension_project))?;
    let executable = candidates
        .into_iter()
        .find(|path| path.is_file())
        .context(tr!(scripting.vs_code_not_found_install_vs))?;
    let mut command = Command::new(executable);
    command
        .arg("--new-window")
        .arg(&project)
        .current_dir(&project)
        .env_remove("ELECTRON_RUN_AS_NODE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no extra console.
    }
    Ok(command)
}

fn candidates() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(windows)]
    {
        windows_candidates(
            std::env::split_paths(&path),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from),
        )
    }
    #[cfg(not(windows))]
    {
        let mut paths: Vec<_> = std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join("code"))
            .collect();
        #[cfg(target_os = "macos")]
        {
            let bundle = "Visual Studio Code.app/Contents/Resources/app/bin/code";
            if let Some(home) = std::env::var_os("HOME") {
                paths.push(PathBuf::from(home).join("Applications").join(bundle));
            }
            paths.push(Path::new("/Applications").join(bundle));
        }
        // Also cover graphical sessions with a minimal PATH on Linux.
        paths.extend(["/usr/local/bin/code", "/usr/bin/code"].map(PathBuf::from));
        paths
    }
}

#[cfg(windows)]
fn windows_candidates(
    path: impl Iterator<Item = PathBuf>,
    local: Option<PathBuf>,
    program_files: impl Iterator<Item = PathBuf>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for directory in path.filter(|directory| directory.is_absolute()) {
        paths.push(directory.join("Code.exe"));
        // The installer adds bin/code.cmd to PATH, not the Code.exe directory.
        // Launch the adjacent executable, never cmd.exe or the batch wrapper.
        if directory.join("code.cmd").is_file()
            && let Some(root) = directory.parent()
        {
            paths.push(root.join("Code.exe"));
        }
    }
    if let Some(local) = local {
        paths.push(local.join("Programs/Microsoft VS Code/Code.exe"));
    }
    paths.extend(program_files.map(|root| root.join("Microsoft VS Code/Code.exe")));
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launches_the_executable_with_the_project_as_one_literal_argument() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("中文 project & %PATH% #100");
        std::fs::create_dir(&project).unwrap();
        let exe = root.path().join("Code.exe");
        std::fs::write(&exe, []).unwrap();
        let command =
            project_command(&project, vec![root.path().join("missing.exe"), exe.clone()]).unwrap();
        assert_eq!(command.get_program(), exe.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [std::ffi::OsStr::new("--new-window"), project.as_os_str()]
        );
        assert_eq!(command.get_current_dir(), Some(project.as_path()));
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == "ELECTRON_RUN_AS_NODE" && value.is_none())
        );
    }

    #[test]
    fn missing_project_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        assert!(project_command(&root.path().join("missing"), Vec::new()).is_err());
    }

    #[test]
    fn missing_vscode_is_an_error_not_a_browser_fallback() {
        let root = tempfile::tempdir().unwrap();
        for (language, expected) in [
            (crate::i18n::Language::Chinese, "未找到 VS Code"),
            (crate::i18n::Language::English, "VS Code was not found"),
        ] {
            let _language = crate::i18n::enter(language);
            let error =
                project_command(root.path(), vec![root.path().join("missing.exe")]).unwrap_err();
            assert!(error.to_string().contains(expected));
        }
    }

    #[cfg(windows)]
    #[test]
    fn finds_code_next_to_the_path_batch_wrapper() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("custom VS Code/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("code.cmd"), []).unwrap();
        let exe = bin.parent().unwrap().join("Code.exe");
        std::fs::write(&exe, []).unwrap();
        let paths = windows_candidates([bin].into_iter(), None, std::iter::empty());
        assert_eq!(
            project_command(root.path(), paths).unwrap().get_program(),
            exe.as_os_str()
        );
    }

    #[cfg(windows)]
    #[test]
    fn finds_user_and_system_installs_without_path() {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("Local");
        let system = root.path().join("Program Files");
        for exe in [
            local.join("Programs/Microsoft VS Code/Code.exe"),
            system.join("Microsoft VS Code/Code.exe"),
        ] {
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, []).unwrap();
            let paths = windows_candidates(
                std::iter::empty(),
                Some(local.clone()),
                [system.clone()].into_iter(),
            );
            assert_eq!(
                project_command(root.path(), paths).unwrap().get_program(),
                exe.as_os_str()
            );
            std::fs::remove_file(exe).unwrap();
        }
    }

    #[test]
    #[ignore = "launches a real VS Code window; set RA2_VSCODE_SMOKE_PROJECT to a project directory"]
    fn launch_installed_vscode() {
        let project = std::env::var_os("RA2_VSCODE_SMOKE_PROJECT")
            .expect("Set RA2_VSCODE_SMOKE_PROJECT before running this manual smoke test");
        open_project(Path::new(&project)).unwrap();
    }
}
