use super::*;
use ra2_map_assets::building_activity_worker::MAX_REQUEST_BYTES;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::System::{
    JobObjects::{
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        QueryInformationJobObject,
    },
    Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

#[test]
fn pipe_response_cap_is_checked_at_the_length_header() {
    for kind in [
        PreviewWorkerKind::BuildingActivity,
        PreviewWorkerKind::Picture,
    ] {
        for response_limit in [1, 8, kind.response_limit() - 1, kind.response_limit()] {
            let request = PipeRequest {
                frame: Frame {
                    sequence: 1,
                    payload: b"probe".to_vec(),
                },
                response_limit,
            };
            // No sequence or body: for a sub-profile limit, a reader using the
            // profile cap instead would fail on the sequence, not the length.
            let mut output = io::Cursor::new(((response_limit + 1) as u32).to_le_bytes());
            let error = request
                .exchange(&mut io::sink(), &mut output, kind)
                .unwrap_err();
            assert!(
                error.to_string().contains("Invalid worker frame length"),
                "{error:#}"
            );
            assert_eq!(output.position(), 4);
        }
    }
}

#[test]
fn pipe_rejects_invalid_response_caps_before_writing() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    for kind in [
        PreviewWorkerKind::BuildingActivity,
        PreviewWorkerKind::Picture,
    ] {
        for response_limit in [0, kind.response_limit() + 1, usize::MAX] {
            let request = PipeRequest {
                frame: Frame {
                    sequence: 1,
                    payload: b"probe".to_vec(),
                },
                response_limit,
            };
            let mut input = Vec::new();
            let mut output = io::Cursor::new(Vec::<u8>::new());
            let error = request.exchange(&mut input, &mut output, kind).unwrap_err();
            assert!(error.to_string().contains("Invalid preview response limit"));
            assert!(input.is_empty());
            assert_eq!(output.position(), 0);
        }
    }
}

#[test]
fn pipe_accepts_each_requests_exact_response_cap() {
    for kind in [
        PreviewWorkerKind::BuildingActivity,
        PreviewWorkerKind::Picture,
    ] {
        for response_limit in [1, 32, 2] {
            let frame = Frame {
                sequence: 7,
                payload: vec![42; response_limit],
            };
            let mut response = Vec::new();
            write_frame(&mut response, &frame, kind.response_limit()).unwrap();
            let request = PipeRequest {
                frame: frame.clone(),
                response_limit,
            };
            let mut input = Vec::new();
            let reply = request
                .exchange(&mut input, &mut io::Cursor::new(response), kind)
                .unwrap();
            assert_eq!(reply, frame);
            assert_eq!(
                read_frame(&mut io::Cursor::new(input), kind.request_limit()).unwrap(),
                frame
            );
        }
    }
}

#[test]
fn pipe_writer_uses_the_selected_profiles_request_cap() {
    let building = PreviewWorkerKind::BuildingActivity;
    let picture = PreviewWorkerKind::Picture;
    assert!(building.request_limit() < picture.request_limit());
    let request = PipeRequest {
        frame: Frame {
            sequence: 1,
            payload: vec![1; building.request_limit() + 1],
        },
        response_limit: 1,
    };
    let mut response = Vec::new();
    let reply = Frame {
        sequence: 1,
        payload: vec![2],
    };
    write_frame(&mut response, &reply, 1).unwrap();
    let mut output = io::Cursor::new(response);
    let error = request
        .exchange(&mut io::sink(), &mut output, building)
        .unwrap_err();
    assert!(error.to_string().contains("Invalid worker frame length"));
    assert_eq!(output.position(), 0);
    assert_eq!(
        request
            .exchange(&mut io::sink(), &mut output, picture)
            .unwrap(),
        reply
    );

    drop(request);
    let oversized = PipeRequest {
        frame: Frame {
            sequence: 2,
            payload: vec![0; picture.request_limit() + 1],
        },
        response_limit: 1,
    };
    assert!(
        oversized
            .exchange(&mut io::sink(), &mut output, picture)
            .unwrap_err()
            .to_string()
            .contains("Invalid worker frame length")
    );
}

