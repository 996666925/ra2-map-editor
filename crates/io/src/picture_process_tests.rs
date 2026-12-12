use super::*;
use ra2_map_assets::preview::PreviewLimits;

#[test]
fn reply_identity_must_match_open_and_sample() {
    let h = Header {
        size: [2, 1],
        frames: 2,
    };
    assert_eq!(
        validate_open(
            Response::Opened {
                token: 7,
                header: h
            },
            7
        )
        .unwrap(),
        h
    );
    assert!(
        validate_open(
            Response::Opened {
                token: 8,
                header: h
            },
            7
        )
        .is_err()
    );
    let image = |token, header, index| Response::Image {
        token,
        header,
        index,
        delay_ms: Some(0),
        embedded_palette: false,
        rgba: vec![0; 8],
    };
    assert!(validate_open(image(7, h, 0), 7).is_err());
    assert!(validate_sample(image(7, h, 1), 7, h, 1).is_ok());
    assert!(validate_sample(image(8, h, 1), 7, h, 1).is_err());
    assert!(validate_sample(image(7, h, 0), 7, h, 1).is_err());
    assert!(validate_sample(image(7, Header { size: [1, 2], ..h }, 1), 7, h, 1).is_err());
    assert!(
        validate_sample(
            Response::Error {
                token: 7,
                message: "failed".into()
            },
            7,
            h,
            1
        )
        .is_err()
    );
}

#[test]
fn factory_reports_explicit_child_budget_not_host_cache() {
    let factory = PictureProcessFactory::current_editor().unwrap();
    assert_eq!(factory.memory_limit_bytes(), 256 << 20);
    assert_eq!(PreviewLimits::default().max_cached_bytes, 128 << 20);
    assert_eq!(PreviewWorkerKind::Picture.cli_flag(), wire::CLI_FLAG);
    assert_eq!(
        PreviewWorkerKind::Picture.request_limit(),
        wire::MAX_REQUEST_BYTES
    );
    assert_eq!(
        PreviewWorkerKind::Picture.response_limit(),
        wire::MAX_RESPONSE_BYTES
    );
}

#[cfg(windows)]
fn editor() -> PathBuf {
    let path = std::env::var_os("RA2_EDITOR_PICTURE_WORKER_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/ra2-map-editor.exe")
        });
    assert!(
        path.is_file(),
        "build the current editor first: {}",
        path.display()
    );
    path
}

