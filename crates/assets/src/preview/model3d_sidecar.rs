//! Sidecar dispatch happens on the resolved VFS bytes, before native headers.
//! A WebP session is request-local: every return path drops the bounded child.
use super::*;
use crate::preview::{
    PictureView,
    picture_session::{self, PictureSessionFactory},
    picture_worker,
};
use vera20k_core::assets::picture_file::PictureFrames;

pub(super) fn decode(
    bytes: &[u8],
    limits: PreviewLimits,
    budget: &mut Budget,
    factory: Option<&dyn PictureSessionFactory>,
    cancelled: &dyn Fn() -> bool,
) -> Result<ModelImage> {
    check(cancelled)?;
    if picture_session::is_webp(bytes) {
        return isolated(bytes, limits, budget, factory, cancelled);
    }
    // PNG retains the existing bounded host path. Each sidecar has its own
    // cumulative frame pixel limit, beside all earlier model/texture charges.
    let mut sidecar_pixels = 0;
    let picture = preflight_picture(bytes, limits, &mut sidecar_pixels, budget, cancelled)?;
    check(cancelled)?;
    let decoded = PictureFrames::decode(bytes)?;
    check(cancelled)?;
    let header = picture.header;
    ensure!(
        decoded.width == header.width
            && decoded.height == header.height
            && decoded.frames.len() == header.frames as usize,
        "GLB sidecar decoder/header mismatch"
    );
    let rgba = decoded
        .frames
        .into_iter()
        .next()
        .context("empty GLB sidecar")?;
    ensure!(
        rgba.len() == picture.rgba_bytes,
        "GLB sidecar decoder/RGBA size mismatch"
    );
    budget.charge(picture.rgba_bytes, tr!(model.budget_glb_sidecar_pixels))?;
    Ok(ModelImage {
        width: header.width,
        height: header.height,
        rgba,
    })
}

fn isolated(
    bytes: &[u8],
    limits: PreviewLimits,
    budget: &mut Budget,
    factory: Option<&dyn PictureSessionFactory>,
    cancelled: &dyn Fn() -> bool,
) -> Result<ModelImage> {
    let factory = factory.context(
        "GLB WebP sidecar requires a bounded Picture isolation factory; native decoding refused",
    )?;
    let worker_limits = picture_worker::Limits {
        max_dimension: limits.max_dimension.min(model_file::MODEL_IMAGE_SIDE_MAX),
        max_pixels: limits.max_pixels.min(picture_worker::MAX_RGBA_BYTES / 4),
        ..limits.into()
    }
    .validate()?;
    ensure!(
        bytes.len() <= worker_limits.max_file_bytes,
        "GLB sidecar input limit exceeded"
    );
    // scene3d_asset already charged this source snapshot, all previous sources,
    // geometry, embedded images and sidecar outputs. Add ONLY the extra phase
    // storage from the shared Picture host formulas, avoiding a second source
    // charge. Keep their conservative previous-frame reservation on reopen.
    let open_extra = picture_session::open_host_bytes(bytes.len(), worker_limits)?
        .checked_sub(bytes.len())
        .context("GLB sidecar Open accounting underflow")?;
    budget.check_phase(open_extra, tr!(model.budget_glb_sidecar_open))?;
    check(cancelled)?;
    let mut session = factory
        .open(bytes, None, worker_limits, cancelled)
        .context("GLB sidecar isolated Open")?;
    check(cancelled)?;
    let header = session.header();
    let rgba_bytes = header.validate(worker_limits)?;
    let pixels = mul(rgba_bytes / 4, header.frames)?;
    ensure!(
        pixels <= limits.max_pixels && (pixels as u64) <= model_file::MODEL_IMAGE_PIXELS_MAX,
        "GLB cumulative decoded image pixel limit exceeded"
    );
    let sample_extra = picture_session::sample_host_bytes(bytes.len(), rgba_bytes)?
        .checked_sub(bytes.len())
        .context("GLB sidecar Sample accounting underflow")?;
    budget.check_phase(sample_extra, tr!(model.budget_glb_sidecar_sample))?;
    check(cancelled)?;
    // Match locked ModelImage: only the first composed frame is retained.
    // Normals/mask sidecars are independent Color samples, not Picture masks.
    let sample = session
        .sample(0, PictureView::Color, cancelled)
        .context("GLB sidecar isolated Sample")?;
    ensure!(
        sample.header == header && sample.index == 0 && sample.rgba.len() == rgba_bytes,
        "GLB sidecar isolated response mismatch"
    );
    check(cancelled)?;
    drop(session);
    budget.charge(rgba_bytes, tr!(model.budget_glb_sidecar_pixels))?;
    Ok(ModelImage {
        width: header.size[0],
        height: header.size[1],
        rgba: sample.rgba,
    })
}
