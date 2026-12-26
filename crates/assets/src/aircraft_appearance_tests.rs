use crate::{catalog::Catalog, mission_resources::AircraftModelSource, test_support::Fixture};
use std::fs;
use vera20k_core::rules::locomotor_type::LocomotorKind;

#[test]
fn catalog_projects_aircraft_identity_and_considered_aircraft_from_rules() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[AircraftTypes]\n0=TESTAIR\n1=MISSINGAIR\n2=SPRITEAIR\n[VehicleTypes]\n0=TESTUNIT\n\
          [TESTAIR]\nImage=TESTAIR\nVoxel=yes\nLocomotor=Fly\n\
          [MISSINGAIR]\nImage=MISSINGAIR\nVoxel=yes\nLocomotor=Rocket\n[SPRITEAIR]\nImage=SPRITEAIR\nLocomotor=Fly\n\
          [TESTUNIT]\nImage=TESTUNIT\n",
    )
    .unwrap();
    let art = b"[TESTAIR]\nVoxel=yes\nModel=aircraft.glb\nModelSize=256\n[MISSINGAIR]\nImage=MISSINGAIR\nVoxel=yes\n";
    fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    fs::write(
        fixture.0.join("aircraft.glb"),
        vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., &[]),
    )
    .unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);

    assert_eq!(
        catalog.aircraft_appearance("testair").unwrap().image,
        "TESTAIR"
    );
    let aircraft = catalog.aircraft_appearance("TESTAIR").unwrap();
    assert_eq!(aircraft.locomotor, LocomotorKind::Fly);
    assert!(aircraft.considered_aircraft);
    assert_eq!(aircraft.model_source, AircraftModelSource::Glb);
    assert_eq!(aircraft.model_file.as_deref(), Some("aircraft.glb"));
    assert_eq!(aircraft.art_section.as_deref(), Some("TESTAIR"));
    assert!(aircraft.bound_voxels.is_none());
    assert!(
        catalog
            .aircraft_appearance("MISSINGAIR")
            .unwrap()
            .bound_voxels
            .is_none()
    );
    assert_eq!(
        catalog
            .aircraft_appearance("MISSINGAIR")
            .unwrap()
            .model_source,
        AircraftModelSource::Missing
    );
    assert_eq!(
        catalog.aircraft_appearance("MISSINGAIR").unwrap().locomotor,
        LocomotorKind::Rocket
    );
    assert_eq!(
        catalog
            .aircraft_appearance("SPRITEAIR")
            .unwrap()
            .model_source,
        AircraftModelSource::Sprite
    );
    assert!(
        catalog
            .aircraft_appearance("SPRITEAIR")
            .unwrap()
            .model_file
            .is_none()
    );
    assert!(catalog.aircraft_appearance("TESTUNIT").is_none());
}

#[test]
fn catalog_projects_aircraft_no_shadow_yes_no_and_default_from_rules() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[AircraftTypes]\n0=NOSHADOWAIR\n1=SHADOWAIR\n2=DEFAULTAIR\n\
          [NOSHADOWAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\nNoShadow=yes\n\
          [SHADOWAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\nNoShadow=no\n\
          [DEFAULTAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[SHAREDART]\nVoxel=yes\nModel=aircraft.glb\nModelSize=256\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("aircraft.glb"),
        vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., &[]),
    )
    .unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);

    // All three AircraftTypes share valid ART/model data. NoShadow must be
    // projected from each Rules type, not inferred from that shared resource.
    for (id, expected) in [
        ("NOSHADOWAIR", true),
        ("SHADOWAIR", false),
        ("DEFAULTAIR", false),
    ] {
        let aircraft = catalog
            .aircraft_appearance(id)
            .unwrap_or_else(|| panic!("Catalog omitted AircraftTypes id {id}"));
        assert_eq!(aircraft.no_shadow, expected, "{id}: Rules NoShadow");
        assert!(
            aircraft.considered_aircraft,
            "{id}: must remain an aircraft"
        );
        assert_eq!(aircraft.model_source, AircraftModelSource::Glb, "{id}");
        assert_eq!(aircraft.model_file.as_deref(), Some("aircraft.glb"), "{id}");
    }
}

