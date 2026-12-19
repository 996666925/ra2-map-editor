//! Identity and exit state for a child created by the editor.
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, process::Child};

/// Both newly spawned and recovered handles use the same identity and stop checks.
pub trait TrackedProcess {
    fn process_id(&self) -> u32;
    fn created_filetime(&self) -> Result<Option<u64>>;
    fn poll_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    fn terminate(&mut self) -> std::io::Result<()>;
}
impl TrackedProcess for Child {
    fn process_id(&self) -> u32 {
        self.id()
    }
    fn created_filetime(&self) -> Result<Option<u64>> {
        creation_time(self)
    }
    fn poll_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.try_wait()
    }
    fn terminate(&mut self) -> std::io::Result<()> {
        self.kill()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Runtime {
    pub launch_id: String,
    pub pid: u32,
    pub created_filetime: Option<u64>,
    pub folder: PathBuf,
    pub engine_path: PathBuf,
    pub engine_sha256: String,
    pub snapshot_sha256: String,
    #[serde(default)]
    pub input_paths: std::collections::BTreeSet<String>,
    pub phase: String,
    pub exit_code: Option<i32>,
    pub stop_requested: bool,
    pub last_error: Option<String>,
}
impl Runtime {
    pub fn captured(
        child: &Child,
        launch_id: String,
        folder: PathBuf,
        engine_path: PathBuf,
        engine_sha256: String,
        snapshot_sha256: String,
    ) -> Result<Self> {
        Ok(Self {
            launch_id,
            pid: child.id(),
            created_filetime: creation_time(child)?,
            folder,
            engine_path,
            engine_sha256,
            snapshot_sha256,
            input_paths: Default::default(),
            phase: "running".into(),
            exit_code: None,
            stop_requested: false,
            last_error: None,
        })
    }
    pub fn observe(&mut self, child: &mut impl TrackedProcess) {
        match child.poll_exit() {
            Ok(Some(exit)) => {
                self.phase = "exited".into();
                self.exit_code = exit.code();
                self.last_error = None;
            }
            Ok(None) => {}
            Err(error) => self.last_error = Some(error.to_string()),
        }
    }
    pub fn stop(&mut self, child: &mut impl TrackedProcess) -> Result<()> {
        ensure!(
            child.process_id() == self.pid && child.created_filetime()? == self.created_filetime,
            tr!(playtest.playtest_process_identity_changed)
        );
        self.observe(child);
        if self.phase != "exited" {
            child.terminate()?;
            self.stop_requested = true;
        }
        Ok(())
    }
}
#[cfg(windows)]
fn creation_time(child: &Child) -> Result<Option<u64>> {
    use std::os::windows::io::AsRawHandle;
    creation_time_handle(child.as_raw_handle())
}
#[cfg(windows)]
fn creation_time_handle(handle: std::os::windows::io::RawHandle) -> Result<Option<u64>> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    let mut created: FILETIME = unsafe { std::mem::zeroed() };
    let mut exited: FILETIME = unsafe { std::mem::zeroed() };
    let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
    let mut user: FILETIME = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    ensure!(
        ok != 0,
        tr!(
            playtest.read_playtest_process_creation_time_error,
            error = std::io::Error::last_os_error()
        )
    );
    Ok(Some(
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    ))
}
#[cfg(not(windows))]
fn creation_time(_child: &Child) -> Result<Option<u64>> {
    Ok(None)
}

