//! Worker-owned building activity sessions. UI requests carry immutable source
//! snapshots only; child startup, map parsing and teardown never run on the UI.
use super::*;
use ra2_map_assets::{
    building_activity::BuildingActivitySample,
    building_activity_worker::{WorkerRequest, WorkerSlot, WorkerSource},
};
use ra2_map_io::{
    building_activity_process::BuildingActivityProcess, preview_process::PreviewProcessLimits,
};
use vera20k_core::rules::{ares_switch::read_ares_way, ini_parser::IniFile};

pub(super) struct InputSnapshot {
    pub source: PreviewSource,
    pub map: Arc<[u8]>,
    pub reads_ares: bool,
    // Match the published scene's scenario_registries_with_art inputs. These
    // are currently None; keep them explicit rather than infer a game mode
    // from the filename or reread a mutable sidecar during each seek.
    pub mode: Option<String>,
    pub extra_art: Option<String>,
}

impl InputSnapshot {
    fn open_request(&self, id: &str, cancelled: &dyn Fn() -> bool) -> Result<WorkerRequest> {
        ensure!(
            !cancelled(),
            tr!(object_preview.building_activity_opening_cancelled)
        );
        ensure!(
            self.map.len() <= ra2_map_assets::building_activity_worker::MAX_MAP_BYTES,
            tr!(object_preview.published_map_exceeds_building_activity)
        );
        let _dialect = read_ares_way(self.reads_ares);
        let ini = IniFile::from_bytes(&self.map)?;
        let multiplayer = ini
            .section_or_empty("Basic")
            .read_bool("MultiplayerOnly", false);
        ensure!(
            !cancelled(),
            tr!(object_preview.building_activity_opening_cancelled)
        );
        Ok(WorkerRequest::Open {
            source: Box::new(WorkerSource::from(&self.source)),
            map: self.map.to_vec(),
            multiplayer,
            mode: self.mode.clone(),
            extra_art: self.extra_art.clone(),
            id: id.to_owned(),
        })
    }
}

#[derive(Clone)]
pub(super) struct Request {
    pub input: Arc<InputSnapshot>,
    pub id: String,
    pub authored_health: i32,
    pub house_blackout: bool,
    pub tick: u32,
}

#[derive(Clone)]
pub(super) struct Frame {
    pub tick: u32,
    pub body_frame: i32,
    pub damaged: bool,
    pub slots: Vec<WorkerSlot>,
}
impl Frame {
    pub fn from_sample(sample: &BuildingActivitySample) -> Self {
        Self {
            tick: sample.tick,
            body_frame: sample.body_frame,
            damaged: sample.damaged,
            slots: sample
                .slots
                .iter()
                .map(|slot| WorkerSlot {
                    native_slot: slot.native_slot,
                    sample: slot.sample.clone(),
                })
                .collect(),
        }
    }
    pub fn finished(&self) -> bool {
        self.slots.is_empty() || self.slots.iter().all(|slot| slot.sample.frame.is_none())
    }
}