fn fixture() -> std::path::PathBuf {
    std::env::var_os("RA2_PREVIEW_PROCESS_FIXTURE").map(Into::into)
        .expect("build --example preview_process_fixture, set RA2_PREVIEW_PROCESS_FIXTURE and run this ignored test")
}
fn start(mode: &str, timeout: Duration) -> PreviewProcess {
    PreviewProcess::spawn(
        &fixture(),
        &[mode.into()],
        PreviewProcessLimits {
            memory_bytes: 128 * 1024 * 1024,
            request_timeout: timeout,
        },
    )
    .unwrap()
}
fn process_handle(p: &PreviewProcess) -> OwnedHandle {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, p.process_id().unwrap()) };
    assert!(!handle.is_null());
    unsafe { OwnedHandle::from_raw_handle(handle) }
}
fn assert_exited(handle: &OwnedHandle) {
    // WAIT_OBJECT_0: wait on the already-open handle, not a PID that might be reused.
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 1000) },
        0
    );
}

#[test]
#[ignore = "requires compiled preview_process_fixture; actual Windows process and memory limits"]
fn isolated_process_enforces_protocol_timeout_cancel_memory_and_cleanup() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let positive = tempfile::tempdir().unwrap();
    let marker = positive.path().join("descendant-positive");
    assert!(
        Command::new(fixture())
            .arg("descendant")
            .arg(&marker)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(std::fs::read(&marker).unwrap(), b"child-executed");
    let mut entry = start("startup-job", Duration::from_secs(5));
    assert_eq!(
        entry.exchange(b"probe".to_vec(), &|| false).unwrap(),
        b"in_job_at_entry=true"
    );
    drop(entry);
    for _ in 0..24 {
        let mut p = start("echo-exit", Duration::from_secs(5));
        assert_eq!(
            p.exchange(b"final-response".to_vec(), &|| false).unwrap(),
            b"final-response"
        );
    }
    let mut p = start("echo", Duration::from_secs(5));
    let handle = process_handle(&p);
    let live = p.process.as_ref().unwrap();
    // Win32 output/limit structure consists entirely of zero-valid integer fields.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    assert_ne!(
        unsafe {
            QueryInformationJobObject(
                live.live.job.raw(),
                JobObjectExtendedLimitInformation,
                (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(info.ProcessMemoryLimit, 128 * 1024 * 1024);
    assert_eq!(info.JobMemoryLimit, 128 * 1024 * 1024);
    assert_eq!(info.BasicLimitInformation.ActiveProcessLimit, 1);
    assert_ne!(
        info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        0
    );
    for n in 0..12 {
        let data = vec![n; 64 * 1024];
        assert_eq!(p.exchange(data.clone(), &|| false).unwrap(), data);
    }
    drop(p);
    assert_exited(&handle);

    for mode in ["wrong-sequence", "oversized", "truncated", "early-exit"] {
        let mut p = start(mode, Duration::from_secs(5));
        let handle = process_handle(&p);
        assert!(p.exchange(b"probe".to_vec(), &|| false).is_err(), "{mode}");
        assert!(p.process_id().is_none(), "{mode}");
        assert_exited(&handle);
        assert!(p.exchange(b"retry".to_vec(), &|| false).is_err());
    }
    let mut p = start("hang", Duration::from_millis(150));
    let handle = process_handle(&p);
    let started = Instant::now();
    assert!(
        p.exchange(b"probe".to_vec(), &|| false)
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_exited(&handle);

    for mode in ["hang", "blocked-write"] {
        let mut p = start(mode, Duration::from_secs(5));
        let handle = process_handle(&p);
        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = cancel.clone();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            trigger.store(true, Ordering::Release);
        });
        let started = Instant::now();
        assert!(
            p.exchange(vec![1; MAX_REQUEST_BYTES], &|| cancel
                .load(Ordering::Acquire))
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
        assert!(started.elapsed() < Duration::from_secs(3), "{mode}");
        thread.join().unwrap();
        assert_exited(&handle);
    }
    for data in [vec![], vec![0; MAX_REQUEST_BYTES + 1]] {
        let mut p = start("echo", Duration::from_secs(5));
        let handle = process_handle(&p);
        assert!(p.exchange(data, &|| false).is_err());
        assert_exited(&handle);
    }
    let mut p = start("echo", Duration::from_secs(5));
    let handle = process_handle(&p);
    assert!(p.exchange(b"probe".to_vec(), &|| true).is_err());
    assert_exited(&handle);

    let mut p = start("cache", Duration::from_secs(5));
    let handle = process_handle(&p);
    let cache = p
        .process
        .as_ref()
        .unwrap()
        .cache
        .as_ref()
        .unwrap()
        .path()
        .to_owned();
    assert_eq!(
        p.exchange(b"probe".to_vec(), &|| false).unwrap(),
        b"written"
    );
    assert!(cache.join(".building-test/partial").is_file());
    drop(p);
    assert_exited(&handle);
    assert!(
        !cache.exists(),
        "partial worker caches must not survive forced termination"
    );

    let mut p = start("memory", Duration::from_secs(10));
    let handle = process_handle(&p);
    let response = String::from_utf8(p.exchange(b"probe".to_vec(), &|| false).unwrap()).unwrap();
    assert!(
        response.starts_with("limited=true,allocated="),
        "{response}"
    );
    let allocated: usize = response.rsplit('=').next().unwrap().parse().unwrap();
    assert!(allocated < 128 * 1024 * 1024);
    drop(p);
    assert_exited(&handle);

    let mut p = start("spawn-child", Duration::from_secs(5));
    let result = String::from_utf8(p.exchange(b"probe".to_vec(), &|| false).unwrap()).unwrap();
    // The same descendant succeeds above, while the one-process Job prevents
    // its entry marker here. Preserve the real OS status for diagnostic review.
    assert!(result.starts_with("ran=false,"), "{result}");
    eprintln!("one-process job descendant outcome: {result}");
    let live = p.process.as_ref().unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        // Win32 output/limit structure consists entirely of zero-valid integer fields.
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        assert_ne!(
            unsafe {
                QueryInformationJobObject(
                    live.live.job.raw(),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        // CreateProcess has already returned ERROR_NOT_ENOUGH_QUOTA without
        // executing the descendant marker. Windows can still be retiring that
        // rejected process from the Job accounting table at this instant.
        if info.ActiveProcesses <= 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Rejected descendant did not leave the Job: active={}, total={}, terminated={}",
            info.ActiveProcesses,
            info.TotalProcesses,
            info.TotalTerminatedProcesses
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires compiled preview_process_fixture; actual Windows process and pipe limits"]
fn isolated_process_enforces_per_request_caps_for_both_profiles() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    for kind in [
        PreviewWorkerKind::BuildingActivity,
        PreviewWorkerKind::Picture,
    ] {
        let start_profile = || {
            let mut command = Command::new(fixture());
            command.arg("echo");
            PreviewProcess::spawn_command(
                command,
                kind,
                PreviewProcessLimits {
                    memory_bytes: 128 * 1024 * 1024,
                    request_timeout: Duration::from_secs(5),
                },
            )
            .unwrap()
        };
        let mut p = start_profile();
        let handle = process_handle(&p);
        let pid = p.process_id();
        for (index, response_limit) in [1, 32, 2].into_iter().enumerate() {
            let data = vec![42; response_limit];
            assert_eq!(
                p.exchange_limited(data.clone(), response_limit, &|| false)
                    .unwrap(),
                data
            );
            assert_eq!(p.process_id(), pid);
            assert_eq!(p.sequence, index as u64 + 1);
        }
        assert_eq!(
            p.exchange(b"default".to_vec(), &|| false).unwrap(),
            b"default"
        );
        assert_eq!(p.sequence, 4);
        let error = p
            .exchange_limited(b"four".to_vec(), 3, &|| false)
            .unwrap_err();
        assert!(
            error.to_string().contains("Invalid worker frame length"),
            "{error:#}"
        );
        assert!(p.process_id().is_none());
        assert_exited(&handle);
        assert!(p.exchange(b"retry".to_vec(), &|| false).is_err());

        for response_limit in [0, kind.response_limit() + 1, usize::MAX] {
            let mut p = start_profile();
            let handle = process_handle(&p);
            let error = p
                .exchange_limited(b"probe".to_vec(), response_limit, &|| false)
                .unwrap_err();
            assert!(error.to_string().contains("Invalid preview response limit"));
            assert_eq!(p.sequence, 0);
            assert!(p.process_id().is_none());
            assert_exited(&handle);
        }
    }
}
