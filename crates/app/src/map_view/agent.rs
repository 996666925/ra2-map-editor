//! Agent connection settings and MCP request handling.
use super::*;
use anyhow::ensure;
use base64::Engine;
use ra2_map_editing::agent::{Agent, Picture};
use ra2_map_mcp::{
    Call, failure, identity,
    transport::{self, Pending, Server},
};
use serde_json::{Value, json};
use std::{io::Cursor, sync::mpsc};
mod batch;
mod dispatch;
mod documents;
mod extension;
mod files;
mod jobs;
mod mission_library;
mod playtest;
mod playtest_runs;
mod random;
mod sketch;
mod terrain_atlas;
#[cfg(test)]
mod terrain_path_tests;
mod validation;

#[derive(Default)]
pub(crate) struct AgentUi {
    pub open: bool,
    enabled: bool,
    preference: PathBuf,
    server: Option<Server>,
    state: Agent,
    jobs: jobs::Registry,
    worker: Option<ImageWorker<Render>>,
    sketch_job: Option<sketch::Job>,
    atlas_worker: Option<ImageWorker<ra2_map_scene::terrain_catalog::AtlasSnapshot>>,
    error: String,
    last_client: String,
    recent_clients: std::collections::VecDeque<String>,
    documents: documents::Documents,
    files: files::Files,
    batches: batch::Batches,
    library: mission_library::Library,
    playtest: playtest::Settings,
    playtest_runs: playtest_runs::Runs,
    random: random::RandomDrafts,
    application_request: Option<Pending>,
}
type ImageWorker<T> = (mpsc::SyncSender<(Pending, T)>, mpsc::Receiver<Rendered>);

struct Render {
    picture: Picture,
    source: ra2_map_assets::preview::PreviewSource,
    result: Value,
}

struct Rendered {
    pending: Pending,
    result: Value,
}

/// Full packages use the short name; standalone release assets include the platform.
fn mcp_executable(editor: &Path) -> PathBuf {
    let suffix = std::env::consts::EXE_SUFFIX;
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let canonical = editor.with_file_name(format!("ra2-map-mcp{suffix}"));
    let stable = editor.with_file_name(format!("ra2-map-mcp-{platform}{suffix}"));
    let development = editor.with_file_name(format!("ra2-map-mcp-dev-{platform}{suffix}"));
    let development_editor = format!("ra2-map-editor-dev-{platform}{suffix}");
    let releases = if editor.file_name() == Some(std::ffi::OsStr::new(&development_editor)) {
        [development, stable]
    } else {
        [stable, development]
    };
    std::iter::once(canonical.clone())
        .chain(releases)
        .find(|path| path.is_file())
        .unwrap_or(canonical)
}

/// Generate configurations as data; quote PowerShell arguments and YAML scalars explicitly.
fn connection_configuration(exe: &Path, client: &str) -> Value {
    fn ps(value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }
    let path = exe.to_string_lossy();
    let yaml = format!(
        "- insert:\n    - id: mcp-ra2-map-editor\n      name: '@deepseek-ai/dsh-mcp-client'\n      config:\n        serverName: ra2_map_editor\n        transport: stdio\n        command: {}\n        args: [\"--client-id\", {}]\n",
        serde_json::to_string(&path).unwrap(),
        serde_json::to_string(client).unwrap()
    );
    json!({"client_id":client,"stdio":{"mcpServers":{"ra2-map-editor":{"command":exe,"args":["--client-id",client]}}},"codex_powershell":format!("codex mcp add ra2-map-editor -- {} --client-id {}",ps(&path),ps(client)),"deepseek_harness":yaml})
}

