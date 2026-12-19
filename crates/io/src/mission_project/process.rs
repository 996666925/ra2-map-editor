//! Shared path handling for external language toolchains.

use ra2_map_i18n::tr;
use std::path::{Path, PathBuf};
use std::{
    cell::RefCell,
    io::{self, Read, Seek},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// A task owns its cancellation signal and deadline, including nested compilers.
#[derive(Clone, Debug)]
pub struct TaskControl {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}
thread_local! {
    static CONTROL: RefCell<Option<TaskControl>> = const { RefCell::new(None) };
}
impl TaskControl {
    pub fn new(timeout: Duration) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + timeout,
        }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                tr!(scripting.extension_task_cancelled),
            ))
        } else if Instant::now() >= self.deadline {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                tr!(scripting.extension_task_deadline_exceeded),
            ))
        } else {
            Ok(())
        }
    }
    /// The scope restores the previous control even if the operation unwinds.
    pub fn run<T>(&self, run: impl FnOnce() -> T) -> T {
        struct Restore(Option<TaskControl>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CONTROL.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let _restore = Restore(CONTROL.with(|slot| slot.replace(Some(self.clone()))));
        run()
    }
}
pub(super) fn check() -> io::Result<()> {
    CONTROL.with(|slot| slot.borrow().as_ref().map_or(Ok(()), TaskControl::check))
}

/// Capture into anonymous files: compiler output cannot fill a pipe, and a child
/// inheriting stdout cannot hold a reader thread open after the compiler exits.
pub(super) fn output(command: &mut Command) -> io::Result<Output> {
    let control = CONTROL.with(|slot| slot.borrow().clone());
    let Some(control) = control else {
        return command.output();
    };
    control.check()?;
    const MAX_OUTPUT: u64 = 8 * 1024 * 1024;
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    let mut process = LiveProcess::spawn(command)?;
    let status = loop {
        control.check()?;
        if stdout.metadata()?.len() > MAX_OUTPUT || stderr.metadata()?.len() > MAX_OUTPUT {
            return Err(io::Error::other(tr!(scripting.compiler_stream_limit)));
        }
        if let Some(status) = process.child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(20));
    };
    // Reap every process owned by this command before reading frozen output.
    process.stop()?;
    control.check()?;
    fn read(file: &mut std::fs::File) -> io::Result<Vec<u8>> {
        file.rewind()?;
        let mut bytes = Vec::new();
        file.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_OUTPUT {
            return Err(io::Error::other(tr!(
                scripting.extension_compiler_output_exceeds_8_mi
            )));
        }
        Ok(bytes)
    }
    Ok(Output {
        status,
        stdout: read(&mut stdout)?,
        stderr: read(&mut stderr)?,
    })
}