#[test]
fn catalog_aircraft_use_buffer_uses_exact_rules_id_with_shared_image() {
    use vera20k_core::{
        assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl},
        rules::{ini_parser::IniFile, process_owner::NativeScenarioRulesPrefix},
    };

    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[AircraftTypes]\n0=BUFFEREDAIR\n1=DIRECTAIR\n2=DEFAULTAIR\n3=NOARTAIR\n\
          [BUFFEREDAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\n\
          [DIRECTAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\n\
          [DEFAULTAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\n\
          [NOARTAIR]\nImage=SHAREDART\nVoxel=yes\nLocomotor=Fly\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[SHAREDART]\nVoxel=yes\nUseBuffer=yes\n\
          [BUFFEREDAIR]\nVoxel=yes\nUseBuffer=yes\n\
          [DIRECTAIR]\nVoxel=yes\nUseBuffer=no\n\
          [DEFAULTAIR]\nVoxel=yes\n",
    )
    .unwrap();
    fs::write(fixture.0.join("sharedart.vxl"), minimal_test_vxl()).unwrap();
    fs::write(fixture.0.join("sharedart.hva"), minimal_test_hva()).unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);

    // Build the independent production Rules/ART owner as in the installation
    // audit. The shared Image is deliberately buffered: using it as the getter
    // key would incorrectly enable all three false cases below.
    let mut owner = crate::mission_resources::rules_process_owner(&install.manager, None).unwrap();
    let map = IniFile::from_str("[Map]\nTheater=TEMPERATE\n");
    let (mut rules, _, art, _) = owner
        .load_scenario(NativeScenarioRulesPrefix::Campaign(None), &map)
        .unwrap()
        .into_parts();
    rules.install_art_data(crate::assets::art_registry(
        &install.manager,
        &art,
        install.theater.extension,
        "TEMPERATE",
    ));
    rules.bind_effect_assets(&install.manager, install.theater.extension, "TEMPERATE");
    assert!(rules.art().use_buffer("SHAREDART"));
    assert!(rules.art().exact_entry("NOARTAIR").is_none());

    let mut shared_binding = None;
    for (id, expected) in [
        ("BUFFEREDAIR", true),
        ("DIRECTAIR", false),
        ("DEFAULTAIR", false),
        ("NOARTAIR", false),
    ] {
        let object = rules.object(id).unwrap();
        assert_eq!(object.id, id);
        let native = rules.art().use_buffer(&object.id);
        assert_eq!(native, expected, "{id}: production exact-ID getter");
        let actual = catalog.aircraft_appearance(id).unwrap();
        assert_eq!(actual.image, "SHAREDART", "{id}");
        assert_eq!(actual.model_source, AircraftModelSource::Voxel, "{id}");
        assert!(
            actual
                .model_file
                .as_deref()
                .is_some_and(|file| file.eq_ignore_ascii_case("sharedart.vxl")),
            "{id}: shared VXL filename"
        );
        let binding = actual.bound_voxels.as_ref().expect("shared VXL binding");
        if let Some(first) = shared_binding {
            assert_eq!(binding, first, "{id}: identical Image/dependencies");
        } else {
            shared_binding = Some(binding);
        }
        assert_eq!(actual.use_buffer, native, "{id}: Catalog projection");
        assert_eq!(
            catalog
                .aircraft_appearance(&id.to_ascii_lowercase())
                .unwrap()
                .use_buffer,
            native,
            "{id}: case-insensitive Catalog lookup retains exact Rules identity"
        );
    }
}

