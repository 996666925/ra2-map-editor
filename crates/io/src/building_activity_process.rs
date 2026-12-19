//! Typed client for the isolated building sampler. Keep this on a background
//! worker: cancellation and errors terminate the child, join its pipe thread and
//! release its private cache before returning. No previous image is a fallback.
use crate::preview_process::{PreviewProcess, PreviewProcessLimits};
use anyhow::{Context, Result, bail, ensure};
use ra2_map_assets::{
    building_activity::{BuildingActivitySample, BuildingActivitySlot},
    building_activity_worker::{self as wire, WorkerRequest, WorkerResponse, WorkerSample},
    map_sprites::HouseBlackoutSprite,
};
use ra2_map_i18n::tr;
use std::{path::Path, sync::Arc};

pub struct BuildingActivityProcess {
    process: Option<PreviewProcess>,
    id: String,
    revision: String,
}
impl BuildingActivityProcess {
    /// Open one exact source/map/type snapshot; the caller supplies published
    /// bytes and Rules construction inputs, not current disk state or drafts.
    pub fn start(
        editor: &Path,
        limits: PreviewProcessLimits,
        request: &WorkerRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let WorkerRequest::Open { source, id, .. } = request else {
            bail!(tr!(files.building_activity_process_start_open));
        };
        ensure!(!cancelled(), tr!(files.building_activity_opening_cancelled));
        // Validate and bound the request before allocating any OS resources.
        let payload = wire::encode_request(request)?;
        let mut process = PreviewProcess::start(editor, limits)?;
        let response = wire::decode_response(&process.exchange(payload, cancelled)?)?;
        validate_open(response, id, &source.revision)?;
        Ok(Self {
            process: Some(process),
            id: id.clone(),
            revision: source.revision.clone(),
        })
    }
    pub fn building_type(&self) -> &str {
        &self.id
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref().and_then(PreviewProcess::process_id)
    }