struct LiveProcess {
    child: Child,
    stopped: bool,
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}
impl LiveProcess {
    fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::{
                io::{AsRawHandle, FromRawHandle, OwnedHandle},
                process::{ChildExt, CommandExt},
            };
            use windows_sys::Win32::System::{
                JobObjects::{
                    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                    SetInformationJobObject,
                },
                Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
            };
            let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = unsafe { OwnedHandle::from_raw_handle(raw) };
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if unsafe {
                SetInformationJobObject(
                    raw,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            // No compiler code runs until its process tree belongs to this job.
            let child = command
                .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
                .spawn()?;
            let process = Self {
                child,
                job,
                stopped: false,
            };
            if unsafe { AssignProcessToJobObject(raw, process.child.as_raw_handle()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if unsafe { ResumeThread(process.child.main_thread_handle().as_raw_handle()) } != 1 {
                return Err(io::Error::other(tr!(
                    scripting.cannot_resume_extension_compiler
                )));
            }
            Ok(process)
        }
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            Ok(Self {
                child: command.spawn()?,
                stopped: false,
            })
        }
    }
    fn stop(&mut self) -> io::Result<()> {
        if self.stopped {
            return Ok(());
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            if unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(
                    self.job.as_raw_handle(),
                    1,
                )
            } == 0
            {
                let error = io::Error::last_os_error();
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(error);
            }
        }
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // The still-owned child PID is the process group created at spawn.
            unsafe {
                kill(-(self.child.id() as i32), 9);
            }
        }
        let _ = self.child.kill();
        self.child.wait()?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::{
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
                QueryInformationJobObject,
            };
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION =
                    unsafe { std::mem::zeroed() };
                if unsafe {
                    QueryInformationJobObject(
                        self.job.as_raw_handle(),
                        JobObjectBasicAccountingInformation,
                        (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                        std::mem::size_of_val(&info) as u32,
                        std::ptr::null_mut(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                if info.ActiveProcesses == 0 {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        tr!(scripting.compiler_process_tree_did_not_exit),
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        self.stopped = true;
        Ok(())
    }
}
impl Drop for LiveProcess {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

// Normalize Windows verbatim prefixes for external tools. Keep Rust filesystem
// paths canonical and preserve non-Unicode path components.
pub(super) fn command_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let mut result = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", char::from(drive))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut result = PathBuf::from(r"\\");
                    result.push(server);
                    result.push(share);
                    result
                }
                _ => return path.to_owned(),
            };
            result.extend(components);
            return result;
        }
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_child() {
        let Ok(mode) = std::env::var("RA2_COMPILER_CONTROL_TEST") else {
            return;
        };
        if mode == "output" {
            use io::Write;
            io::stdout().write_all(&vec![b'x'; 1024 * 1024]).unwrap();
            io::stderr().write_all(&vec![b'y'; 1024 * 1024]).unwrap();
            return;
        }
        if mode == "parent" {
            let mut descendant = child_command("descendant").spawn().unwrap();
            std::fs::write(
                std::env::var_os("RA2_COMPILER_TEST_PID").unwrap(),
                descendant.id().to_string(),
            )
            .unwrap();
            let _ = descendant.wait();
        } else {
            thread::sleep(Duration::from_secs(30));
        }
    }

    fn child_command(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "mission_project::process::tests::compiler_child",
                "--nocapture",
            ])
            .env("RA2_COMPILER_CONTROL_TEST", mode);
        command
    }

    #[test]
    fn captures_both_large_streams_without_pipe_deadlock_and_restores_scope() {
        let control = TaskControl::new(Duration::from_secs(10));
        let result = control
            .run(|| output(&mut child_command("output")))
            .unwrap();
        assert!(result.status.success());
        assert!(result.stdout.len() >= 1024 * 1024);
        assert!(result.stderr.len() >= 1024 * 1024);
        assert!(CONTROL.with(|slot| slot.borrow().is_none()));
    }

    #[test]
    fn deadline_stops_a_running_compiler_and_another_command_can_run() {
        let control = TaskControl::new(Duration::from_millis(300));
        let started = Instant::now();
        let error = control
            .run(|| output(&mut child_command("descendant")))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
        let fresh = TaskControl::new(Duration::from_secs(10));
        assert!(
            fresh
                .run(|| output(&mut child_command("output")))
                .unwrap()
                .status
                .success()
        );
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_terminates_the_owned_compiler_descendants() {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::Threading::{OpenProcess, WaitForSingleObject},
        };
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("child.pid");
        let control = TaskControl::new(Duration::from_secs(10));
        let signal = control.clone();
        let watch = marker.clone();
        let monitor = thread::spawn(move || {
            let started = Instant::now();
            let pid = loop {
                if let Ok(text) = std::fs::read_to_string(&watch)
                    && let Ok(pid) = text.parse::<u32>()
                {
                    break pid;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(8),
                    "Compiler did not spawn its child"
                );
                thread::sleep(Duration::from_millis(10));
            };
            let raw = unsafe { OpenProcess(0x00100000, 0, pid) };
            assert!(!raw.is_null());
            let child = unsafe { OwnedHandle::from_raw_handle(raw) };
            signal.cancel();
            child
        });
        let mut command = child_command("parent");
        command.env("RA2_COMPILER_TEST_PID", marker);
        let error = control.run(|| output(&mut command)).unwrap_err();
        let child = monitor.join().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(
            unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) },
            WAIT_OBJECT_0
        );
    }

    #[cfg(windows)]
    #[test]
    fn command_paths_support_canonical_disks_unc_and_unicode() {
        for (input, expected) in [
            (
                r"\\?\C:\扩展 project\compile.mjs",
                r"C:\扩展 project\compile.mjs",
            ),
            (
                r"\\?\UNC\server\share\project\out.wasm",
                r"\\server\share\project\out.wasm",
            ),
            (r"C:\ordinary path\out.wasm", r"C:\ordinary path\out.wasm"),
        ] {
            assert_eq!(command_path(Path::new(input)), Path::new(expected));
        }
    }
}