/// Same installation-only override as the existing scene3d catalog audit.
/// No fixture overlays, exports, resource writes, or filename-based type probes.
#[test]
#[ignore = "read-only real installation audit; set RA2_MAP_SCENE3D_AUDIT_GAME_DIR (default D:/rc2/yl)"]
fn aircraft_real_installation_catalog_projection() -> anyhow::Result<()> {
    use crate::preview::{
        PaletteSelection, PreviewAction, PreviewOutput, PreviewRequest, PreviewService,
        PreviewSource,
        scene3d::{PartRole3d, Selection3d},
    };
    use anyhow::{Context, ensure};
    use std::{
        collections::BTreeSet,
        path::PathBuf,
        time::{Duration, Instant},
    };
    use vera20k_core::{
        assets::vxl_file::VxlFile,
        rules::{
            ini_parser::IniFile, object_type::ObjectCategory,
            process_owner::NativeScenarioRulesPrefix,
        },
    };

    let directory = std::env::var_os("RA2_MAP_SCENE3D_AUDIT_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("D:/rc2/yl"))
        .canonicalize()
        .context("aircraft installation directory; set RA2_MAP_SCENE3D_AUDIT_GAME_DIR")?;
    ensure!(
        directory.is_dir(),
        "aircraft installation must be a directory"
    );
    let view = crate::resource_view::ResourceView::open(&directory, None, &|| false)?;
    let (manager, theater) = view.manager_and_theater("TEMPERATE")?;
    let rules_root = manager.ini_roots().rules();
    let art_root = manager.ini_roots().art();
    let (_, rules_source) = manager
        .get_with_source_ref(rules_root)
        .with_context(|| format!("installation is missing selected Rules root {rules_root}"))?;
    let (_, art_source) = manager
        .get_with_source_ref(art_root)
        .with_context(|| format!("installation is missing selected ART root {art_root}"))?;
    eprintln!(
        "Aircraft installation={} Rules={rules_root} source={rules_source} ART={art_root} source={art_source}",
        directory.display()
    );

    let catalog = Catalog::load(&manager, &theater);
    // Use the same cold production owner and installation ART binding as the
    // catalog, retaining the Rules objects to check the projection against.
    let mut owner = crate::mission_resources::rules_process_owner(&manager, None)
        .map_err(anyhow::Error::msg)?;
    let map = IniFile::from_str("[Map]\nTheater=TEMPERATE\n");
    let (mut rules, _, art, _) = owner
        .load_scenario(NativeScenarioRulesPrefix::Campaign(None), &map)
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .into_parts();
    rules.install_art_data(crate::assets::art_registry(
        &manager,
        &art,
        theater.extension,
        "TEMPERATE",
    ));
    ensure!(
        !rules.aircraft_ids.is_empty(),
        "installation Rules root {rules_root} ({rules_source}) has no AircraftTypes"
    );
    rules.bind_effect_assets(&manager, theater.extension, "TEMPERATE");

    let expected_ids: BTreeSet<_> = rules
        .all_objects()
        .filter(|object| object.category == ObjectCategory::Aircraft)
        .map(|object| object.id.to_ascii_uppercase())
        .collect();
    let listed_ids: BTreeSet<_> = rules
        .aircraft_ids
        .iter()
        .map(|id| id.to_ascii_uppercase())
        .collect();
    assert_eq!(expected_ids, listed_ids, "AircraftTypes/category mismatch");
    assert_eq!(
        catalog
            .aircraft_appearances
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>(),
        expected_ids,
        "Catalog must project every production AircraftType and no other category"
    );
    let service = PreviewService::new(egui::Context::default())?;
    let preview_source = PreviewSource {
        directory: directory.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: view.revision.id().to_owned(),
    };
    let mut voxel_bindings = 0;
    let mut missing = Vec::new();
    for id in &rules.aircraft_ids {
        let object = rules
            .object(id)
            .with_context(|| format!("AircraftTypes id {id} has no production Rules object"))?;
        let actual = catalog
            .aircraft_appearance(id)
            .with_context(|| format!("Catalog omitted AircraftTypes id {id}"))?;
        assert_eq!(object.category, ObjectCategory::Aircraft, "{id}");
        assert_eq!(
            actual.considered_aircraft, object.considered_aircraft,
            "{id}"
        );
        assert_eq!(actual.locomotor, object.locomotor, "{id}");
        assert_eq!(actual.is_dropship, object.is_dropship, "{id}");
        assert_eq!(actual.shadow_index, object.voxel_shadow_index(), "{id}");
        assert_eq!(actual.no_shadow, object.no_shadow, "{id}");
        assert_eq!(actual.use_buffer, rules.art().use_buffer(id), "{id}");
        assert_eq!(
            actual.image,
            vera20k_core::rules::voxel_frame_catalog::voxel_image_id(id, Some(&rules)),
            "{id} must retain the production Rules Image identity"
        );
        let resolved = actual
            .model_file
            .as_deref()
            .and_then(|name| manager.get_with_source_ref(name));
        eprintln!(
            "Rules id={id} Rules source={rules_source} source={} model_file={} model_source={:?} ConsideredAircraft={}",
            resolved.map_or("MISSING", |(_, source)| source),
            actual.model_file.as_deref().unwrap_or("MISSING"),
            actual.model_source,
            actual.considered_aircraft
        );
        if actual.model_source == AircraftModelSource::Sprite {
            assert!(
                object.voxel_image_load().is_none(),
                "{id}: sprite-only aircraft unexpectedly requests a voxel load"
            );
            assert!(
                actual.model_file.is_none(),
                "{id}: sprite-only aircraft has a 3D model file"
            );
            assert!(
                actual.bound_voxels.is_none(),
                "{id}: sprite-only aircraft has voxel parts"
            );
            continue;
        }
        if actual.model_source == AircraftModelSource::Missing || resolved.is_none() {
            if actual.model_source == AircraftModelSource::Missing {
                assert!(
                    actual.bound_voxels.is_none(),
                    "{id}: missing model must not retain VXL parts"
                );
            }
            missing.push(id.as_str());
            continue;
        }
        let (bytes, source) = resolved.expect("checked above");
        ensure!(
            !bytes.is_empty(),
            "{id}: model payload is empty in {source}"
        );
        let bound = rules.loaded_voxel_model(id).with_context(|| {
            format!("{id}: projection claims a model but production has no binding")
        })?;
        match actual.model_source {
            AircraftModelSource::Voxel => {
                let main = bound
                    .main()
                    .with_context(|| format!("{id}: production has no main VXL binding"))?;
                ensure!(
                    bound.declared_model().is_none(),
                    "{id}: VXL/GLB source mismatch"
                );
                let name = actual.model_file.as_deref().expect("resolved above");
                let identity = main.identity().0;
                assert!(
                    name.eq_ignore_ascii_case(identity)
                        || name.eq_ignore_ascii_case(&format!("{identity}.vxl")),
                    "{id}: {name} is not the production bound VXL {identity}"
                );
                let parsed = VxlFile::from_bytes(bytes)
                    .with_context(|| format!("{id}: invalid VXL {name} from {source}"))?;
                ensure!(
                    !parsed.limbs.is_empty(),
                    "{id}: bound VXL {name} has no limbs"
                );
                assert_eq!(parsed.limb_count, main.vxl().limb_count, "{id}");
                assert_eq!(parsed.limbs.len(), main.vxl().limbs.len(), "{id}");
                let projected = actual
                    .bound_voxels
                    .as_ref()
                    .with_context(|| format!("{id}: VXL projection omitted exact Rules parts"))?;
                assert_eq!(projected.main.vxl, name, "{id}: main file mismatch");
                let mut expected_dependencies = BTreeSet::new();
                let mut expected_roles = Vec::new();
                for (role, projected_part, production_part) in [
                    (PartRole3d::Body, Some(&projected.main), Some(main)),
                    (
                        PartRole3d::Turret,
                        projected.auxiliary.as_ref(),
                        bound.auxiliary(),
                    ),
                    (
                        PartRole3d::Barrel,
                        projected.barrel.as_ref(),
                        bound.barrel(),
                    ),
                ] {
                    assert_eq!(
                        projected_part.is_some(),
                        production_part.is_some(),
                        "{id}: {role:?} presence"
                    );
                    let Some(part) = projected_part else { continue };
                    let production = production_part.expect("presence checked");
                    let (vxl_identity, hva_identity) = production.identity();
                    let filename = |identity: &str, suffix: &str| {
                        if identity.to_ascii_lowercase().ends_with(suffix) {
                            identity.to_owned()
                        } else {
                            format!("{identity}{suffix}")
                        }
                    };
                    assert_eq!(
                        part.vxl,
                        filename(vxl_identity, ".vxl"),
                        "{id}: {role:?} VXL identity"
                    );
                    assert_eq!(
                        part.hva,
                        hva_identity.map(|identity| filename(identity, ".hva")),
                        "{id}: {role:?} independent HVA identity"
                    );
                    for dependency in std::iter::once(part.vxl.as_str()).chain(part.hva.as_deref())
                    {
                        let (bytes, origin) =
                            manager.get_with_source_ref(dependency).with_context(|| {
                                format!("{id}: missing bound {role:?} dependency {dependency}")
                            })?;
                        ensure!(
                            !bytes.is_empty(),
                            "{id}: empty dependency {dependency} in {origin}"
                        );
                        eprintln!(
                            "Rules id={id} part={role:?} dependency={dependency} source={origin} bytes={}",
                            bytes.len()
                        );
                        expected_dependencies.insert(dependency.to_ascii_lowercase());
                    }
                    if let Some(hva_name) = &part.hva {
                        let hva = vera20k_core::assets::hva_file::HvaFile::from_bytes(
                            manager.get_ref(hva_name).context("bound HVA disappeared")?,
                        )
                        .with_context(|| format!("{id}: invalid bound HVA {hva_name}"))?;
                        let native = production
                            .hva()
                            .context("production HVA identity has no parsed HVA")?;
                        assert_eq!(
                            hva.frame_count, native.frame_count,
                            "{id}: {role:?} HVA frames"
                        );
                        assert_eq!(
                            hva.section_names, native.section_names,
                            "{id}: {role:?} HVA sections"
                        );
                    } else {
                        assert!(
                            production.hva().is_none(),
                            "{id}: rigid {role:?} unexpectedly has HVA"
                        );
                    }
                    for _ in &production.vxl().limbs {
                        expected_roles.push((
                            role,
                            production.hva().map_or(1, |hva| hva.frame_count as usize),
                        ));
                    }
                }
                let request_id = service.request(PreviewRequest {
                    mix: Default::default(),
                    source: preview_source.clone(),
                    refresh: false,
                    action: PreviewAction::Scene3d(Selection3d {
                        name: name.to_owned(),
                        bound_voxels: Some(projected.clone()),
                        // Enable raw discovery to prove exact bindings override it.
                        attach_companions: true,
                        hva: None,
                        palette: PaletteSelection::Unit,
                        vpl: None,
                    }),
                })?;
                let started = Instant::now();
                let response = loop {
                    if let Some(response) = service.try_recv()? {
                        break response;
                    }
                    ensure!(
                        started.elapsed() < Duration::from_secs(120),
                        "{id}: exact-bound preview worker timed out"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                };
                assert_eq!(response.id, request_id, "{id}: stale worker response");
                response
                    .catalog
                    .with_context(|| format!("{id}: worker catalog failed"))?;
                let PreviewOutput::Scene3d(scene) = response
                    .result
                    .with_context(|| format!("{id}: exact-bound preview decode failed"))?
                else {
                    anyhow::bail!("{id}: worker returned a non-3D response");
                };
                let actual_dependencies: BTreeSet<_> = scene
                    .dependencies
                    .iter()
                    .filter(|dependency| {
                        let name = dependency.name.to_ascii_lowercase();
                        name.ends_with(".vxl") || name.ends_with(".hva")
                    })
                    .map(|dependency| dependency.name.to_ascii_lowercase())
                    .collect();
                assert_eq!(
                    actual_dependencies, expected_dependencies,
                    "{id}: preview must use exactly Rules-bound VXL/HVA dependencies"
                );
                for dependency in &scene.dependencies {
                    let (bytes, origin) = manager
                        .get_with_source_ref(&dependency.name)
                        .with_context(|| {
                            format!("{id}: preview dependency {} is missing", dependency.name)
                        })?;
                    assert_eq!(
                        dependency.source, origin,
                        "{id}: {} source",
                        dependency.name
                    );
                    assert_eq!(
                        dependency.bytes,
                        bytes.len(),
                        "{id}: {} bytes",
                        dependency.name
                    );
                }
                assert_eq!(scene.parts.len(), expected_roles.len(), "{id}: limb count");
                for (part, (role, frames)) in scene.parts.iter().zip(expected_roles) {
                    assert_eq!(part.role, role, "{id}: preview role");
                    assert_eq!(part.poses.len(), frames, "{id}: {role:?} HVA/rigid poses");
                }
                voxel_bindings += 1;
            }
            AircraftModelSource::Glb => {
                assert!(
                    actual.bound_voxels.is_none(),
                    "{id}: GLB must not project VXL parts"
                );
                let declared = bound
                    .declared_model()
                    .with_context(|| format!("{id}: production has no declared GLB binding"))?;
                assert_eq!(
                    actual.model_file.as_deref(),
                    Some(declared.decl.file.as_str()),
                    "{id}"
                );
                assert_eq!(
                    actual.art_section.as_deref(),
                    Some(declared.section.as_str()),
                    "{id}"
                );
            }
            AircraftModelSource::Sprite => unreachable!("handled above"),
            AircraftModelSource::Missing => unreachable!("reported above"),
        }
    }
    ensure!(
        missing.is_empty(),
        "AircraftTypes have missing production model bindings/resources: {} (Rules {rules_root} from {rules_source})",
        missing.join(", ")
    );
    ensure!(
        voxel_bindings > 0,
        "installation has no validated production AircraftTypes VXL binding"
    );
    eprintln!(
        "AircraftTypes={} validated VXL bindings={voxel_bindings}",
        expected_ids.len()
    );
    Ok(())
}