impl AgentUi {
    fn handle_job(&mut self, call: &Call, view: &mut MapView, ctx: &egui::Context) -> Value {
        let result = (|| -> Result<Value> {
            let request: ra2_map_mcp::contracts::EditorJob =
                serde_json::from_value(call.arguments.clone())?;
            let reference = request.reference();
            if let Some((owner, id)) = self.jobs.resolve(&call.client, reference) {
                let routed = request.clone().with_reference(id);
                let current = match owner {
                    jobs::Owner::Validation => self.batches.job(&call.client, routed),
                    jobs::Owner::Playtest => self.playtest_runs.job(&call.client, routed),
                    jobs::Owner::Extension => view.agent_extension_job(call, routed),
                    jobs::Owner::Composition => {
                        view.agent_composition_job(&routed, &call.client, ctx)
                    }
                };
                if current.is_ok() || !request.is_get() {
                    return current;
                }
                // An evicted or previous-process job can still have a durable receipt.
                if let Some(saved) = self.files.receipt(&call.client, reference, None) {
                    return Ok(saved);
                }
                return current;
            }
            let document = self.documents.job_id(&call.client, reference);
            if !request.is_get() {
                if let Some(id) = document {
                    let discard = Call {
                        client: call.client.clone(),
                        tool: "edit_discard".into(),
                        arguments: json!({
                            "plan_id": id,
                            "generation": 1,
                            "request_id": call.arguments["request_id"],
                        }),
                    };
                    return self.documents.discard(&discard, view);
                }
                if let Some(result) = self.state.release_job(
                    &call.client,
                    reference,
                    view.editor.document(),
                    view.scene.as_ref(),
                ) {
                    return Ok(result);
                }
                return self.files.release(call);
            }
            if let Some(id) = document {
                return Ok(self.documents.status(&call.client, &id, view));
            }
            if let Some(result) = self.files.status(&call.client, reference).or_else(|| {
                self.state.job_status(
                    &call.client,
                    reference,
                    view.editor.document(),
                    view.scene.as_ref(),
                )
            }) {
                return Ok(result);
            }
            let query = Call {
                client: call.client.clone(),
                tool: "job_get".into(),
                arguments: json!({"ref":reference}),
            };
            self.retained_result(&query)
                .context("Missing job lookup result")
        })();
        result.unwrap_or_else(|error| failure("job_rejected", format!("{error:#}")))
    }
    fn record_result(&mut self, call: &Call, result: Value) {
        self.jobs.observe(call, &result);
        self.state.record_result(call, result);
    }
    pub(crate) fn take_application_request(&mut self) -> Option<Pending> {
        self.application_request.take()
    }
    pub(crate) fn finish_application_request(&mut self, pending: Pending, result: Value) {
        self.finish_request(pending, dispatch::Response::Record(result));
    }
    pub(crate) fn with_gpu(mut self, gpu: egui_wgpu::RenderState) -> Self {
        self.documents.gpu = Some(gpu);
        self
    }
    pub fn new(root: &Path) -> Self {
        let preference = root.join("agent-access.json");
        let enabled = std::fs::read(&preference)
            .ok()
            .and_then(|v| serde_json::from_slice::<bool>(&v).ok())
            .unwrap_or(false);
        let files = files::Files::new(root.join("agent-operations"));
        let documents = documents::Documents::default();
        Self {
            enabled,
            preference,
            files,
            documents,
            state: Agent::with_receipt_store(root.join("agent-edit-receipts")),
            ..Default::default()
        }
    }
    fn save_enabled(&self, enabled: bool) -> anyhow::Result<()> {
        use std::io::Write;
        let parent = self
            .preference
            .parent()
            .context(tr!(workspace.agent_connection_settings_folder_not_found))?;
        std::fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(if enabled { b"true" } else { b"false" })?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&self.preference)
            .map_err(|error| error.error)?;
        Ok(())
    }
    fn start(&mut self, ctx: &egui::Context) {
        if self.server.is_none() && self.enabled {
            let wake = ctx.clone();
            match Server::start(&transport::discovery_root(), move || wake.request_repaint()) {
                Ok(server) => self.server = Some(server),
                Err(e) => {
                    self.error = tr!(
                        workspace.could_not_start_mcp_service_error,
                        error = format!("{e:#}")
                    );
                    self.enabled = false;
                }
            }
        }
        if self.worker.is_none() && self.server.is_some() {
            let (send, receive) = mpsc::sync_channel::<(Pending, Render)>(2);
            let (done, results) = mpsc::channel();
            let wake = ctx.clone();
            let worker = std::thread::Builder::new()
                .name("agent-map-image".into())
                .spawn(move || {
                    let mut publisher = ra2_map_io::publication::Publisher::default();
                    while let Ok((pending, job)) = receive.recv() {
                        let mut result = job.result;
                        match render(&mut publisher, job.picture, job.source) {
                            Ok(image) => {
                                result["image"] = image;
                                result["preview_status"] = json!("ready");
                            }
                            Err(error) => {
                                result["preview_status"] = json!("failed");
                                result["preview_error"] = json!(format!("{error:#}"));
                            }
                        }
                        if done.send(Rendered { pending, result }).is_err() {
                            break;
                        }
                        wake.request_repaint();
                    }
                });
            match worker {
                Ok(_) => self.worker = Some((send, results)),
                Err(e) => {
                    self.error = tr!(workspace.could_not_start_map_image_processing, error = e)
                }
            }
        }
        if self.atlas_worker.is_none() && self.server.is_some() {
            match terrain_atlas::start(ctx.clone()) {
                Ok(worker) => self.atlas_worker = Some(worker),
                Err(error) => self.error = format!("Terrain atlas worker: {error:#}"),
            }
        }
    }
}

impl AgentUi {
    pub(crate) fn poll(&mut self, view: &mut MapView, ctx: &egui::Context) {
        self.start(ctx);
        self.poll_background(view, ctx);
        if !self.enabled {
            self.server = None;
        }
        if let Some(server) = &mut self.server {
            server.set_title(&view.name);
        }
        self.poll_images();

        // Resume a resolved library request before accepting another command.
        // At most one command per UI tick keeps input responsive.
        if let Some((pending, resolved)) = self.library.take_ready() {
            self.dispatch(pending, Some(&resolved), view, ctx);
        } else if let Some(pending) = self
            .server
            .as_ref()
            .and_then(|s| s.requests.try_recv().ok())
        {
            self.dispatch(pending, None, view, ctx);
        }
    }

    fn poll_background(&mut self, view: &mut MapView, ctx: &egui::Context) {
        self.poll_sketch(view, ctx);
        self.playtest_runs.poll(ctx);
        self.batches.poll(ctx);
        for (call, result) in view.agent_extension_poll(ctx) {
            self.record_result(&call, result);
        }
        for (call, result) in self.playtest_runs.poll_launches(view, ctx) {
            self.record_result(&call, result);
        }
        self.random.observe(view);
        for (call, result) in self.documents.poll(view, ctx) {
            self.record_result(&call, result);
        }
        for (call, result) in self.files.poll(view, ctx) {
            self.record_result(&call, result);
        }
        for (call, result) in self.library.poll() {
            self.record_result(&call, result);
        }
    }

    fn poll_images(&mut self) {
        while let Some(done) = self.worker.as_ref().and_then(|(_, r)| r.try_recv().ok()) {
            if let Some(request) = done.pending.call.arguments["request_id"].as_str() {
                self.state
                    .update_result(&done.pending.call.client, request, done.result.clone());
            }
            let _ = done.pending.reply.send(done.result);
        }
        while let Some(done) = self
            .atlas_worker
            .as_ref()
            .and_then(|(_, r)| r.try_recv().ok())
        {
            let _ = done.pending.reply.send(done.result);
        }
    }