#[cfg(windows)]
struct ChildHandle(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl ChildHandle {
    fn capture(p: &PictureProcess) -> Self {
        use windows_sys::Win32::System::Threading::OpenProcess;
        // Retain the process object before termination so PID reuse cannot turn
        // an exit assertion into an observation of an unrelated process.
        let h = unsafe { OpenProcess(0x00100000, 0, p.process_id().unwrap()) };
        assert!(!h.is_null());
        Self(h)
    }
    fn assert_exited(&self) {
        assert_eq!(
            unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(self.0, 5000) },
            0
        );
    }
}
#[cfg(windows)]
impl Drop for ChildHandle {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires current editor executable; real Picture child, Job and pipes"]
fn real_picture_child_preserves_frames_masks_backwards_and_poisoning() {
    use vera20k_core::assets::picture_file::{encode_timed_frames, test_webp};
    let frames = [
        vec![7, 23, 91, 255, 2, 3, 4, 255],
        vec![100, 50, 20, 128, 9, 11, 13, 255],
    ];
    let main = test_webp(
        [2, 1],
        &[
            ([0, 0, 2, 1], 2, frames[0].clone()),
            ([0, 0, 2, 1], 2, frames[1].clone()),
        ],
    );
    let mask = encode_timed_frames(
        2,
        1,
        &[
            vec![19, 27, 88, 255, 9, 8, 7, 255],
            vec![120, 30, 4, 255, 99, 98, 97, 255],
        ],
        &[0, 43],
    )
    .unwrap();
    let limits = Limits::from(PreviewLimits::default());
    let mut p = PictureProcess::start(
        &editor(),
        PreviewProcessLimits {
            memory_bytes: DEFAULT_PICTURE_MEMORY_BYTES,
            request_timeout: Duration::from_secs(15),
        },
        &main,
        Some(&mask),
        limits,
        &|| false,
    )
    .unwrap();
    let handle = ChildHandle::capture(&p);
    let pid = p.process_id();
    for index in [0, 1, 0, 1, 1, 0] {
        let frame = p.sample(index, PictureView::Color, &|| false).unwrap();
        assert_eq!(
            frame.header,
            Header {
                size: [2, 1],
                frames: 2
            }
        );
        assert_eq!(frame.rgba, frames[index]);
        assert_eq!(frame.index, index);
        assert_eq!(frame.delay_ms, Some(100));
        assert_eq!(p.process_id(), pid);
    }
    assert_eq!(
        p.sample(0, PictureView::MaskRed, &|| false).unwrap().rgba,
        [19, 19, 19, 255, 9, 9, 9, 255]
    );
    assert_eq!(
        p.sample(1, PictureView::MaskBlue, &|| false).unwrap().rgba,
        [4, 4, 4, 255, 97, 97, 97, 255]
    );
    assert!(p.sample(0, PictureView::Color, &|| true).is_err());
    assert!(p.process_id().is_none());
    handle.assert_exited();
    assert!(p.sample(0, PictureView::Color, &|| false).is_err());
    let mut next = PictureProcess::start(
        &editor(),
        PreviewProcessLimits::default(),
        &main,
        None,
        limits,
        &|| false,
    )
    .unwrap();
    let next_handle = ChildHandle::capture(&next);
    assert!(next.sample(9, PictureView::Color, &|| false).is_err());
    assert!(next.process_id().is_none());
    next_handle.assert_exited();
}

#[cfg(windows)]
#[test]
#[ignore = "requires current editor executable; actual large Picture decode under 64 MiB Job"]
fn real_picture_decode_cannot_escape_child_memory_limit_and_host_recovers() {
    use vera20k_core::assets::picture_file::test_webp;
    let main = test_webp(
        [4096, 4096],
        &[([0, 0, 4096, 4096], 0, [20, 30, 40, 255].repeat(4096 * 4096))],
    );
    let limits = Limits {
        max_cached_bytes: 512 << 20,
        max_pixels: 16 << 20,
        ..Limits::from(PreviewLimits::default())
    };
    let mut p = PictureProcess::start(
        &editor(),
        PreviewProcessLimits {
            memory_bytes: 64 << 20,
            request_timeout: Duration::from_secs(15),
        },
        &main,
        None,
        limits,
        &|| false,
    )
    .unwrap();
    let handle = ChildHandle::capture(&p);
    let error = p
        .sample(0, PictureView::Color, &|| false)
        .err()
        .expect("64 MiB child must not hold a 64 MiB output plus its decoder");
    eprintln!("bounded Picture decode failure: {error:#}");
    assert!(p.process_id().is_none());
    handle.assert_exited();
    let small = test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![1, 2, 3, 255])]);
    let mut recovered = PictureProcess::start(
        &editor(),
        PreviewProcessLimits::default(),
        &small,
        None,
        Limits::from(PreviewLimits::default()),
        &|| false,
    )
    .unwrap();
    assert_eq!(
        recovered
            .sample(0, PictureView::Color, &|| false)
            .unwrap()
            .rgba,
        [1, 2, 3, 255]
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires current editor and tools/preview_picture_fixtures.cs output"]
fn real_vp8_vp8l_alpha_animation_and_disguised_bytes_match_pinned_engine() {
    use vera20k_core::assets::picture_file::FrameStream;
    let root = std::env::var_os("RA2_PICTURE_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/preview-webp-fixtures")
        });
    for name in [
        "vp8.webp",
        "vp8-alpha.webp",
        "vp8l.webp",
        "anim.webp",
        "hidden.png",
    ] {
        let bytes = std::fs::read(root.join(name)).unwrap();
        let mut oracle = FrameStream::new(&bytes).unwrap();
        let mut expected = Vec::new();
        while let Some(frame) = oracle.next_frame() {
            let rgba = frame.unwrap().to_vec();
            expected.push((rgba, oracle.delay_ms()));
        }
        let mut process = PictureProcess::start(
            &editor(),
            PreviewProcessLimits {
                memory_bytes: DEFAULT_PICTURE_MEMORY_BYTES,
                request_timeout: Duration::from_secs(15),
            },
            &bytes,
            None,
            Limits::from(PreviewLimits::default()),
            &|| false,
        )
        .unwrap();
        let handle = ChildHandle::capture(&process);
        for index in (0..expected.len())
            .chain((0..expected.len()).rev())
            .chain(0..expected.len())
        {
            let sample = process
                .sample(index, PictureView::Color, &|| false)
                .unwrap();
            assert_eq!(sample.rgba, expected[index].0, "{name} frame {index}");
            assert_eq!(sample.delay_ms, expected[index].1, "{name} timing {index}");
        }
        let pid = process.process_id().unwrap();
        use std::os::windows::process::CommandExt;
        let memory = std::process::Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {pid}).PrivateMemorySize64"),
            ])
            .output()
            .unwrap();
        assert!(memory.status.success());
        let committed = String::from_utf8(memory.stdout)
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap();
        eprintln!(
            "isolated codec {name}: child private bytes={committed}, limit={DEFAULT_PICTURE_MEMORY_BYTES}, frames={}",
            expected.len()
        );
        assert!(committed < DEFAULT_PICTURE_MEMORY_BYTES);
        drop(process);
        handle.assert_exited();
    }
    // A lossy ALPH WebP only in the mask must preserve raw alpha/channel data.
    let main = std::fs::read(root.join("main.png")).unwrap();
    let mask = std::fs::read(root.join("vp8-alpha.webp")).unwrap();
    let mut oracle = FrameStream::new(&mask).unwrap();
    let rgba = oracle.next_frame().unwrap().unwrap().to_vec();
    let mut process = PictureProcess::start(
        &editor(),
        PreviewProcessLimits::default(),
        &main,
        Some(&mask),
        Limits::from(PreviewLimits::default()),
        &|| false,
    )
    .unwrap();
    for (view, channel) in [
        (PictureView::MaskRed, 0),
        (PictureView::MaskGreen, 1),
        (PictureView::MaskBlue, 2),
        (PictureView::MaskAlpha, 3),
    ] {
        let expected: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[channel], p[channel], p[channel], 255])
            .collect();
        assert_eq!(process.sample(0, view, &|| false).unwrap().rgba, expected);
    }
}
