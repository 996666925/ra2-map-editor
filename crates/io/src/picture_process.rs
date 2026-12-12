//! Typed raw-Picture process client. Every failed/cancelled exchange poisons the
//! pair; dropping it kills/reaps the child and joins its pipe worker.
use crate::preview_process::{PreviewProcess, PreviewProcessLimits, PreviewWorkerKind};
use anyhow::{Context, Result, bail, ensure};
use ra2_map_assets::preview::{
    PictureView,
    picture_session::{self, PictureSample, PictureSession, PictureSessionFactory},
    picture_worker::{self as wire, Header, Limits, Response},
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
pub const DEFAULT_PICTURE_MEMORY_BYTES: usize = 256 << 20;

#[derive(Clone, Debug)]
pub struct PictureProcessFactory {
    editor: PathBuf,
    limits: PreviewProcessLimits,
}
impl PictureProcessFactory {
    pub fn new(editor: PathBuf, limits: PreviewProcessLimits) -> Self {
        Self { editor, limits }
    }
    pub fn current_editor() -> Result<Self> {
        Ok(Self::new(
            std::env::current_exe()?,
            PreviewProcessLimits {
                memory_bytes: DEFAULT_PICTURE_MEMORY_BYTES,
                request_timeout: Duration::from_secs(30),
            },
        ))
    }
}
impl PictureSessionFactory for PictureProcessFactory {
    fn open(
        &self,
        main: &[u8],
        mask: Option<&[u8]>,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<dyn PictureSession>> {
        Ok(Box::new(PictureProcess::start(
            &self.editor,
            self.limits,
            main,
            mask,
            limits,
            cancelled,
        )?))
    }
    fn memory_limit_bytes(&self) -> usize {
        self.limits.memory_bytes
    }
}

pub struct PictureProcess {
    process: Option<PreviewProcess>,
    token: u64,
    header: Header,
    limits: Limits,
    source_bytes: usize,
}
impl PictureProcess {
    pub fn start(
        editor: &Path,
        process_limits: PreviewProcessLimits,
        main: &[u8],
        mask: Option<&[u8]>,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        ensure!(!cancelled(), "Picture opening cancelled");
        let limits = limits.validate()?;
        let source_bytes = main
            .len()
            .checked_add(mask.map_or(0, <[u8]>::len))
            .context("Picture source length overflow")?;
        picture_session::admit_open(source_bytes, limits)?;
        let token = NEXT_TOKEN
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| anyhow::anyhow!("Picture session token exhausted"))?;
        let packet = wire::encode_open(token, limits, main, mask)?;
        let mut process =
            PreviewProcess::start_for_worker(editor, PreviewWorkerKind::Picture, process_limits)?;
        let response = wire::decode_response(
            &process.exchange_limited(packet, wire::MAX_METADATA_BYTES + 4, cancelled)?,
            limits,
        )?;
        let header = validate_open(response, token)?;
        picture_session::admit_sample(source_bytes, header, limits)?;
        ensure!(!cancelled(), "Picture opening cancelled");
        Ok(Self {
            process: Some(process),
            token,
            header,
            limits,
            source_bytes,
        })
    }
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref().and_then(PreviewProcess::process_id)
    }
    fn sample_inner(
        &mut self,
        index: usize,
        view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample> {
        picture_session::admit_sample(self.source_bytes, self.header, self.limits)?;
        ensure!(index < self.header.frames, "Picture frame out of range");
        let max_response = self
            .header
            .validate(self.limits)?
            .checked_add(wire::MAX_METADATA_BYTES + 4)
            .context("Picture response limit overflow")?;
        let packet = wire::encode_sample(self.token, index, view)?;
        let response = wire::decode_response(
            &self
                .process
                .as_mut()
                .context("Picture process is closed")?
                .exchange_limited(packet, max_response, cancelled)?,
            self.limits,
        )?;
        validate_sample(response, self.token, self.header, index)
    }
}
impl PictureSession for PictureProcess {
    fn header(&self) -> Header {
        self.header
    }
    fn sample(
        &mut self,
        index: usize,
        view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample> {
        let result = self.sample_inner(index, view, cancelled);
        if result.is_err() {
            self.process.take();
        }
        result
    }
}
fn validate_open(response: Response, token: u64) -> Result<Header> {
    match response {
        Response::Opened {
            token: actual,
            header,
        } => {
            ensure!(token == actual, "Picture Open token mismatch");
            Ok(header)
        }
        Response::Error { message, .. } => bail!("Picture worker: {message}"),
        _ => bail!("Unexpected Picture Open response"),
    }
}
fn validate_sample(
    response: Response,
    token: u64,
    header: Header,
    index: usize,
) -> Result<PictureSample> {
    match response {
        Response::Image {
            token: actual,
            header: actual_header,
            index: actual_index,
            delay_ms,
            embedded_palette,
            rgba,
        } => {
            ensure!(
                actual == token && actual_header == header && actual_index == index,
                "Picture response identity mismatch"
            );
            Ok(PictureSample {
                header,
                index,
                delay_ms,
                embedded_palette,
                rgba,
            })
        }
        Response::Error { message, .. } => bail!("Picture worker: {message}"),
        _ => bail!("Unexpected Picture Sample response"),
    }
}

#[cfg(test)]
#[path = "picture_process_tests.rs"]
mod tests;