    pub(crate) fn windows(&mut self, _view: &mut MapView, ctx: &egui::Context) {
        let mut open = self.open;
        crate::ui_theme::window(
            ctx,
            tr!(workspace.agent_connection_settings),
            "agent-connection-settings",
            egui::vec2(540., 410.),
        )
        .open(&mut open)
        .vscroll(true)
        .show(ctx, |ui| {
            crate::ui_theme::section(ui, tr!(workspace.agent), "MCP");
            ui.weak(tr!(workspace.enable_connections_view_edit_maps_mcp));
            let mut enabled = self.enabled;
            if crate::ui_theme::check(
                ui,
                &mut enabled,
                tr!(workspace.allow_agent_connections_editor),
            )
            .changed()
            {
                match self.save_enabled(enabled) {
                    Ok(()) => {
                        self.enabled = enabled;
                        self.error.clear();
                    }
                    Err(error) => {
                        self.error = tr!(
                            workspace.could_not_save_agent_connection_settings,
                            error = format!("{error:#}")
                        );
                    }
                }
            }
            ui.horizontal(|ui| {
                crate::ui_theme::status_dot(
                    ui,
                    if self.server.is_some() {
                        crate::ui_theme::GREEN
                    } else {
                        crate::ui_theme::MUTED
                    },
                );
                ui.label(if self.server.is_some() {
                    tr!(workspace.mcp_service_running)
                } else {
                    tr!(workspace.local_connections_disabled)
                });
            });
            if !self.last_client.is_empty() {
                ui.label(tr!(workspace.last_client_name, name = &self.last_client));
            }
            let exe = mcp_executable(&std::env::current_exe().unwrap_or_default());
            if !exe.is_file() {
                ui.colored_label(
                    crate::ui_theme::WARNING,
                    tr!(workspace.mcp_executable_not_found_install_full),
                );
            }
            ui.separator();
            ui.weak(tr!(workspace.add_configuration_below_mcp_client_edit));
            let configuration = connection_configuration(&exe, "user-agent");
            if ui.button(tr!(workspace.copy_mcp_configuration)).clicked() {
                ui.ctx()
                    .copy_text(serde_json::to_string_pretty(&configuration["stdio"]).unwrap());
            }
            if ui.button(tr!(workspace.copy_codex_add_command)).clicked() {
                ui.ctx().copy_text(
                    connection_configuration(&exe, "codex")["codex_powershell"]
                        .as_str()
                        .unwrap()
                        .into(),
                );
            }
            if ui
                .button(tr!(workspace.copy_deep_seek_harness_config))
                .clicked()
            {
                ui.ctx().copy_text(
                    connection_configuration(&exe, "deepseek-harness")["deepseek_harness"]
                        .as_str()
                        .unwrap()
                        .into(),
                );
            }
            ui.separator();
            ui.label(tr!(workspace.use_ctrl_z_undo_map_edits));
            if !self.error.is_empty() {
                ui.colored_label(crate::ui_theme::ERROR, &self.error);
            }
        });
        self.open = open;
    }
}