#[cfg(windows)]
pub struct RecoveredProcess {
    handle: std::os::windows::io::OwnedHandle,
    pid: u32,
    can_stop: bool,
}
#[cfg(windows)]
pub enum Recovery {
    Running(RecoveredProcess),
    Exited { exit_code: Option<i32> },
    Missing,
}
#[cfg(windows)]
fn image_identity(path: &std::path::Path) -> String {
    let path = path.to_string_lossy().replace('/', "\\");
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}").to_lowercase()
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_lowercase()
    }
}
#[cfg(windows)]
impl RecoveredProcess {
    pub fn can_stop(&self) -> bool {
        self.can_stop
    }
    pub fn open(runtime: &Runtime) -> Result<Recovery> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
            QueryFullProcessImageNameW,
        };
        ensure!(
            runtime.pid > 0 && runtime.created_filetime.is_some(),
            tr!(playtest.recovery_requires_exact_pid_creation_time)
        );
        ensure!(
            runtime.engine_path.is_absolute(),
            tr!(playtest.recovery_requires_absolute_game_executable)
        );
        let mut can_stop = true;
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let mut raw = unsafe { OpenProcess(rights | PROCESS_TERMINATE, 0, runtime.pid) };
        if raw.is_null() && std::io::Error::last_os_error().raw_os_error() == Some(5) {
            can_stop = false;
            raw = unsafe { OpenProcess(rights, 0, runtime.pid) };
        }
        if raw.is_null() {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(87) {
                return Ok(Recovery::Missing);
            }
            return Err(error.into());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        ensure!(
            creation_time_handle(handle.as_raw_handle())? == runtime.created_filetime,
            tr!(playtest.recovered_pid_belongs_different_process)
        );
        let mut buffer = vec![0u16; 32768];
        let mut size = buffer.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut size)
        };
        ensure!(
            ok != 0,
            tr!(
                playtest.read_recovered_executable_path_error,
                error = std::io::Error::last_os_error()
            )
        );
        use std::os::windows::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..size as usize]));
        ensure!(
            image_identity(&path) == image_identity(&runtime.engine_path),
            tr!(playtest.recovered_process_executable_path_differs)
        );
        let mut process = Self {
            handle,
            pid: runtime.pid,
            can_stop,
        };
        Ok(match process.poll_exit()? {
            Some(exit) => Recovery::Exited {
                exit_code: exit.code(),
            },
            None => Recovery::Running(process),
        })
    }
}
#[cfg(windows)]
impl TrackedProcess for RecoveredProcess {
    fn process_id(&self) -> u32 {
        self.pid
    }
    fn created_filetime(&self) -> Result<Option<u64>> {
        use std::os::windows::io::AsRawHandle;
        creation_time_handle(self.handle.as_raw_handle())
    }
    fn poll_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        use std::os::windows::{io::AsRawHandle, process::ExitStatusExt};
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{GetExitCodeProcess, WaitForSingleObject},
        };
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                if unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) } == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(Some(std::process::ExitStatus::from_raw(code)))
            }
            _ => Err(std::io::Error::last_os_error()),
        }
    }
    fn terminate(&mut self) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        if !self.can_stop {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                tr!(playtest.recovered_process_handle_does_not_allow),
            ));
        }
        if unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(self.handle.as_raw_handle(), 1)
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    #[test]
    #[ignore = "Child fixture; invoked only by the owned-process test"]
    fn owned_child_fixture() {
        if std::env::var("RA2_PLAYTEST_PROCESS_FIXTURE").as_deref() != Ok("yes") {
            return;
        }
        if let Ok(code) = std::env::var("RA2_PLAYTEST_PROCESS_EXIT_CODE") {
            std::process::exit(code.parse().unwrap());
        }
        println!("owned playtest fixture");
        std::thread::sleep(Duration::from_secs(20));
    }
    #[test]
    fn observe_and_stop_use_the_owned_handle_and_keep_final_identity() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "playtest_runtime::tests::owned_child_fixture",
                "--ignored",
                "--nocapture",
            ])
            .env("RA2_PLAYTEST_PROCESS_FIXTURE", "yes")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().unwrap();
        let mut runtime = Runtime::captured(
            &child,
            "owned".into(),
            PathBuf::new(),
            PathBuf::new(),
            "engine".into(),
            "map".into(),
        )
        .unwrap();
        #[cfg(windows)]
        assert!(runtime.created_filetime.is_some());
        let before = runtime.clone();
        runtime.stop(&mut child).unwrap();
        let timer = Instant::now();
        while runtime.phase != "exited" {
            runtime.observe(&mut child);
            assert!(timer.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(runtime.stop_requested);
        assert_eq!(runtime.pid, before.pid);
        assert_eq!(runtime.created_filetime, before.created_filetime);
        runtime.stop(&mut child).unwrap();
        let mut foreign = runtime.clone();
        foreign.pid = foreign.pid.wrapping_add(1);
        assert!(foreign.stop(&mut child).is_err());
    }

    #[cfg(windows)]
    struct ChildGuard(Child);
    #[cfg(windows)]
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[cfg(windows)]
    fn recovery_fixture(exit: Option<i32>) -> (ChildGuard, Runtime) {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "playtest_runtime::tests::owned_child_fixture",
                "--ignored",
                "--nocapture",
            ])
            .env("RA2_PLAYTEST_PROCESS_FIXTURE", "yes")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000);
        if let Some(code) = exit {
            command.env("RA2_PLAYTEST_PROCESS_EXIT_CODE", code.to_string());
        }
        let child = ChildGuard(command.spawn().unwrap());
        let runtime = Runtime::captured(
            &child.0,
            "recover-owned".into(),
            std::env::temp_dir().canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap(),
            "engine".into(),
            "map".into(),
        )
        .unwrap();
        (child, runtime)
    }
    #[cfg(windows)]
    #[test]
    fn recovered_handle_requires_creation_time_and_executable_before_stopping_only_its_process() {
        let (mut child, mut runtime) = recovery_fixture(None);
        let mut mismatch = runtime.clone();
        mismatch.created_filetime = mismatch.created_filetime.map(|value| value + 1);
        assert!(RecoveredProcess::open(&mismatch).is_err());
        mismatch = runtime.clone();
        mismatch.engine_path = mismatch.engine_path.with_file_name("other.exe");
        assert!(RecoveredProcess::open(&mismatch).is_err());
        assert!(child.0.try_wait().unwrap().is_none());
        let Recovery::Running(mut recovered) = RecoveredProcess::open(&runtime).unwrap() else {
            panic!("Owned child is not running");
        };
        assert!(recovered.can_stop());
        runtime.stop(&mut recovered).unwrap();
        let timer = Instant::now();
        while runtime.phase != "exited" {
            runtime.observe(&mut recovered);
            assert!(timer.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(runtime.stop_requested);
        assert_eq!(runtime.exit_code, child.0.wait().unwrap().code());
        runtime.stop(&mut recovered).unwrap();
    }
    #[cfg(windows)]
    fn duplicate_read_handle(child: &Child) -> RecoveredProcess {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::DuplicateHandle,
            System::Threading::{
                GetCurrentProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            },
        };
        let mut raw = std::ptr::null_mut();
        let host = unsafe { GetCurrentProcess() };
        assert_ne!(
            unsafe {
                DuplicateHandle(
                    host,
                    child.as_raw_handle(),
                    host,
                    &mut raw,
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    0,
                )
            },
            0
        );
        RecoveredProcess {
            handle: unsafe { OwnedHandle::from_raw_handle(raw) },
            pid: child.id(),
            can_stop: false,
        }
    }
    #[cfg(windows)]
    #[test]
    fn query_only_handle_cannot_stop_and_exit_code_259_is_a_real_terminal_exit() {
        let (mut child, mut runtime) = recovery_fixture(None);
        let mut read = duplicate_read_handle(&child.0);
        assert!(runtime.stop(&mut read).is_err());
        assert!(!runtime.stop_requested && child.0.try_wait().unwrap().is_none());
        runtime.stop(&mut child.0).unwrap();
        child.0.wait().unwrap();
        let (mut exited_child, _) = recovery_fixture(Some(259));
        let mut read = duplicate_read_handle(&exited_child.0);
        assert_eq!(exited_child.0.wait().unwrap().code(), Some(259));
        assert_eq!(read.poll_exit().unwrap().unwrap().code(), Some(259));
    }
}
