//! Test-only protocol worker: production always uses the injected child.
use super::*;
use crate::preview::{
    PictureView,
    picture_session::{PictureSample, PictureSession, PictureSessionFactory},
    picture_worker::{self as wire, Header, Limits, Response},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Clone, Copy, Default)]
pub(super) enum Fault {
    #[default]
    None,
    Open,
    Sample,
    Dimensions,
    Frames,
    Index,
    ResponseHeader,
    Rgba,
    CancelOpen,
    CancelSample,
}

#[derive(Default)]
pub(super) struct TestFactory {
    pub opens: AtomicUsize,
    pub samples: Arc<AtomicUsize>,
    pub drops: Arc<AtomicUsize>,
    pub cancelled: Arc<AtomicBool>,
    pub inputs: Mutex<Vec<Vec<u8>>>,
    fault: Mutex<Fault>,
}
impl TestFactory {
    pub fn fault(&self, fault: Fault) {
        *self.fault.lock().unwrap() = fault;
    }
    pub fn counts(&self) -> [usize; 3] {
        [&self.opens, self.samples.as_ref(), self.drops.as_ref()].map(|n| n.load(Ordering::SeqCst))
    }
}
struct TestSession {
    worker: wire::TestWorker,
    header: Header,
    limits: Limits,
    fault: Fault,
    samples: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for TestSession {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl PictureSession for TestSession {
    fn header(&self) -> Header {
        self.header
    }
    fn sample(
        &mut self,
        index: usize,
        view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample> {
        check(cancelled)?;
        assert_eq!(index, 0);
        assert_eq!(view, PictureView::Color);
        self.samples.fetch_add(1, Ordering::SeqCst);
        if matches!(self.fault, Fault::Sample) {
            anyhow::bail!("injected sidecar child failure/OOM/timeout");
        }
        let packet = self.worker.exchange(wire::encode_sample(1, index, view)?)?;
        let Response::Image {
            header,
            index,
            delay_ms,
            embedded_palette,
            rgba,
            ..
        } = wire::decode_response(&packet, self.limits)?
        else {
            anyhow::bail!("unexpected test image");
        };
        let mut sample = PictureSample {
            header,
            index,
            delay_ms,
            embedded_palette,
            rgba,
        };
        match self.fault {
            Fault::Index => sample.index = 1,
            Fault::ResponseHeader => sample.header.frames += 1,
            Fault::Rgba => {
                sample.rgba.pop();
            }
            Fault::CancelSample => self.cancelled.store(true, Ordering::SeqCst),
            _ => {}
        }
        Ok(sample)
    }
}
impl PictureSessionFactory for TestFactory {
    fn open(
        &self,
        main: &[u8],
        mask: Option<&[u8]>,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<dyn PictureSession>> {
        check(cancelled)?;
        assert!(
            mask.is_none(),
            "model sidecars are independent Color pictures"
        );
        self.opens.fetch_add(1, Ordering::SeqCst);
        self.inputs.lock().unwrap().push(main.to_vec());
        let fault = *self.fault.lock().unwrap();
        if matches!(fault, Fault::Open) {
            anyhow::bail!("injected sidecar Open failure");
        }
        let mut worker = wire::TestWorker::default();
        let packet = worker.exchange(wire::encode_open(1, limits, main, None)?)?;
        let mut header = match wire::decode_response(&packet, limits)? {
            Response::Opened { header, .. } => header,
            Response::Error { message, .. } => anyhow::bail!(message),
            _ => anyhow::bail!("unexpected test Open"),
        };
        match fault {
            Fault::Dimensions => header.size[0] = limits.max_dimension + 1,
            Fault::Frames => header.frames = limits.max_frames + 1,
            Fault::CancelOpen => self.cancelled.store(true, Ordering::SeqCst),
            _ => {}
        }
        Ok(Box::new(TestSession {
            worker,
            header,
            limits,
            fault,
            samples: self.samples.clone(),
            drops: self.drops.clone(),
            cancelled: self.cancelled.clone(),
        }))
    }
    fn memory_limit_bytes(&self) -> usize {
        256 << 20
    }
}