pub(super) trait Executor: Send {
    fn sample(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample>;
    fn reset(&mut self);
}

trait Session: Send {
    fn sample(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample>;
}
impl Session for BuildingActivityProcess {
    fn sample(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        self.sample(
            request.authored_health,
            request.house_blackout,
            request.tick,
            cancelled,
        )
    }
}
trait SessionFactory: Send {
    type Session: Session;
    fn open(&mut self, request: &Request, cancelled: &dyn Fn() -> bool) -> Result<Self::Session>;
}
#[derive(Default)]
struct ProcessFactory;
impl SessionFactory for ProcessFactory {
    type Session = BuildingActivityProcess;
    fn open(&mut self, request: &Request, cancelled: &dyn Fn() -> bool) -> Result<Self::Session> {
        let open = request.input.open_request(&request.id, cancelled)?;
        BuildingActivityProcess::start(
            &std::env::current_exe()
                .context(tr!(object_preview.locate_editor_isolated_building_preview))?,
            PreviewProcessLimits::default(),
            &open,
            cancelled,
        )
    }
}
struct Cached<S> {
    input: Arc<InputSnapshot>,
    id: String,
    session: S,
}
struct CachedExecutor<F: SessionFactory> {
    factory: F,
    cached: Option<Cached<F::Session>>,
}
#[derive(Default)]
pub(super) struct NativeExecutor(CachedExecutor<ProcessFactory>);
impl Executor for NativeExecutor {
    fn sample(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        self.0.sample(request, cancelled)
    }
    fn reset(&mut self) {
        self.0.reset();
    }
}
impl<F: SessionFactory + Default> Default for CachedExecutor<F> {
    fn default() -> Self {
        Self {
            factory: F::default(),
            cached: None,
        }
    }
}
impl<F: SessionFactory> CachedExecutor<F> {
    fn sample_inner(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        ensure!(
            request.tick <= ra2_map_assets::building_animation_clock::MAX_BUILDING_ANIMATION_TICKS,
            tr!(object_preview.building_activity_tick_exceeds_request_limit)
        );
        ensure!(
            !cancelled(),
            tr!(object_preview.building_activity_sampling_cancelled)
        );
        if !self.cached.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(&cached.input, &request.input)
                && cached.id.eq_ignore_ascii_case(&request.id)
        }) {
            self.cached = None;
            let session = self.factory.open(request, cancelled)?;
            self.cached = Some(Cached {
                input: Arc::clone(&request.input),
                id: request.id.clone(),
                session,
            });
        }
        self.cached
            .as_mut()
            .context(tr!(object_preview.building_activity_session_missing))?
            .session
            .sample(request, cancelled)
    }
}
impl<F: SessionFactory> Executor for CachedExecutor<F> {
    fn sample(
        &mut self,
        request: &Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        let result = self.sample_inner(request, cancelled);
        if result.is_err() {
            self.reset();
        }
        result
    }
    fn reset(&mut self) {
        // Executed only by the raster worker, outside its mailbox mutex.
        self.cached = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(bytes: &[u8], reads_ares: bool) -> InputSnapshot {
        InputSnapshot {
            source: PreviewSource {
                directory: "fixture".into(),
                resources: None,
                theater: "TEMPERATE".into(),
                bundled_ice: false,
                revision: "fixture-1".into(),
            },
            map: Arc::from(bytes),
            reads_ares,
            mode: None,
            extra_art: None,
        }
    }
    #[test]
    fn frozen_map_bytes_and_exact_multiplayer_flag_enter_worker_request() {
        let raw =
            b"[Basic]\r\nName=\x81\x40\r\nMultiplayerOnly=yes\r\n[Map]\r\nTheater=TEMPERATE\r\n";
        let snapshot = input(raw, false);
        let WorkerRequest::Open {
            source,
            map,
            multiplayer,
            mode,
            extra_art,
            id,
        } = snapshot.open_request("GAPOWR", &|| false).unwrap()
        else {
            panic!("Open expected")
        };
        assert_eq!(map, raw);
        assert!(multiplayer);
        assert_eq!(source.revision, "fixture-1");
        assert_eq!(id, "GAPOWR");
        assert!(mode.is_none() && extra_art.is_none());
        let WorkerRequest::Open { multiplayer, .. } = input(b"[Basic]\nName=not-a-mode\n", false)
            .open_request("GAPOWR", &|| false)
            .unwrap()
        else {
            panic!("Open expected")
        };
        assert!(!multiplayer);
    }
    #[test]
    fn cancelled_open_does_not_copy_or_parse_published_map() {
        let input = input(b"invalid raw input", false);
        assert!(
            input
                .open_request("GAPOWR", &|| true)
                .unwrap_err()
                .to_string()
                .contains(tr!(object_preview.building_activity_opening_cancelled))
        );
    }
    #[derive(Default)]
    struct Stats {
        opens: std::sync::atomic::AtomicUsize,
        drops: std::sync::atomic::AtomicUsize,
        fail_open: std::sync::atomic::AtomicBool,
        fail_sample: std::sync::atomic::AtomicBool,
        calls: std::sync::Mutex<Vec<(String, i32, bool, u32)>>,
    }
    struct FakeFactory(Arc<Stats>);
    struct FakeSession(Arc<Stats>);
    impl Drop for FakeSession {
        fn drop(&mut self) {
            self.0
                .drops
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    impl SessionFactory for FakeFactory {
        type Session = FakeSession;
        fn open(&mut self, _: &Request, _: &dyn Fn() -> bool) -> Result<FakeSession> {
            self.0
                .opens
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ensure!(
                !self.0.fail_open.load(std::sync::atomic::Ordering::SeqCst),
                "fake open failed"
            );
            Ok(FakeSession(self.0.clone()))
        }
    }
    impl Session for FakeSession {
        fn sample(
            &mut self,
            r: &Request,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<BuildingActivitySample> {
            ensure!(!cancelled(), "fake cancelled");
            self.0.calls.lock().unwrap().push((
                r.id.clone(),
                r.authored_health,
                r.house_blackout,
                r.tick,
            ));
            ensure!(
                !self.0.fail_sample.load(std::sync::atomic::Ordering::SeqCst),
                "fake sample failed"
            );
            let image = DecodedImage {
                info: ra2_map_assets::assets::AssetInfo {
                    name: "fake".into(),
                    source: String::new(),
                    palette: String::new(),
                    palette_source: String::new(),
                    index: 0,
                    count: 1,
                    offset: [0, 0],
                    width: 1,
                    height: 1,
                },
                rgba: vec![0; 4],
                indices: vec![0],
                model_remap_gain: None,
            };
            Ok(BuildingActivitySample {
                pose: ra2_map_assets::map_sprites::HouseBlackoutSprite {
                    body: Arc::new(image),
                    shadow: None,
                },
                tick: r.tick,
                body_frame: 0,
                damaged: false,
                slots: vec![],
            })
        }
    }
    fn request() -> Request {
        Request {
            input: Arc::new(input(b"[Map]\nTheater=TEMPERATE\n", false)),
            id: "GI".into(),
            authored_health: 256,
            house_blackout: false,
            tick: 0,
        }
    }
    fn executor(stats: &Arc<Stats>) -> CachedExecutor<FakeFactory> {
        CachedExecutor {
            factory: FakeFactory(stats.clone()),
            cached: None,
        }
    }
    #[test]
    fn repeated_seeks_reuse_exact_snapshot_and_type_but_forward_health_and_blackout() {
        use std::sync::atomic::Ordering::SeqCst;
        let stats = Arc::new(Stats::default());
        let mut executor = executor(&stats);
        let mut r = request();
        executor.sample(&r, &|| false).unwrap();
        r.id = "gi".into();
        r.tick = 12;
        r.authored_health = -19;
        r.house_blackout = true;
        assert_eq!(executor.sample(&r, &|| false).unwrap().tick, 12);
        assert_eq!(stats.opens.load(SeqCst), 1);
        assert_eq!(stats.drops.load(SeqCst), 0);
        assert_eq!(stats.calls.lock().unwrap()[1], ("gi".into(), -19, true, 12));
        r.input = Arc::new(input(&r.input.map, false));
        executor.sample(&r, &|| false).unwrap();
        assert_eq!(stats.opens.load(SeqCst), 2);
        assert_eq!(stats.drops.load(SeqCst), 1);
        r.id = "OTHER".into();
        executor.sample(&r, &|| false).unwrap();
        assert_eq!(stats.opens.load(SeqCst), 3);
        assert_eq!(stats.drops.load(SeqCst), 2);
    }
    #[test]
    fn failed_open_sample_or_cancel_cannot_reuse_session_and_reset_releases_input() {
        use std::sync::atomic::Ordering::SeqCst;
        let stats = Arc::new(Stats::default());
        let mut executor = executor(&stats);
        let mut r = request();
        stats.fail_open.store(true, SeqCst);
        assert!(executor.sample(&r, &|| false).is_err());
        assert!(executor.cached.is_none());
        stats.fail_open.store(false, SeqCst);
        executor.sample(&r, &|| false).unwrap();
        stats.fail_sample.store(true, SeqCst);
        assert!(executor.sample(&r, &|| false).is_err());
        assert!(executor.cached.is_none());
        stats.fail_sample.store(false, SeqCst);
        executor.sample(&r, &|| false).unwrap();
        assert!(executor.sample(&r, &|| true).is_err());
        assert!(executor.cached.is_none());
        r.tick = 4097;
        let before = stats.opens.load(SeqCst);
        assert!(executor.sample(&r, &|| false).is_err());
        assert_eq!(before, stats.opens.load(SeqCst));
        r.tick = 1;
        executor.sample(&r, &|| false).unwrap();
        let weak = Arc::downgrade(&r.input);
        drop(r);
        assert!(weak.upgrade().is_some());
        executor.reset();
        assert!(weak.upgrade().is_none());
        assert_eq!(stats.drops.load(SeqCst), stats.opens.load(SeqCst) - 1);
    }
}
