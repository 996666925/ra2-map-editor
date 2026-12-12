//! Adversarial trusted child for `preview_process` host regression tests.
//! Build this example explicitly before running the ignored OS integration test.
use anyhow::{Result, bail};
use ra2_map_assets::building_activity_worker::{
    Frame, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, read_frame, write_frame,
};
use std::{
    io::{self, Write},
    time::Duration,
};

fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "descendant" {
        let marker = std::env::args_os().nth(2).expect("descendant marker");
        std::fs::write(marker, b"child-executed")?;
        return Ok(());
    }
    #[cfg(windows)]
    let in_job_at_entry = {
        use windows_sys::Win32::System::{
            JobObjects::IsProcessInJob, Threading::GetCurrentProcess,
        };
        let mut in_job = 0;
        anyhow::ensure!(
            unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut in_job) } != 0,
            "IsProcessInJob"
        );
        in_job != 0
    };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    if mode == "blocked-write" {
        // Never consume stdin; exercise parent cancellation while its pipe writer blocks.
        std::thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    let request = read_frame(&mut input, MAX_REQUEST_BYTES)?;
    match mode.as_str() {
        "echo" => {
            write_frame(&mut output, &request, MAX_RESPONSE_BYTES)?;
            loop {
                let next = read_frame(&mut input, MAX_REQUEST_BYTES)?;
                write_frame(&mut output, &next, MAX_RESPONSE_BYTES)?;
            }
        }
        "echo-exit" => write_frame(&mut output, &request, MAX_RESPONSE_BYTES)?,
        #[cfg(windows)]
        "startup-job" => write_frame(
            &mut output,
            &Frame {
                sequence: request.sequence,
                payload: format!("in_job_at_entry={in_job_at_entry}").into_bytes(),
            },
            MAX_RESPONSE_BYTES,
        )?,
        "hang" => std::thread::sleep(Duration::from_secs(60)),
        "cache" => {
            let cache = std::path::PathBuf::from(
                std::env::var_os("RA2_EDITOR_PREVIEW_WORKER_CACHE").unwrap(),
            );
            std::fs::create_dir(cache.join(".building-test"))?;
            std::fs::write(cache.join(".building-test/partial"), b"unfinished")?;
            write_frame(
                &mut output,
                &Frame {
                    sequence: request.sequence,
                    payload: b"written".to_vec(),
                },
                MAX_RESPONSE_BYTES,
            )?;
            std::thread::sleep(Duration::from_secs(60));
        }
        "early-exit" => (),
        "wrong-sequence" => write_frame(
            &mut output,
            &Frame {
                sequence: request.sequence + 1,
                payload: b"wrong".to_vec(),
            },
            MAX_RESPONSE_BYTES,
        )?,
        "oversized" => {
            output.write_all(&u32::MAX.to_le_bytes())?;
            output.flush()?;
            std::thread::sleep(Duration::from_secs(60));
        }
        "truncated" => {
            output.write_all(&100u32.to_le_bytes())?;
            output.write_all(&request.sequence.to_le_bytes())?;
            output.write_all(b"short")?;
        }
        "memory" => {
            let mut blocks = Vec::with_capacity(32);
            let mut allocated = 0usize;
            let mut limited = false;
            while allocated < 256 * 1024 * 1024 {
                let mut block = Vec::<u8>::new();
                if block.try_reserve_exact(8 * 1024 * 1024).is_err() {
                    limited = true;
                    break;
                }
                block.resize(8 * 1024 * 1024, 0x5a);
                allocated += block.len();
                blocks.push(block);
            }
            write_frame(
                &mut output,
                &Frame {
                    sequence: request.sequence,
                    payload: format!("limited={limited},allocated={allocated}").into_bytes(),
                },
                MAX_RESPONSE_BYTES,
            )?;
            // Retain the pages until acknowledgement/kill, not an optimizer-only allocation.
            let _ = read_frame(&mut input, MAX_REQUEST_BYTES);
            std::hint::black_box(blocks);
        }
        "spawn-child" => {
            let mut command = std::process::Command::new(std::env::current_exe()?);
            let cache = std::path::PathBuf::from(
                std::env::var_os("RA2_EDITOR_PREVIEW_WORKER_CACHE").unwrap(),
            );
            let marker = cache.join("descendant-ran");
            command
                .arg("descendant")
                .arg(&marker)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            let status = command.status();
            let outcome = match status {
                Ok(status) => format!("exit={status}"),
                Err(error) => format!("os_error={:?}", error.raw_os_error()),
            };
            let ran = marker.exists();
            write_frame(
                &mut output,
                &Frame {
                    sequence: request.sequence,
                    payload: format!("ran={ran},{outcome}").into_bytes(),
                },
                MAX_RESPONSE_BYTES,
            )?;
        }
        _ => bail!("Unknown fixture mode"),
    }
    Ok(())
}