fn render(
    publisher: &mut ra2_map_io::publication::Publisher,
    picture: Picture,
    source: ra2_map_assets::preview::PreviewSource,
) -> Result<Value> {
    publisher.check_profile_with_resources(
        &source.directory,
        source.resources.as_ref(),
        Some(&picture.resources),
    )?;
    let scene =
        publisher.scene_with_resources(picture.bytes, &source.directory, source.resources)?;
    anyhow::ensure!(
        scene.revision.id() == picture.resources,
        "Map resources changed while rendering; refresh and retry editor_image"
    );
    let mut rect = egui::Rect::NOTHING;
    let levels: std::collections::BTreeMap<_, _> = scene
        .cells
        .iter()
        .filter(|c| picture.cells.contains(&[c.rx, c.ry]))
        .map(|c| ([c.rx, c.ry], c.z))
        .collect();
    for &at in &picture.cells {
        let level = levels.get(&at).copied().unwrap_or(0);
        let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
        rect.extend_with(egui::pos2(x, y));
    }
    let rect = rect.expand2(egui::vec2(100., 180.));
    let size = ra2_map_io::publication::fit(rect, 1024);
    let rgba = scene
        .visual
        .raster(rect, size, ra2_map_scene::visual::ViewOptions::default())?;
    let image =
        image::RgbaImage::from_raw(size[0], size[1], rgba).context("Invalid render size")?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    Ok(
        json!({"data":data,"mimeType":"image/png","width":size[0],"height":size[1],"projection":{"kind":"ra2_isometric","screen_bounds":[rect.min.x,rect.min.y,rect.max.x,rect.max.y]},"resource_revision":picture.resources}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_discovery_resolves_standalone_releases_and_copied_configuration() {
        let root = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        for label in ["", "dev-"] {
            let editor = root
                .path()
                .join(format!("ra2-map-editor-{label}{platform}{suffix}"));
            let bridge = root
                .path()
                .join(format!("ra2-map-mcp-{label}{platform}{suffix}"));
            std::fs::write(&bridge, b"MCP").unwrap();
            assert_eq!(mcp_executable(&editor), bridge);
            // Renaming the editor must not prevent discovery of a release asset.
            assert_eq!(mcp_executable(&root.path().join("editor")), bridge);
            let configuration = connection_configuration(&mcp_executable(&editor), "test");
            assert_eq!(
                configuration["stdio"]["mcpServers"]["ra2-map-editor"]["command"],
                json!(bridge)
            );
            assert!(
                configuration["codex_powershell"]
                    .as_str()
                    .unwrap()
                    .contains(bridge.file_name().unwrap().to_str().unwrap())
            );
            assert!(
                configuration["deepseek_harness"]
                    .as_str()
                    .unwrap()
                    .contains(bridge.file_name().unwrap().to_str().unwrap())
            );
            std::fs::remove_file(bridge).unwrap();
        }
    }

    #[test]
    fn mcp_discovery_prefers_package_name_then_matching_release_channel() {
        let root = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let stable = root.path().join(format!("ra2-map-mcp-{platform}{suffix}"));
        let development = root
            .path()
            .join(format!("ra2-map-mcp-dev-{platform}{suffix}"));
        std::fs::write(&stable, b"stable").unwrap();
        std::fs::write(&development, b"development").unwrap();
        let editor = root
            .path()
            .join(format!("ra2-map-editor-{platform}{suffix}"));
        let development_editor = root
            .path()
            .join(format!("ra2-map-editor-dev-{platform}{suffix}"));
        assert_eq!(mcp_executable(&editor), stable);
        assert_eq!(mcp_executable(&development_editor), development);
        let canonical = root.path().join(format!("ra2-map-mcp{suffix}"));
        std::fs::write(&canonical, b"package").unwrap();
        assert_eq!(mcp_executable(&editor), canonical);
        assert_eq!(mcp_executable(&development_editor), canonical);
    }

    #[test]
    fn mcp_discovery_ignores_other_platforms_and_directories() {
        let root = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let editor = root.path().join(format!("ra2-map-editor{suffix}"));
        let canonical = root.path().join(format!("ra2-map-mcp{suffix}"));
        let other_arch = if std::env::consts::ARCH == "x86_64" {
            "aarch64"
        } else {
            "x86_64"
        };
        std::fs::write(
            root.path().join(format!(
                "ra2-map-mcp-{}-{other_arch}{suffix}",
                std::env::consts::OS
            )),
            b"other architecture",
        )
        .unwrap();
        std::fs::create_dir(root.path().join(format!("ra2-map-mcp-{platform}{suffix}"))).unwrap();
        let found = mcp_executable(&editor);
        assert_eq!(found, canonical);
        assert!(!found.is_file());
    }

    struct Rpc<'a> {
        agent: &'a mut AgentUi,
        view: &'a mut MapView,
    }
    impl ra2_map_mcp::session::RpcClient for Rpc<'_> {
        fn call(&mut self, tool: &str, arguments: Value) -> Value {
            let endpoint = self.agent.server.as_ref().unwrap().endpoint.clone();
            let call = Call {
                client: "atlas-transport".into(),
                tool: tool.into(),
                arguments,
            };
            let pending = std::thread::spawn(move || transport::request(&endpoint, call).unwrap());
            let deadline = Instant::now() + Duration::from_secs(10);
            while !pending.is_finished() && Instant::now() < deadline {
                self.agent.poll(self.view, &egui::Context::default());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(pending.is_finished(), "Terrain RPC timed out: {tool}");
            pending.join().unwrap()
        }
        fn list_sessions(&mut self) -> Value {
            json!([])
        }
    }
    #[test]
    fn random_draft_seed_retry_returns_the_original_result() {
        use ra2_map_mcp::session::RpcClient as _;

        let (mut view, root) = super::super::test_support::view();
        let discovery = tempfile::tempdir().unwrap();
        let mut agent = AgentUi {
            enabled: true,
            server: Some(Server::start(discovery.path(), || {}).unwrap()),
            ..Default::default()
        };
        let mut rpc = Rpc {
            agent: &mut agent,
            view: &mut view,
        };
        let draft = rpc.call("editor_random_state", json!({}));
        let request = json!({
            "context_id": draft["draft_context_id"],
            "request_id": "refresh-seed",
            "operations": [{"op": "fresh_seed"}]
        });
        let first = rpc.call("editor_random_edit", request.clone());
        assert_eq!(first["applied"], true, "{first}");
        assert_ne!(
            first["context"]["options"]["seed"],
            draft["options"]["seed"]
        );
        assert_eq!(rpc.call("editor_random_edit", request), first);
        assert_eq!(
            first["context"]["options"]["seed"],
            view.workbench.random_options.terrain.seed
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn public_terrain_discovery_delivers_sketch_and_atlas_png_through_transport_and_ui_worker() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let mut install = fixture.install();
        install.catalog =
            ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "atlas-transport.map",
            "test".into(),
            crate::new_map::NewMapOptions {
                width: 20,
                height: 20,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
        )
        .unwrap();
        let (mut view, _root) = super::super::test_support::view();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        let dirty = view.editor.dirty();
        let discovery = tempfile::tempdir().unwrap();
        let mut agent = AgentUi {
            enabled: true,
            server: Some(Server::start(discovery.path(), || {}).unwrap()),
            ..Default::default()
        };
        let session = std::sync::Mutex::new(ra2_map_mcp::session::Session::default());
        let mut rpc = Rpc {
            agent: &mut agent,
            view: &mut view,
        };
        rpc.view.editor.sketch.active = true;
        rpc.view
            .editor
            .sketch_pointer(Some([20, 20]), true, true, false);
        rpc.view
            .editor
            .sketch_pointer(Some([23, 20]), false, false, true);
        let state = ra2_map_mcp::session::call(&session, &mut rpc, "get_editor_state", json!({}));
        assert_eq!(state["sketch"]["has_visible_marks"], true, "{state}");
        let sketch = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "query_map",
            json!({"kind":"sketch","sketch_id":state["sketch"]["sketch_id"]}),
        );
        assert_eq!(sketch["legend"][0]["layer"], "Ground", "{sketch}");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(sketch["image"]["data"].as_str().unwrap())
            .unwrap();
        assert!(image::load_from_memory(&bytes).is_ok());
        assert!(
            ra2_map_mcp::session::call(
                &session,
                &mut rpc,
                "query_map",
                json!({"kind":"sketch","preview_id":"unsupported"})
            )
            .get("error")
            .is_some()
        );
        rpc.view.editor.sketch.active = false;
        let catalog = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "query_map",
            json!({"kind":"terrain_catalog","view":"materials"}),
        );
        assert!(catalog.get("error").is_none(), "{catalog}");
        let reference = &catalog["items"][0]["material_ref"];
        let atlas = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "query_map",
            json!({"kind":"terrain_atlas","references":[reference]}),
        );
        assert!(atlas.get("error").is_none(), "{atlas}");
        assert_eq!(atlas["items"][0]["reference"], *reference);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(atlas["image"]["data"].as_str().unwrap())
            .unwrap();
        let image = image::load_from_memory(&bytes).unwrap();
        assert_eq!(
            image.width(),
            atlas["image"]["width"].as_u64().unwrap() as u32
        );
        let geometry = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "query_map",
            json!({"kind":"terrain_atlas","references":[reference],"mode":"geometry"}),
        );
        assert!(geometry.get("error").is_none(), "{geometry}");
        assert_eq!(geometry["mode"], "geometry");
        assert_ne!(geometry["image"]["data"], atlas["image"]["data"]);
        assert!(geometry["items"][0]["logical_grid_rectangle"].is_array());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        assert_eq!(view.editor.dirty(), dirty);
    }
    #[test]
    fn sketch_apply_through_transport_registers_real_tiles_slopes_and_history() {
        use ra2_map_assets::{assets::Install, map_resources::MapResources, test_support::Fixture};
        use ra2_map_scene::{
            flatten_tools::source_slope, map::load_scene_bytes, terrain_tools::value,
        };
        let fixture = Fixture::with_startup_archives();
        let slopes = Fixture::with_authoring();
        for entry in std::fs::read_dir(&slopes.0).unwrap() {
            let p = entry.unwrap().path();
            if p.is_file() {
                std::fs::copy(&p, fixture.0.join(p.file_name().unwrap())).unwrap();
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let map = temp.path().join("apply.map");
        let original = crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        std::fs::write(&map, &original).unwrap();
        let mut install = Install::open_with_resources(&fixture.0, None, &|| false).unwrap();
        let scene = load_scene_bytes(
            &mut install,
            "apply.map",
            "test".into(),
            original.clone(),
            Instant::now(),
        )
        .unwrap();
        let (mut view, _root) = super::super::test_support::view();
        view.directory = fixture.0.clone();
        view.editor.attach(&scene);
        view.editor.set_target_for_test(Some(map.clone()));
        view.editor
            .edit_document(&scene, "waypoints", |doc| {
                doc.waypoint(0, [35, 35])?;
                doc.waypoint(9, [34, 35])?;
                doc.waypoint(7, [45, 42])
            })
            .unwrap();
        view.editor.refresh = false;
        view.scene = Some(scene);
        view.editor.sketch.active = true;
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let draft = json!({"version":2,"size":[40,40],"roads":[],"cells":[[[35,35],"Land"],[[36,35],"Plateau"],[[34,35],{"Custom":1}]],
            "palette":{"custom":{"1":{"name":"lake","color":[34,119,230],"surface":"water","elevation":{"mode":"fixed","value":5}}},"land":{"elevation":{"mode":"relative","value":1}},"plateau":{"elevation":{"mode":"fixed","value":6}}}});
        view.editor
            .load_sketch_bytes(&serde_json::to_vec(&draft).unwrap())
            .unwrap();
        let discovery = tempfile::tempdir().unwrap();
        let mut agent = AgentUi {
            enabled: true,
            server: Some(Server::start(discovery.path(), || {}).unwrap()),
            ..Default::default()
        };
        let session = std::sync::Mutex::new(ra2_map_mcp::session::Session::default());
        let mut rpc = Rpc {
            agent: &mut agent,
            view: &mut view,
        };
        let sketch =
            ra2_map_mcp::session::call(&session, &mut rpc, "query_map", json!({"kind":"sketch"}));
        assert_eq!(
            sketch["legend"][0]["target_levels"],
            json!([5, 5]),
            "{sketch}"
        );
        let source = temp.path().join("surface.png");
        let lake = temp.path().join("lake.png");
        image::RgbImage::from_pixel(96, 96, image::Rgb([18, 87, 223]))
            .save(&lake)
            .unwrap();
        let args = json!({"op":"apply_sketch","sketch_id":sketch["sketch_id"],"materials":[
            {"region_id":"custom-1","source":lake},
            {"region_id":"g2","source":source,"land_type":"rough"},
            {"region_id":"g3","source":source,"land_type":"clear"}]});
        let failed = ra2_map_mcp::session::call(&session, &mut rpc, "edit_terrain", args.clone());
        assert!(failed["error"].is_object(), "{failed}");
        assert!(!MapResources::sidecar(&map).exists());
        assert_eq!(
            rpc.view
                .editor
                .document()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        image::RgbImage::from_fn(96, 96, |x, y| image::Rgb([x as u8, 125, y as u8]))
            .save(&source)
            .unwrap();
        let applied = ra2_map_mcp::session::call(&session, &mut rpc, "edit_terrain", args.clone());
        assert_eq!(applied["status"], "applied", "{applied}");
        assert_eq!(applied["waypoint_count"], 2);
        assert_eq!(applied["waypoints_on_water"], 1);
        assert_eq!(applied["new_tiles"], 3);
        assert_eq!(applied["blend_cells"], 3);
        assert!(applied["shore_cells"].as_u64().unwrap() >= 2);
        assert!(applied["transition_cells"].as_u64().unwrap() > 0);
        assert!(applied["slope_cells"].as_u64().unwrap() > 0);
        assert!(!view.editor.sketch.active && view.editor.dirty());
        assert_eq!(std::fs::read(&map).unwrap(), original);
        let doc = view.editor.document().unwrap();
        let snapshot = doc.snapshot().bytes().unwrap();
        let land = doc.terrain([35, 35]).unwrap();
        assert_eq!(land.level, 5);
        assert_eq!(doc.terrain([36, 35]).unwrap().level, 6);
        let mut reload =
            Install::open_with_resources(&fixture.0, MapResources::read(&map).unwrap(), &|| false)
                .unwrap();
        let reopened = load_scene_bytes(
            &mut reload,
            "apply.map",
            "test".into(),
            snapshot.clone(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(source_slope(&reopened, land), Some(1));
        let lake_id = reopened.palette.raw_ids[&doc.terrain([34, 35]).unwrap().tile];
        assert_eq!(
            reopened.palette.templates[&(lake_id, 0)].cells[0]
                .unwrap()
                .terrain,
            9
        );
        let land_id = reopened.palette.raw_ids[&land.tile];
        assert_eq!(
            reopened.palette.templates[&(land_id, 0)].cells[0]
                .unwrap()
                .terrain,
            14
        );
        let land_pixels = &reopened.palette.images[&vera20k_core::map::theater::TileKey {
            tile_id: land_id,
            sub_tile: 0,
            variant: 0,
        }]
            .rgba;
        assert!(
            land_pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0 && p[2] > 120),
            "The baked slope must include lake colors"
        );
        let (mut other, _root2) = super::super::test_support::view();
        other.editor.attach(&reopened);
        for (number, cell) in [("0", [35, 35]), ("9", [34, 35])] {
            assert!(
                other
                    .editor
                    .document()
                    .unwrap()
                    .record_iter()
                    .any(|(_, r)| r.section == "Waypoints"
                        && r.key == number
                        && r.cell() == Some(cell))
            );
        }
        assert_eq!(
            value(other.editor.document().unwrap(), &reopened, [35, 35]),
            land
        );
        view.editor.history(false, &reopened);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        view.editor.history(true, &reopened);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            snapshot
        );
        // Reopening and adding another material must keep the first set addressable.
        std::fs::write(&map, &snapshot).unwrap();
        other.directory = fixture.0.clone();
        other.editor.set_target_for_test(Some(map.clone()));
        other.scene = Some(reopened);
        other.editor.sketch.active = true;
        other
            .editor
            .sketch_pointer(Some([45, 42]), true, true, false);
        other
            .editor
            .sketch_pointer(Some([45, 42]), false, false, true);
        let cells: Vec<_> = (43..=47)
            .flat_map(|x| (40..=44).map(move |y| json!([[x, y], "Water"])))
            .collect();
        let crossing = json!({"version":2,"size":[40,40],"cells":cells,
            "roads":[{"start":[43,42],"end":[47,42],"kind":{"Bridge":"low_concrete"}}]});
        other
            .editor
            .load_sketch_bytes(&serde_json::to_vec(&crossing).unwrap())
            .unwrap();
        let mut rpc = Rpc {
            agent: &mut agent,
            view: &mut other,
        };
        let stale = ra2_map_mcp::session::call(&session, &mut rpc, "edit_terrain", args);
        assert!(stale.get("error").is_some());
        let second =
            ra2_map_mcp::session::call(&session, &mut rpc, "query_map", json!({"kind":"sketch"}));
        assert_eq!(second["legend"][0]["surface"], "water");
        assert_eq!(second["bridges"][0]["kind"], "low_concrete");
        assert_eq!(second["bridges"][0]["end"], json!([47, 42]));
        let conflict = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "edit_terrain",
            json!({"op":"apply_sketch","sketch_id":second["sketch_id"],
            "materials":[{"region_id":"g1","source":source,"land_type":"beach"}]}),
        );
        assert!(conflict["error"].is_object(), "{conflict}");
        let result = ra2_map_mcp::session::call(
            &session,
            &mut rpc,
            "edit_terrain",
            json!({"op":"apply_sketch","sketch_id":second["sketch_id"],
            "materials":[{"region_id":"g1","source":source,"repeat":1}]}),
        );
        assert_eq!(result["status"], "applied", "{result}");
        assert_eq!(result["bridges"], 1);
        assert_eq!(result["bridge_overlay_cells"], 15);
        assert_eq!(result["waypoint_count"], 1);
        assert_eq!(result["waypoints_on_water"], 0);
        assert_eq!(result["preserved_waypoints"][0]["index"], "7");
        assert_eq!(result["preserved_waypoints"][0]["bridge_area"], true);
        let resources = MapResources::read(&map).unwrap().unwrap();
        assert_eq!(resources.high_priority.len(), 2);
        let mut again =
            Install::open_with_resources(&fixture.0, Some(resources), &|| false).unwrap();
        let updated = other.editor.document().unwrap().snapshot().bytes().unwrap();
        let latest = load_scene_bytes(
            &mut again,
            "apply.map",
            "test".into(),
            updated,
            Instant::now(),
        )
        .unwrap();
        assert_eq!(source_slope(&latest, land), Some(1));
        let reloaded = ra2_map_document::document::MapDocument::new(
            latest.source.edit_base.as_ref().unwrap().clone(),
        );
        assert_eq!(reloaded.overlay([45, 42]), (206, 1));
        other.editor.history(false, &latest);
        assert_eq!(
            other.editor.document().unwrap().snapshot().bytes().unwrap(),
            snapshot
        );
        other.editor.history(true, &latest);
        assert_eq!(other.editor.document().unwrap().overlay([45, 42]), (206, 1));
        let water = other.editor.document().unwrap().terrain([45, 42]).unwrap();
        let id = latest.palette.raw_ids[&water.tile];
        assert_eq!(
            latest.palette.templates[&(id, 0)].cells[0].unwrap().terrain,
            9
        );
        assert_eq!(source_slope(&latest, water), Some(0));
        let repeated = other
            .editor
            .sketch_ground(&latest, &other.editor.sketch_revision(&latest).unwrap())
            .unwrap();
        assert_eq!(
            repeated
                .solve(other.editor.document().unwrap(), &latest)
                .unwrap()
                .len(),
            25
        );
        assert_eq!(other.editor.document().unwrap().overlay([45, 42]), (206, 1));
        let bank = json!({"version":2,"size":[40,40],"roads":[],"cells":[[[35,35],"Land"]],
            "palette":{"land":{"elevation":{"mode":"fixed","value":6}}}});
        other
            .editor
            .load_sketch_bytes(&serde_json::to_vec(&bank).unwrap())
            .unwrap();
        let ground = other
            .editor
            .sketch_ground(&latest, &other.editor.sketch_revision(&latest).unwrap())
            .unwrap();
        assert!(
            ground
                .solve(other.editor.document().unwrap(), &latest)
                .is_err(),
            "An automatic exterior ramp must not replace the lake at [34,35]"
        );
    }
    #[test]
    fn sketch_cliffs_water_and_high_bridge_apply_in_one_transaction() {
        use ra2_map_assets::{assets::Install, map_resources::MapResources, test_support::Fixture};
        use ra2_map_scene::{cliff_tools::rectangle, map::load_scene_bytes};
        let fixture = Fixture::with_startup_archives();
        let cliffs = Fixture::with_joining();
        for entry in std::fs::read_dir(&cliffs.0).unwrap() {
            let p = entry.unwrap().path();
            if p.is_file() {
                std::fs::copy(&p, fixture.0.join(p.file_name().unwrap())).unwrap();
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let map = temp.path().join("banks.map");
        let original = crate::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        std::fs::write(&map, &original).unwrap();
        let mut install = Install::open_with_resources(&fixture.0, None, &|| false).unwrap();
        let scene = load_scene_bytes(
            &mut install,
            "banks.map",
            "test".into(),
            original.clone(),
            Instant::now(),
        )
        .unwrap();
        let (mut view, root) = super::super::test_support::view();
        view.directory = fixture.0.clone();
        view.editor.attach(&scene);
        view.editor.set_target_for_test(Some(map.clone()));
        view.scene = Some(scene);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut cells: Vec<_> = rectangle([60, 60], [79, 74])
            .into_iter()
            .chain(rectangle([94, 60], [108, 74]))
            .map(|at| json!([at, "Plateau"]))
            .collect();
        cells.extend(
            rectangle([80, 60], [93, 74])
                .into_iter()
                .map(|at| json!([at, "Water"])),
        );
        let draft = json!({"version":2,"size":[80,80],"cells":cells,
            "roads":[{"start":[80,67],"end":[94,67],"kind":{"Bridge":"high_concrete"}}],
            "palette":{"plateau":{"elevation":{"mode":"relative","value":4}}}});
        view.editor
            .load_sketch_bytes(&serde_json::to_vec(&draft).unwrap())
            .unwrap();
        let source = temp.path().join("banks.png");
        image::RgbImage::from_pixel(48, 48, image::Rgb([120, 95, 65]))
            .save(&source)
            .unwrap();
        let discovery = tempfile::tempdir().unwrap();
        let mut agent = AgentUi {
            enabled: true,
            server: Some(Server::start(discovery.path(), || {}).unwrap()),
            ..Default::default()
        };
        let session = std::sync::Mutex::new(ra2_map_mcp::session::Session::default());
        let mut rpc = Rpc {
            agent: &mut agent,
            view: &mut view,
        };
        let sketch =
            ra2_map_mcp::session::call(&session, &mut rpc, "query_map", json!({"kind":"sketch"}));
        assert_eq!(sketch["cliffs"]["rise"], 4);
        assert_eq!(
            sketch["cliffs"]["region_ids"],
            json!(["g3"]),
            "{}",
            sketch["cliffs"]
        );
        let wall = temp.path().join("wall.png");
        let mut args = json!({"op":"apply_sketch","sketch_id":sketch["sketch_id"],
                "materials":[{"region_id":"g3","source":source},{"region_id":"g1","source":source}]});
        for path in [None, Some(&source), Some(&wall)] {
            if let Some(path) = path {
                args["materials"][0]["cliff_source"] = json!(path);
            }
            let rejected =
                ra2_map_mcp::session::call(&session, &mut rpc, "edit_terrain", args.clone());
            assert!(
                rejected["error"].to_string().contains("cliff_source"),
                "{rejected}"
            );
            assert!(!MapResources::sidecar(&map).exists());
            assert_eq!(
                rpc.view
                    .editor
                    .document()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
        }
        image::RgbImage::from_pixel(48, 48, image::Rgb([22, 42, 219]))
            .save(&wall)
            .unwrap();
        let applied = ra2_map_mcp::session::call(&session, &mut rpc, "edit_terrain", args);
        assert_eq!(applied["status"], "applied", "{applied}");
        assert!(applied["cliff_cells"].as_u64().unwrap() > 0);
        assert_eq!(applied["slope_cells"], 0);
        assert_eq!(applied["bridges"], 1);
        let after = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut reload =
            Install::open_with_resources(&fixture.0, MapResources::read(&map).unwrap(), &|| false)
                .unwrap();
        let loaded = load_scene_bytes(
            &mut reload,
            "banks.map",
            "test".into(),
            after.clone(),
            Instant::now(),
        )
        .unwrap();
        let doc = ra2_map_document::document::MapDocument::new(
            loaded.source.edit_base.as_ref().unwrap().clone(),
        );
        let ids = loaded.palette.tile_ids.unwrap().cliffs;
        let cliff = ids.cliff_set.unwrap();
        let coastal = ids.water_cliffs.unwrap();
        let tiles: Vec<_> = rectangle([57, 57], [110, 77])
            .into_iter()
            .filter_map(|at| doc.terrain(at))
            .map(|v| loaded.palette.raw_ids[&v.tile])
            .collect();
        let sources = &loaded.palette.sketch_cliffs;
        assert_eq!(applied["new_cliff_tiles"], sources.len());
        let painted: Vec<_> = tiles.iter().filter_map(|id| sources.get(id)).collect();
        assert!(painted.iter().any(|&t| (cliff..cliff + 40).contains(t)));
        assert!(painted.iter().any(|&t| (coastal..coastal + 22).contains(t)));
        assert_eq!(
            painted.len(),
            applied["cliff_cells"].as_u64().unwrap() as usize
        );
        for (&id, &native) in sources {
            assert_ne!(id, native);
            assert_eq!(
                ra2_map_scene::coastal_cliffs::piece(&loaded, id),
                ra2_map_scene::coastal_cliffs::piece(&loaded, native)
            );
            assert!(loaded.palette.templates[&(id, 0)] == loaded.palette.templates[&(native, 0)]);
            assert!(loaded.palette.images.iter().any(|(key, img)| {
                key.tile_id == id
                    && img.indices.is_empty()
                    && img
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[2] > 150 && p[3] == 255)
            }));
        }
        assert_eq!(doc.terrain([70, 67]).unwrap().level, 8);
        let under = doc.terrain([87, 67]).unwrap();
        assert_eq!(under.level, 4);
        assert_eq!(
            loaded.palette.templates[&(loaded.palette.raw_ids[&under.tile], 0)].cells[0]
                .unwrap()
                .terrain,
            9
        );
        assert_eq!(doc.overlay([87, 67]), (24, 0));
        view.editor.history(false, &loaded);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        view.editor.history(true, &loaded);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            after
        );
        assert_eq!(std::fs::read(&map).unwrap(), original);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn read_only_source_exports_use_application_context_and_reject_changed_sources() {
        fn request(
            agent: &mut AgentUi,
            view: &mut MapView,
            client: &str,
            tool: &str,
            arguments: Value,
        ) -> Value {
            let endpoint = agent.server.as_ref().unwrap().endpoint.clone();
            let call = Call {
                client: client.into(),
                tool: tool.into(),
                arguments,
            };
            let worker = std::thread::spawn(move || transport::request(&endpoint, call).unwrap());
            let deadline = Instant::now() + Duration::from_secs(10);
            while !worker.is_finished() && Instant::now() < deadline {
                agent.poll(view, &egui::Context::default());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(worker.is_finished());
            worker.join().unwrap()
        }
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let mut install = fixture.install();
        let mut bytes = crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        bytes.extend_from_slice(b"\n[Custom]:[Basic]\nExtra=preserved\n");
        let mut scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "readonly.map",
            "test".into(),
            bytes.clone(),
            Instant::now(),
        )
        .unwrap();
        scene.source = ra2_map_document::source::SourceMap::parse_with_ares(
            "readonly.map".into(),
            "test".into(),
            bytes.clone(),
            true,
        )
        .unwrap()
        .0;
        assert!(scene.source.edit_base.is_err());
        let (mut view, root) = super::super::test_support::view();
        view.editor.attach(&scene);
        assert!(view.editor.document().is_none());
        view.scene = Some(scene);
        let mut agent = AgentUi {
            enabled: true,
            files: files::Files::new(root.join("operations")),
            ..Default::default()
        };
        let discovery = tempfile::tempdir().unwrap();
        agent.server = Some(Server::start(discovery.path(), || {}).unwrap());
        let state = request(
            &mut agent,
            &mut view,
            "readonly",
            "editor_get_state",
            json!({"capture_context":true}),
        );
        let output = root.join("readonly-copy.map");
        let arguments = json!({"context_id":state["application_context_id"],"request_id":"readonly-export","operation":{"op":"export_loaded_original","path":output,"overwrite":"deny"}});
        let foreign = request(
            &mut agent,
            &mut view,
            "foreign",
            "file_prepare",
            arguments.clone(),
        );
        assert!(foreign.get("error").is_some(), "{foreign}");
        let plan = request(&mut agent, &mut view, "readonly", "file_prepare", arguments);
        assert!(plan.get("error").is_none(), "{plan}");
        assert!(plan["document_id"].is_null());
        let deadline = Instant::now() + Duration::from_secs(10);
        while agent
            .files
            .status("readonly", plan["file_plan_id"].as_str().unwrap())
            .unwrap()["status"]
            == "preparing"
            && Instant::now() < deadline
        {
            agent.poll(&mut view, &egui::Context::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!output.exists());
        let apply = request(
            &mut agent,
            &mut view,
            "readonly",
            "file_apply",
            json!({"file_plan_id":plan["file_plan_id"],"generation":1,"request_id":"readonly-apply"}),
        );
        assert_eq!(apply["status"], "saving", "{apply}");
        let deadline = Instant::now() + Duration::from_secs(10);
        while agent.files.status("readonly", "readonly-apply").unwrap()["status"] == "saving"
            && Instant::now() < deadline
        {
            agent.poll(&mut view, &egui::Context::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            agent.files.status("readonly", "readonly-apply").unwrap()["status"],
            "complete"
        );
        assert_eq!(std::fs::read(&output).unwrap(), bytes);
        assert!(view.editor.document().is_none());
        assert!(!view.editor.saving);
        let next = root.join("obsolete.map");
        let prepared = request(
            &mut agent,
            &mut view,
            "readonly",
            "file_prepare",
            json!({"context_id":state["application_context_id"],"request_id":"readonly-obsolete","operation":{"op":"export_loaded_original","path":next,"overwrite":"deny"}}),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while agent.files.status("readonly", "readonly-obsolete").unwrap()["status"] == "preparing"
            && Instant::now() < deadline
        {
            agent.poll(&mut view, &egui::Context::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        view.editor
            .retain_loaded_source("replacement.map".into(), Arc::from(bytes), None);
        let rejected = request(
            &mut agent,
            &mut view,
            "readonly",
            "file_apply",
            json!({"file_plan_id":prepared["file_plan_id"],"generation":1,"request_id":"readonly-obsolete-apply"}),
        );
        assert!(rejected.get("error").is_some(), "{rejected}");
        assert!(!next.exists());
        drop(agent);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}
