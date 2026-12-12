use super::{PreviewProcessLimits, PreviewWorkerKind};
use anyhow::{Context, Result, bail, ensure};
use ra2_map_assets::building_activity_worker::{Frame, read_frame, write_frame};
use std::path::Path;
use std::{
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
        },
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
    },
};

struct Job(OwnedHandle);
impl Job {
    fn new(memory_bytes: usize) -> Result<Self> {
        // Unnamed, non-inheritable job; its sole owner is this host.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        ensure!(
            !raw.is_null(),
            "Create preview job: {}",
            io::Error::last_os_error()
        );
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        // Win32 output/limit structure consists entirely of zero-valid integer fields.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_JOB_MEMORY;
        info.BasicLimitInformation.ActiveProcessLimit = 1;
        info.ProcessMemoryLimit = memory_bytes;
        info.JobMemoryLimit = memory_bytes;
        let ok = unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        };
        ensure!(
            ok != 0,
            "Set preview job limits: {}",
            io::Error::last_os_error()
        );
        Ok(job)
    }
    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }
    fn assign(&self, child: &Child) -> Result<()> {
        let ok = unsafe { AssignProcessToJobObject(self.raw(), child.as_raw_handle()) };
        ensure!(
            ok != 0,
            "Assign preview worker to job: {}",
            io::Error::last_os_error()
        );
        Ok(())
    }
    fn terminate(&self) {
        // Drop also closes the kill-on-close handle. Kill here before joining
        // pipe threads so a child blocked in read/write always yields EOF.
        unsafe {
            TerminateJobObject(self.raw(), 1);
        }
    }
}
struct LiveChild {
    child: Child,
    job: Job,
}
impl LiveChild {
    fn terminate(&mut self) {
        self.job.terminate();
        // This fallback covers assignment failure as well (not yet in job).
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Drop for LiveChild {
    fn drop(&mut self) {
        self.terminate();
    }
}
/// The response cap travels with its frame, never as shared mutable state.
struct PipeRequest {
    frame: Frame,
    response_limit: usize,
}
impl PipeRequest {
    fn exchange(
        &self,
        input: &mut impl io::Write,
        output: &mut impl io::Read,
        kind: PreviewWorkerKind,
    ) -> Result<Frame> {
        kind.validate_response_limit(self.response_limit)?;
        write_frame(input, &self.frame, kind.request_limit())?;
        // read_frame checks this cap before reading/reserving the payload.
        read_frame(output, self.response_limit)
    }
}

struct ProcessResources {
    live: LiveChild,
    requests: Option<SyncSender<PipeRequest>>,
    replies: Receiver<std::result::Result<Frame, String>>,
    io_thread: Option<JoinHandle<()>>,
    // Dropped after termination and pipe join, never while an engine mapping lives.
    cache: Option<tempfile::TempDir>,
}
impl Drop for ProcessResources {
    fn drop(&mut self) {
        self.live.terminate();
        self.requests.take();
        if let Some(thread) = self.io_thread.take() {
            let _ = thread.join();
        }
        if let Some(cache) = self.cache.take() {
            let path = cache.path().to_owned();
            if let Err(error) = cache.close() {
                log::warn!(
                    "Failed to remove private preview cache {}: {error}",
                    path.display()
                );
            }
        }
    }
}

/// One persistent child, one in-flight round trip and bounded pipe buffers.
/// An I/O/protocol failure, cancellation or timeout permanently poisons it;
/// callers must create a fresh process rather than consuming an old reply.
pub struct PreviewProcess {
    process: Option<ProcessResources>,
    limits: PreviewProcessLimits,
    kind: PreviewWorkerKind,
    sequence: u64,
}
impl PreviewProcess {
    pub fn start(editor: &Path, limits: PreviewProcessLimits) -> Result<Self> {
        Self::start_for_worker(editor, PreviewWorkerKind::BuildingActivity, limits)
    }
    /// Start a trusted worker using only its fixed profile flag.
    pub fn start_for_worker(
        editor: &Path,
        kind: PreviewWorkerKind,
        limits: PreviewProcessLimits,
    ) -> Result<Self> {
        let mut command = Command::new(editor);
        command.arg(kind.cli_flag());
        Self::spawn_command(command, kind, limits)
    }
    // Preserve the existing private fixture API, not a public arbitrary-argv launcher.
    #[cfg(test)]
    fn spawn(
        executable: &Path,
        args: &[std::ffi::OsString],
        limits: PreviewProcessLimits,
    ) -> Result<Self> {
        let mut command = Command::new(executable);
        command.args(args);
        Self::spawn_command(command, PreviewWorkerKind::BuildingActivity, limits)
    }
    fn spawn_command(
        mut command: Command,
        kind: PreviewWorkerKind,
        limits: PreviewProcessLimits,
    ) -> Result<Self> {
        let limits = limits.validate()?;
        let job = Job::new(limits.memory_bytes)?;
        let cache = tempfile::Builder::new()
            .prefix("ra2-preview-worker-")
            .tempdir()
            .context("Create private preview worker cache")?;
        let child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .env("RA2_EDITOR_PREVIEW_WORKER_CACHE", cache.path())
            .env("TMP", cache.path())
            .env("TEMP", cache.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Never let a full logging pipe deadlock a protocol transaction.
            .stderr(Stdio::null())
            .spawn()
            .context("Start isolated preview worker")?;
        let mut live = LiveChild { child, job };
        live.job.assign(&live.child)?;
        // Rust 1.100 retains the primary-thread handle, so no thread discovery
        // or undocumented process-resume API is needed. No child user code can
        // run until the OS memory/process limits are in place.
        let previous = unsafe { ResumeThread(live.child.main_thread_handle().as_raw_handle()) };
        ensure!(
            previous != u32::MAX,
            "Resume preview worker: {}",
            io::Error::last_os_error()
        );
        ensure!(
            previous == 1,
            "Unexpected preview worker suspend count: {previous}"
        );
        let mut input = live.child.stdin.take().context("Worker stdin missing")?;
        let mut output = live.child.stdout.take().context("Worker stdout missing")?;
        let (requests, commands) = mpsc::sync_channel::<PipeRequest>(1);
        let (results, replies) = mpsc::sync_channel(1);
        let io_thread = thread::Builder::new()
            .name("preview-process-pipes".into())
            .spawn(move || {
                while let Ok(request) = commands.recv() {
                    let result = request
                        .exchange(&mut input, &mut output, kind)
                        .map_err(|error| format!("{error:#}"));
                    let failed = result.is_err();
                    if results.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .context("Start preview pipe thread")?;
        Ok(Self {
            process: Some(ProcessResources {
                live,
                requests: Some(requests),
                replies,
                io_thread: Some(io_thread),
                cache: Some(cache),
            }),
            limits,
            kind,
            sequence: 0,
        })
    }
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref().map(|p| p.live.child.id())
    }
    pub fn exchange(&mut self, payload: Vec<u8>, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        self.exchange_limited(payload, self.kind.response_limit(), cancelled)
    }
    /// Bound this response before the pipe reader reserves its payload.
    /// The limit must be positive and no larger than the worker profile cap.
    /// Any error, including an invalid limit, permanently closes the session.
    pub fn exchange_limited(
        &mut self,
        payload: Vec<u8>,
        response_limit: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        let result = self.exchange_inner(payload, response_limit, cancelled);
        if result.is_err() {
            // Includes invalid requests or caps: no session can survive with
            // ambiguous state or a partially consumed response.
            self.process.take();
        }
        result
    }
    fn exchange_inner(
        &mut self,
        payload: Vec<u8>,
        response_limit: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        ensure!(!cancelled(), "Preview request cancelled");
        self.kind.validate_response_limit(response_limit)?;
        ensure!(
            !payload.is_empty() && payload.len() <= self.kind.request_limit(),
            "Invalid preview request size"
        );
        let process = self
            .process
            .as_mut()
            .context("Preview worker has been closed")?;
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("Preview sequence exhausted")?;
        process
            .requests
            .as_ref()
            .context("Preview pipe closed")?
            .try_send(PipeRequest {
                frame: Frame {
                    sequence: self.sequence,
                    payload,
                },
                response_limit,
            })
            .context("Send preview request")?;
        let started = Instant::now();
        loop {
            ensure!(!cancelled(), "Preview request cancelled");
            let remaining = self
                .limits
                .request_timeout
                .saturating_sub(started.elapsed());
            ensure!(!remaining.is_zero(), "Preview worker request timed out");
            match process
                .replies
                .recv_timeout(remaining.min(Duration::from_millis(10)))
            {
                Ok(Ok(reply)) => {
                    ensure!(!cancelled(), "Preview request cancelled");
                    ensure!(
                        started.elapsed() <= self.limits.request_timeout,
                        "Preview worker request timed out"
                    );
                    ensure!(
                        reply.sequence == self.sequence,
                        "Preview response sequence mismatch"
                    );
                    return Ok(reply.payload);
                }
                Ok(Err(error)) => bail!("Preview worker protocol failed: {error}"),
                Err(RecvTimeoutError::Disconnected) => bail!("Preview worker pipe disconnected"),
                // Child exit does not imply that its last bytes have reached
                // this channel. Let the pipe reader deliver a final frame/EOF,
                // still bounded by the original deadline and cancellation.
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