    pub fn sample(
        &mut self,
        authored_health: i32,
        house_blackout: bool,
        tick: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        let request = WorkerRequest::Sample {
            authored_health,
            house_blackout,
            tick,
        };
        let result = self
            .round_trip(&request, cancelled)
            .and_then(|response| validate_sample(response, tick));
        if result.is_err() {
            self.process.take();
        }
        result
    }
    /// Gracefully acknowledge closure, then always release OS resources. Dropping
    /// the client also terminates/reaps; it never leaves a worker behind.
    pub fn close(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let result = self
            .round_trip(&WorkerRequest::Close, cancelled)
            .and_then(|response| {
                ensure!(
                    matches!(response, WorkerResponse::Closed),
                    tr!(files.unexpected_building_activity_close_response)
                );
                Ok(())
            });
        self.process.take();
        result
    }
    fn round_trip(
        &mut self,
        request: &WorkerRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<WorkerResponse> {
        let payload = wire::encode_request(request)?;
        let process = self
            .process
            .as_mut()
            .context(tr!(files.building_activity_process_closed))?;
        let response = wire::decode_response(&process.exchange(payload, cancelled)?)?;
        if let WorkerResponse::Error { message } = response {
            bail!(tr!(
                files.building_activity_worker_message,
                message = message
            ));
        }
        Ok(response)
    }
}
fn validate_open(response: WorkerResponse, id: &str, revision: &str) -> Result<()> {
    match response {
        WorkerResponse::Opened {
            protocol_version,
            id: actual,
            revision: actual_revision,
        } => {
            ensure!(
                protocol_version == wire::PROTOCOL_VERSION
                    && actual.eq_ignore_ascii_case(id)
                    && actual_revision == revision,
                tr!(files.building_worker_opened_different_source_type)
            );
            Ok(())
        }
        WorkerResponse::Error { message } => {
            bail!(tr!(
                files.building_activity_worker_message,
                message = message
            ))
        }
        _ => bail!(tr!(files.unexpected_building_activity_open_response)),
    }
}
fn validate_sample(response: WorkerResponse, tick: u32) -> Result<BuildingActivitySample> {
    let WorkerResponse::Sample(sample) = response else {
        bail!(tr!(files.unexpected_building_activity_sample_response));
    };
    let WorkerSample {
        tick: actual_tick,
        body_frame,
        damaged,
        slots,
        body,
        shadow,
    } = *sample;
    ensure!(
        actual_tick == tick,
        tr!(files.building_activity_response_stale_tick)
    );
    Ok(BuildingActivitySample {
        pose: HouseBlackoutSprite {
            body: Arc::new(body),
            shadow: shadow.map(Arc::new),
        },
        tick,
        body_frame,
        damaged,
        slots: slots
            .into_iter()
            .map(|slot| BuildingActivitySlot {
                native_slot: slot.native_slot,
                sample: slot.sample,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::assets::{AssetInfo, DecodedImage};
    fn opened(id: &str, revision: &str) -> WorkerResponse {
        WorkerResponse::Opened {
            protocol_version: wire::PROTOCOL_VERSION,
            id: id.into(),
            revision: revision.into(),
        }
    }
    #[test]
    fn open_ack_must_match_exact_revision_type_and_protocol() {
        assert!(validate_open(opened("gapowr", "source1"), "GAPOWR", "source1").is_ok());
        assert!(validate_open(opened("GAPOWR", "source2"), "GAPOWR", "source1").is_err());
        assert!(validate_open(opened("OTHER", "source1"), "GAPOWR", "source1").is_err());
        assert!(
            validate_open(
                WorkerResponse::Opened {
                    protocol_version: 0,
                    id: "GAPOWR".into(),
                    revision: "source1".into()
                },
                "GAPOWR",
                "source1"
            )
            .is_err()
        );
        assert!(validate_open(WorkerResponse::Closed, "GAPOWR", "source1").is_err());
        assert!(
            validate_open(
                WorkerResponse::Error {
                    message: "invalid source".into()
                },
                "GAPOWR",
                "source1"
            )
            .is_err()
        );
    }
    fn sampled(tick: u32) -> WorkerResponse {
        WorkerResponse::Sample(Box::new(WorkerSample {
            tick,
            body_frame: 0,
            damaged: false,
            slots: vec![],
            body: DecodedImage {
                info: AssetInfo {
                    name: "sample".into(),
                    source: "source".into(),
                    palette: "unit".into(),
                    palette_source: "pal".into(),
                    index: 0,
                    count: 1,
                    offset: [0, 0],
                    width: 1,
                    height: 1,
                },
                indices: vec![17],
                rgba: vec![1, 2, 3, 255],
                model_remap_gain: None,
            },
            shadow: None,
        }))
    }
    #[test]
    fn sample_rejects_stale_tick_and_preserves_indexed_pixels() {
        assert!(validate_sample(sampled(4), 5).is_err());
        assert!(validate_sample(WorkerResponse::Closed, 5).is_err());
        let result = validate_sample(sampled(5), 5).unwrap();
        assert_eq!(result.tick, 5);
        assert_eq!(result.pose.body.indices, [17]);
        assert_eq!(result.pose.body.rgba, [1, 2, 3, 255]);
        assert!(result.pose.shadow.is_none());
    }
    #[test]
    fn invalid_open_and_pre_cancelled_start_do_not_spawn_a_process() {
        let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
        let limits = PreviewProcessLimits::default();
        assert!(
            BuildingActivityProcess::start(
                Path::new("nonexistent-editor"),
                limits,
                &WorkerRequest::Close,
                &|| false
            )
            .err()
            .unwrap()
            .to_string()
            .contains("must start with Open")
        );
        let request = WorkerRequest::Open {
            source: Box::new(wire::WorkerSource {
                directory: ".".into(),
                resources: None,
                theater: "TEMPERATE".into(),
                bundled_ice: false,
                revision: "test".into(),
            }),
            map: vec![],
            multiplayer: false,
            mode: None,
            extra_art: None,
            id: "GAPOWR".into(),
        };
        assert!(
            BuildingActivityProcess::start(
                Path::new("nonexistent-editor"),
                limits,
                &request,
                &|| true
            )
            .err()
            .unwrap()
            .to_string()
            .contains("cancelled")
        );
    }
}
