//! Included by model3d_backend.rs; no edits to the shared scene3d_tests module.
use super::*;
use crate::test_support::Fixture;
use serde_json::json;
use std::{cell::Cell, fs};
use vera20k_core::assets::picture_file::{test_picture, test_webp};

fn selection(name: &str) -> model3d::ModelSelection3d {
    model3d::ModelSelection3d {
        name: name.into(),
        load_sidecars: true,
    }
}
fn backend(fixture: &Fixture, limits: PreviewLimits) -> Backend {
    Backend::open(
        &PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        },
        limits,
        &|| false,
    )
    .unwrap()
}
fn triangle() -> (Value, Vec<u8>) {
    let bin: Vec<u8> = [0.0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    (
        json!({
            "asset":{"version":"2.0"}, "buffers":[{"byteLength":36}],
            "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "nodes":[{"mesh":0}], "scenes":[{"nodes":[0]}], "scene":0,
        }),
        bin,
    )
}
fn accessor(
    doc: &mut Value,
    bin: &mut Vec<u8>,
    kind: &str,
    components: usize,
    values: &[f32],
) -> usize {
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let start = bin.len();
    bin.extend(values.iter().copied().flat_map(f32::to_le_bytes));
    let views = doc["bufferViews"].as_array_mut().unwrap();
    let view = views.len();
    views.push(json!({"buffer":0,"byteOffset":start,"byteLength":values.len()*4}));
    let accessors = doc["accessors"].as_array_mut().unwrap();
    let index = accessors.len();
    accessors.push(
        json!({"bufferView":view,"componentType":5126,"count":values.len()/components,"type":kind}),
    );
    index
}
fn glb(mut doc: Value, mut bin: Vec<u8>) -> Vec<u8> {
    if let Some(buffer) = doc
        .get_mut("buffers")
        .and_then(Value::as_array_mut)
        .and_then(|a| a.first_mut())
    {
        buffer["byteLength"] = json!(bin.len());
    }
    let mut json = serde_json::to_vec(&doc).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut bytes = Vec::new();
    for word in [0x46546c67, 2, total as u32, json.len() as u32, 0x4e4f534a] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(json);
    bytes.extend((bin.len() as u32).to_le_bytes());
    bytes.extend(0x004e4942u32.to_le_bytes());
    bytes.extend(bin);
    bytes
}
fn put(fixture: &Fixture, name: &str, doc: Value, bin: Vec<u8>) {
    fs::write(fixture.0.join(name), glb(doc, bin)).unwrap();
}
fn preflight_error(doc: Value, bin: Vec<u8>, limits: PreviewLimits) -> String {
    let mut budget = Budget {
        limit: limits.max_cached_bytes,
        used: 0,
    };
    match preflight_glb(&glb(doc, bin), limits, &mut budget, &|| false) {
        Ok(_) => panic!("preflight unexpectedly accepted invalid input"),
        Err(error) => format!("{error:#}"),
    }
}
fn attach_png(doc: &mut Value, bin: &mut Vec<u8>, png: &[u8]) {
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let start = bin.len();
    bin.extend_from_slice(png);
    let views = doc["bufferViews"].as_array_mut().unwrap();
    let index = views.len();
    views.push(json!({"buffer":0,"byteOffset":start,"byteLength":png.len()}));
    doc["images"] = json!([{"bufferView":index,"mimeType":"image/png"}]);
    doc["textures"] = json!([{"source":0}]);
    doc["materials"] = json!([{
        "pbrMetallicRoughness":{"baseColorFactor":[0.5,1,1,0.75],"baseColorTexture":{"index":0}},
        "normalTexture":{"index":0},"emissiveTexture":{"index":0},
        "emissiveFactor":[0.1,0.2,0.3],"alphaMode":"MASK","alphaCutoff":0.25,
    }]);
    doc["meshes"][0]["primitives"][0]["material"] = json!(0);
    let uv = accessor(doc, bin, "VEC2", 2, &[0., 0., 1., 0., 0., 1.]);
    doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(uv);
}

#[test]
fn model_static_retains_core_geometry_and_exact_source_dependencies() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "triangle.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model(&selection("triangle.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.instances.len(), 1);
    let instance = &scene.instances[0];
    assert_eq!(
        (instance.node, instance.mesh, instance.primitive),
        (0, 0, 0)
    );
    assert_eq!(scene.model.meshes[0].primitives[0].indices, [0, 1, 2]);
    assert_eq!(scene.rest_bounds.unwrap().max, [1., 1., 0.]);
    assert_eq!(scene.dependencies.len(), 1);
    assert_eq!(scene.dependencies[0].name, "triangle.glb");
    assert_eq!(scene.dependencies[0].source, scene.source);
    assert_eq!(
        scene.dependencies[0].bytes,
        fs::metadata(fixture.0.join("triangle.glb")).unwrap().len() as usize
    );
    assert!(scene.clips.is_empty());
    assert!(scene.warnings.iter().any(|warning| {
        warning
            .to_string()
            .contains("game axis conversion are not applied")
    }));
    assert!(!scene.warnings.iter().any(|warning| {
        warning
            .to_string()
            .contains("inspection uses game Z-up axis only")
    }));
    assert!(scene.animation_bounds.is_none());
    assert!(scene.memory_bytes <= PreviewLimits::default().max_cached_bytes);
}

#[test]
fn model_default_scene_instances_share_mesh_and_inherit_parent_pose() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, bin) = triangle();
    doc["nodes"] = json!([
        {"translation":[3,4,5],"children":[1,2]},
        {"mesh":0,"translation":[1,0,0]},
        {"mesh":0,"translation":[0,2,0]},
        {"mesh":0,"translation":[900,900,900]},
    ]);
    put(&fixture, "tree.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model(&selection("tree.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.instances.len(), 2);
    for (index, instance) in scene.instances.iter().enumerate() {
        assert_eq!(instance.mesh, 0);
        assert_eq!(instance.primitive, 0);
        assert_ne!(instance.node, 3);
        let matrix = scene.instance_world_matrix(index, None, 0.).unwrap();
        assert_eq!(matrix, scene.model.world_matrix_at(instance.node, None));
        assert_eq!(matrix, instance.rest_world);
    }
    let bounds = scene.rest_bounds.unwrap();
    assert_eq!(bounds.min, [3., 4., 5.]);
    assert_eq!(bounds.max, [5., 7., 5.]);
}

#[test]
fn model_uneven_real_keys_and_animated_parent_sample_engine_pose() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    doc["nodes"] = json!([{"children":[1],"translation":[3,0,0]},{"mesh":0}]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 0.1, 2.]);
    let translations = accessor(
        &mut doc,
        &mut bin,
        "VEC3",
        3,
        &[0., 0., 0., 10., 0., 0., 20., 0., 0.],
    );
    doc["animations"] = json!([{"name":"uneven-parent",
        "samplers":[{"input":times,"output":translations,"interpolation":"LINEAR"}],
        "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}],
    }]);
    put(&fixture, "animated.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model(&selection("animated.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.clips[0].frame_times, [0., 0.1, 2.]);
    assert_eq!(scene.clips[0].time_range, [0., 2.]);
    assert_eq!(scene.clips[0].duration, 2.);
    assert_eq!(scene.instance_world_matrix(0, None, 0.).unwrap()[12], 3.);
    assert!((scene.instance_world_matrix(0, Some(0), 0.05).unwrap()[12] - 5.).abs() < 1e-5);
    assert_eq!(
        scene.instance_world_matrix(0, Some(0), 99.).unwrap()[12],
        20.
    );
    assert_eq!(
        scene.instance_world_matrix(0, Some(0), -1.).unwrap()[12],
        0.
    );
    assert!(scene.instance_world_matrix(99, None, 0.).is_err());
    assert!(scene.instance_world_matrix(0, Some(9), 0.).is_err());
    assert!(scene.instance_world_matrix(0, None, f32::NAN).is_err());
    assert!(scene.animation_bounds.is_none());
}

#[test]
fn model_embedded_png_uv_and_material_fields_are_not_flattened() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &test_picture(2, 1, None));
    put(&fixture, "image.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model(&selection("image.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.model.images[0].width, 2);
    assert_eq!(scene.model.images[0].rgba, [0; 8]);
    assert_eq!(
        scene.model.meshes[0].primitives[0].uvs.as_ref().unwrap()[1],
        [1., 0.]
    );
    let material = &scene.model.materials[0];
    assert_eq!(material.base_color_factor, [0.5, 1., 1., 0.75]);
    assert_eq!(material.base_color_texture.unwrap().image, 0);
    assert_eq!(material.normal_texture.unwrap().image, 0);
    assert_eq!(material.emissive_texture.unwrap().image, 0);
    assert_eq!(material.alpha_mode, model_file::AlphaMode::Mask);
    assert_eq!(material.alpha_cutoff, 0.25);
}

#[test]
fn model_sidecar_png_wins_and_missing_png_uses_webp_vfs_source() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "side.glb", doc, bin);
    fs::write(fixture.0.join("side.texture.png"), test_picture(2, 1, None)).unwrap();
    let webp = test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![4, 5, 6, 255])]);
    fs::write(fixture.0.join("side.texture.webp"), &webp).unwrap();
    fs::write(fixture.0.join("side.normals.webp"), &webp).unwrap();
    let factory = Arc::new(sidecar_test_support::TestFactory::default());
    let mut backend = backend(&fixture, PreviewLimits::default());
    backend.set_picture_factory(factory.clone());
    let scene = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap();
    assert_eq!(factory.counts(), [1, 1, 1]);
    let color = scene.sidecars.base_color.as_ref().unwrap();
    assert_eq!(color.name, "side.texture.png");
    assert_eq!(color.image.width, 2);
    let normal = scene.sidecars.normals.as_ref().unwrap();
    assert_eq!(normal.name, "side.normals.webp");
    assert_eq!(normal.image.rgba, [4, 5, 6, 255]);
    assert!(
        scene
            .dependencies
            .iter()
            .any(|d| d.name == normal.name && d.source == normal.source)
    );
    assert!(
        !scene
            .dependencies
            .iter()
            .any(|d| d.name == "side.texture.webp")
    );
}

#[test]
fn model_sidecar_image_has_own_pixel_limit_and_charges_all_frames() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &test_picture(2, 2, None));
    put(&fixture, "masked.glb", doc, bin);
    let mask = fixture.0.join("masked.mask.png");
    fs::write(&mask, test_picture(2, 2, None)).unwrap();
    let mut backend = backend(
        &fixture,
        PreviewLimits {
            max_pixels: 4,
            ..PreviewLimits::default()
        },
    );
    let selection = selection("masked.glb");
    let scene = backend.decode_model(&selection, &|| false).unwrap();
    assert_eq!(scene.model.images[0].rgba.len(), 16);
    assert_eq!(scene.sidecars.mask.as_ref().unwrap().image.rgba.len(), 16);

    fs::write(mask, test_picture(2, 2, Some(2))).unwrap();
    let error = backend.decode_model(&selection, &|| false).unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("masked.mask.png"), "{diagnostic}");
    assert!(diagnostic.contains("pixel limit"), "{diagnostic}");
}

#[test]
fn model_png_decode_budget_reuses_still_scratch_between_textures() {
    const SIDE: u32 = 2048;
    const RGBA_BYTES: usize = SIDE as usize * SIDE as usize * 4;
    let fixture = Fixture::with_startup_archives();
    let png = test_picture(SIDE, SIDE, None);
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &png);
    put(&fixture, "large.glb", doc, bin);
    fs::write(fixture.0.join("large.normals.png"), &png).unwrap();
    fs::write(fixture.0.join("large.mask.png"), &png).unwrap();
    let selection = selection("large.glb");
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection, &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    for image in [
        &payload.model.images[0],
        payload.sidecars.normals.as_ref().unwrap().image.as_ref(),
        payload.sidecars.mask.as_ref().unwrap().image.as_ref(),
    ] {
        assert_eq!((image.width, image.height), (SIDE, SIDE));
        assert_eq!(image.rgba.len(), RGBA_BYTES);
    }
    let names: Vec<_> = payload
        .dependencies
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names, ["large.glb", "large.normals.png", "large.mask.png"]);
    let source_bytes: usize = payload.dependencies.iter().map(|d| d.bytes).sum();
    let glb_bytes = fs::metadata(fixture.0.join("large.glb")).unwrap().len() as usize;
    assert_eq!(source_bytes, glb_bytes + 2 * png.len());
    assert!(payload.memory_bytes >= 3 * RGBA_BYTES + source_bytes);
    assert!(payload.memory_bytes < 4 * RGBA_BYTES);
    drop(scene);

    // This fits the embedded image and the normal sidecar, while decoding
    // the mask needs at least 32 MiB retained plus 48 MiB of live buffers.
    let error = backend(
        &fixture,
        PreviewLimits {
            max_cached_bytes: 72 << 20,
            ..PreviewLimits::default()
        },
    )
    .decode_model_scene3d(&selection, &|| false)
    .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("large.mask.png"), "{diagnostic}");
    assert!(
        diagnostic.contains(tr!(model.budget_glb_image_decode)),
        "{diagnostic}"
    );
}

#[test]
fn model_corrupt_present_sidecar_errors_and_disabled_sidecars_are_not_read() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "side.glb", doc, bin);
    fs::write(fixture.0.join("side.texture.png"), b"invalid PNG").unwrap();
    fs::write(
        fixture.0.join("side.texture.webp"),
        test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![0; 4])]),
    )
    .unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    assert!(
        backend
            .decode_model(&selection("side.glb"), &|| false)
            .is_err()
    );
    let scene = backend
        .decode_model(
            &model3d::ModelSelection3d {
                name: "side.glb".into(),
                load_sidecars: false,
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(scene.dependencies.len(), 1);
    assert!(scene.sidecars.base_color.is_none());
}

#[test]
fn model_preflight_rejects_required_extensions_and_unsupported_structures() {
    for (change, expected) in [
        (
            json!({"extensionsRequired":["KHR_draco_mesh_compression"]}),
            "required extension",
        ),
        (
            json!({"extensionsRequired":["EXT_meshopt_compression"]}),
            "required extension",
        ),
        (
            json!({"extensionsRequired":["KHR_texture_basisu"]}),
            "required extension",
        ),
        (
            json!({"extensionsRequired":["unknown_required"]}),
            "required extension",
        ),
        (json!({"skins":[{}]}), "skins"),
        (json!({"buffers":[{"uri":"outside.bin"}]}), "URI buffers"),
        (json!({"images":[{"uri":"outside.png"}]}), "URI images"),
    ] {
        let (mut doc, bin) = triangle();
        for (key, value) in change.as_object().unwrap() {
            doc[key] = value.clone();
        }
        assert!(
            preflight_error(doc, bin, PreviewLimits::default()).contains(expected),
            "{expected}"
        );
    }
    let (mut doc, bin) = triangle();
    doc["accessors"][0]["sparse"] = json!({});
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("sparse"));
    let (mut doc, bin) = triangle();
    doc["meshes"][0]["primitives"][0]["targets"] = json!([{}]);
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("morph"));
}

#[test]
fn model_zero_backed_huge_accessor_and_alias_totals_fail_before_core() {
    let (mut doc, bin) = triangle();
    doc["accessors"][0]
        .as_object_mut()
        .unwrap()
        .remove("bufferView");
    doc["accessors"][0]["count"] = json!(u64::MAX);
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("accessor"));
    let (mut doc, bin) = triangle();
    doc["accessors"][0]
        .as_object_mut()
        .unwrap()
        .remove("bufferView");
    doc["accessors"][0]["count"] = json!(600_000);
    let primitive = doc["meshes"][0]["primitives"][0].clone();
    doc["meshes"][0]["primitives"] = json!([primitive.clone(), primitive]);
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("cumulative vertex"));
}

#[test]
fn model_image_limits_compressed_metadata_and_apng_frame_bombs_fail_preflight() {
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &test_picture(2, 2, None));
    let limits = PreviewLimits {
        max_pixels: 3,
        ..PreviewLimits::default()
    };
    assert!(preflight_error(doc, bin, limits).contains("pixel limit"));
    let mut png = test_picture(1, 1, Some(2));
    let at = png.windows(4).position(|w| w == b"acTL").unwrap() + 4;
    png[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &png);
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("frame limit"));
    let mut png = test_picture(1, 1, None);
    let mut ancillary = Vec::new();
    ancillary.extend(1u32.to_be_bytes());
    ancillary.extend(b"zTXt");
    ancillary.push(0);
    ancillary.extend([0; 4]);
    png.splice(33..33, ancillary);
    let (mut doc, mut bin) = triangle();
    attach_png(&mut doc, &mut bin, &png);
    assert!(preflight_error(doc, bin, PreviewLimits::default()).contains("metadata unsupported"));
}

#[test]
fn model_animation_repeated_channels_are_budgeted_and_cubic_is_rejected() {
    let (mut doc, mut bin) = triangle();
    let input = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let output = accessor(&mut doc, &mut bin, "VEC3", 3, &[0., 0., 0., 1., 0., 0.]);
    doc["animations"] = json!([{"samplers":[{"input":input,"output":output,"interpolation":"CUBICSPLINE"}],
        "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]);
    assert!(
        preflight_error(doc.clone(), bin.clone(), PreviewLimits::default())
            .contains("interpolation")
    );
    doc["animations"][0]["samplers"][0]["interpolation"] = json!("STEP");
    let limits = PreviewLimits {
        max_frames: 1,
        ..PreviewLimits::default()
    };
    assert!(preflight_error(doc, bin, limits).contains("frame limit"));
}

#[test]
fn model_budget_precedes_parser_and_cancelled_snapshot_does_not_poison_retry() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "retry.glb", doc.clone(), bin.clone());
    let mut small = backend(
        &fixture,
        PreviewLimits {
            max_cached_bytes: 16384,
            ..PreviewLimits::default()
        },
    );
    assert!(
        small
            .decode_model(&selection("retry.glb"), &|| false)
            .is_err()
    );
    let mut backend = backend(&fixture, PreviewLimits::default());
    let calls = Cell::new(0);
    assert!(
        backend
            .decode_model(&selection("retry.glb"), &|| {
                let next = calls.get() + 1;
                calls.set(next);
                next >= 4
            })
            .is_err()
    );
    let mut changed = doc;
    changed["nodes"][0]["translation"] = json!([7, 0, 0]);
    put(&fixture, "retry.glb", changed, bin);
    let scene = backend
        .decode_model(&selection("retry.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.instance_world_matrix(0, None, 0.).unwrap()[12], 7.);
}

#[test]
fn model_preflight_observes_cancellation_inside_large_metadata_walk() {
    let (mut doc, bin) = triangle();
    let mut nodes = vec![json!({}); 512];
    nodes[0] = json!({"mesh":0});
    doc["nodes"] = json!(nodes);
    let calls = Cell::new(0);
    let mut budget = Budget {
        limit: 128 << 20,
        used: 0,
    };
    // Accessor checks and image/geometry loops also call the same token.
    let bytes = glb(doc, bin);
    let error = match preflight_glb(&bytes, PreviewLimits::default(), &mut budget, &|| {
        let next = calls.get() + 1;
        calls.set(next);
        next >= 3
    }) {
        Ok(_) => panic!("cancellation ignored"),
        Err(e) => e,
    };
    assert!(format!("{error:#}").contains("取消"));
}

#[test]
fn model_invalid_tree_nonfinite_attribute_and_truncated_source_fail_explicitly() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, bin) = triangle();
    doc["nodes"][0]["children"] = json!([0]);
    put(&fixture, "bad.glb", doc, bin);
    let mut backend = backend(&fixture, PreviewLimits::default());
    assert!(
        backend
            .decode_model(&selection("bad.glb"), &|| false)
            .is_err()
    );
    let (mut doc, mut bin) = triangle();
    let normal = accessor(
        &mut doc,
        &mut bin,
        "VEC3",
        3,
        &[f32::NAN, 0., 0., 0., 0., 1., 0., 0., 1.],
    );
    doc["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(normal);
    put(&fixture, "bad.glb", doc, bin);
    assert!(
        backend
            .decode_model(&selection("bad.glb"), &|| false)
            .is_err()
    );
    fs::write(fixture.0.join("bad.glb"), b"glTF").unwrap();
    assert!(
        backend
            .decode_model(&selection("bad.glb"), &|| false)
            .is_err()
    );
}

#[test]
#[ignore = "External real fixture; copies drone1.glb through normal Backend VFS, no game body/ModelSize coverage"]
fn model_real_drone_retains_png_and_all_four_rotor_channels() {
    let fixture = Fixture::with_startup_archives();
    let path =
        std::path::Path::new("D:/Projects/cesium/digitalFarm/public/static/model/drone/drone1.glb");
    fs::copy(path, fixture.0.join("drone.glb")).expect("real drone fixture must exist");
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model(&selection("drone.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.model.nodes.len(), 5);
    assert_eq!(scene.instances.len(), 5);
    assert_eq!(scene.model.images[0].width, 2048);
    assert_eq!(scene.model.images[0].height, 2048);
    assert_eq!(scene.model.animations[0].channels.len(), 4);
    assert_eq!(scene.clips[0].frame_times.len(), 21);
    for (index, instance) in scene.instances.iter().enumerate() {
        assert_eq!(
            scene.instance_world_matrix(index, Some(0), 0.25).unwrap(),
            scene.model.world_matrix_at(instance.node, Some((0, 0.25)))
        );
    }
}

#[test]
fn model_common_scene_preserves_raw_local_bounds_and_root_once() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    let (mut doc, _) = triangle();
    let bin = [1.0f32, 2., 3., 5., 2., 3., 1., 7., 11.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    doc["nodes"] = json!([{"mesh":0,"name":"named","translation":[10,20,30],"scale":[2,3,4]}]);
    put(&fixture, "axes.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("axes.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    assert_eq!(scene.parts.len(), 1);
    let part = &scene.parts[0];
    assert!(part.name.starts_with("named"));
    assert!(part.vertices.is_empty() && part.indices.is_empty());
    assert_eq!(part.bounds, Some(([1., 2., 3.], [5., 7., 11.])));
    assert_eq!(
        part.animation_bounds,
        Some(([42., 12., 26.], [74., 20., 41.]))
    );
    assert_eq!(payload.animation_bounds.unwrap().min, [12., 26., 42.]);
    assert_eq!(payload.rest_bounds.unwrap().max, [20., 41., 74.]);
    let auxiliary: [f32; 16] = std::array::from_fn(|i| part.poses[0][i / 4][i % 4]);
    let raw = payload.instance_world_matrix(0, None, 0.).unwrap();
    assert_eq!(
        model_file::transform_point(&auxiliary, [1., 2., 3.]),
        zup_point(model_file::transform_point(&raw, [1., 2., 3.]))
    );
    assert_eq!(scene.geometry_bytes, 48);
    assert_eq!(scene.voxel_count, 0);
    assert_eq!(scene.frame_count, 1);
    assert!(scene.palette_name.is_empty());
    assert_eq!(scene.dependencies[0].source, payload.dependencies[0].source);
    let coordinate_warning = "Raw GLB origin/units; inspection uses game Z-up axis only; ART ModelSize/mounts/body roles not applied";
    assert!(
        scene
            .warnings
            .iter()
            .any(|warning| warning.to_string() == coordinate_warning)
    );
    assert!(
        payload
            .warnings
            .iter()
            .any(|warning| warning.to_string() == coordinate_warning)
    );
    assert!(!scene.warnings.iter().any(|warning| {
        warning
            .to_string()
            .contains("game axis conversion are not applied")
    }));
    assert_eq!(scene.warnings, payload.warnings);
}

#[test]
fn cached_model_warnings_follow_display_language_across_wrapping() {
    use ra2_map_i18n::{Language, enter};

    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "localized.glb", doc, bin);
    let limits = PreviewLimits::default();
    let mut backend = backend(&fixture, limits);
    let _english = enter(Language::English);
    let raw = backend
        .decode_model(&selection("localized.glb"), &|| false)
        .unwrap();
    assert!(raw.warnings.contains(&raw_model_note()));
    let scene = {
        let _chinese = enter(Language::Chinese);
        let scene = wrap_model_scene3d(raw, limits, &|| false).unwrap();
        assert!(!scene.warnings.contains(&raw_model_note()));
        assert!(
            scene
                .warnings
                .iter()
                .any(|w| w.to_string().contains("使用 GLB 原始原点和单位"))
        );
        scene
    };
    let model = scene.model.as_ref().unwrap();
    assert_eq!(scene.warnings, model.warnings);
    assert!(
        model
            .warnings
            .iter()
            .any(|w| w.to_string().contains("Raw GLB origin/units"))
    );
}

#[test]
fn model_common_parts_match_primitive_instances_without_mesh_box_aliasing() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    let position = accessor(
        &mut doc,
        &mut bin,
        "VEC3",
        3,
        &[10., 20., 30., 11., 20., 30., 10., 21., 30.],
    );
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .unwrap()
        .push(json!({"attributes":{"POSITION":position}}));
    doc["nodes"] = json!([{"children":[1,2]}, {"mesh":0}, {"mesh":0,"translation":[5,0,0]}]);
    put(&fixture, "instances.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("instances.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    assert_eq!(scene.parts.len(), 4);
    assert_eq!(scene.geometry_bytes, 96); // shared meshes counted once
    for (part, instance) in scene.parts.iter().zip(&payload.instances) {
        let expected = if instance.primitive == 0 {
            [0.; 3]
        } else {
            [10., 20., 30.]
        };
        assert_eq!(part.bounds.unwrap().0, expected);
        assert!(part.vertices.is_empty());
        assert_eq!(part.poses.len(), 1);
    }
}

#[test]
fn model_all_clip_envelope_covers_between_key_rotation_and_nonunit_endpoints() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    doc["nodes"] = json!([{"translation":[7,11,13],"scale":[2,3,4],"children":[1]}, {"mesh":0}]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 2.]);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let rotations = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., -half, half, 0., 0., half, half],
    );
    let uneven = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 0.1, 2.]);
    let nonunit = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., 2., 1., 0., 0., 0., 1., 0., 0., -2., 1.],
    );
    let scales = accessor(&mut doc, &mut bin, "VEC3", 3, &[1., 1., 1., -5., 2., 3.]);
    doc["animations"] = json!([
        {"samplers":[{"input":times,"output":rotations}],
         "channels":[{"sampler":0,"target":{"node":1,"path":"rotation"}}]},
        {"samplers":[{"input":uneven,"output":nonunit,"interpolation":"STEP"},
                     {"input":times,"output":scales}],
         "channels":[{"sampler":0,"target":{"node":1,"path":"rotation"}},
                     {"sampler":1,"target":{"node":0,"path":"scale"}}]}
    ]);
    put(&fixture, "sweep.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("sweep.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    assert_eq!(scene.frame_count, 3);
    assert_eq!(payload.clips[1].frame_times, [0., 0.1, 2.]);
    assert_eq!(scene.parts[0].poses.len(), 1);
    let bounds = payload.animation_bounds.unwrap();
    let local = ModelBounds {
        min: [0.; 3],
        max: [1., 1., 0.],
    };
    for clip in 0..2 {
        let selected = payload.instances[0].animation_bounds[clip].unwrap();
        for step in 0..=200 {
            let matrix = payload
                .instance_world_matrix(0, Some(clip), step as f32 * 0.01)
                .unwrap();
            for corner in corners(local) {
                let point = model_file::transform_point(&matrix, corner);
                for axis in 0..3 {
                    assert!(point[axis] >= bounds.min[axis] && point[axis] <= bounds.max[axis]);
                    assert!(point[axis] >= selected.min[axis] && point[axis] <= selected.max[axis]);
                }
            }
        }
    }
    // The first clip's endpoints have x<=7, while its midpoint reaches x=9.
    let middle = model_file::transform_point(
        &payload.instance_world_matrix(0, Some(0), 1.).unwrap(),
        [1., 0., 0.],
    );
    assert!(middle[0] > 8.9 && middle[0] <= bounds.max[0]);
    assert!(quaternion_gain([0., 0., 2., 1.]) > 8.);
    assert!(
        !scene
            .warnings
            .iter()
            .any(|w| w.to_string().contains("rest pose only"))
    );
}

#[test]
fn model_matrix_shear_envelope_and_unrepresentable_sweep_are_explicit() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    doc["nodes"] = json!([{"matrix":[1,0,0,0,2,1,0,0,0,0,1,0,3,4,5,1],"children":[1]}, {"mesh":0}]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let translations = accessor(&mut doc, &mut bin, "VEC3", 3, &[0., 0., 0., 2., 3., 4.]);
    doc["animations"] = json!([{"samplers":[{"input":times,"output":translations}],
        "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}]);
    put(&fixture, "shear.glb", doc.clone(), bin.clone());
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("shear.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    let bounds = payload.animation_bounds.unwrap();
    for step in 0..=10 {
        let matrix = payload
            .instance_world_matrix(0, Some(0), step as f32 / 10.)
            .unwrap();
        for corner in corners(ModelBounds {
            min: [0.; 3],
            max: [1., 1., 0.],
        }) {
            let point = model_file::transform_point(&matrix, corner);
            assert!(
                (0..3)
                    .all(|axis| point[axis] >= bounds.min[axis] && point[axis] <= bounds.max[axis])
            );
        }
    }
    let view = doc["accessors"][translations]["bufferView"]
        .as_u64()
        .unwrap() as usize;
    let offset = doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
    bin[offset + 12..offset + 16].copy_from_slice(&1.0e7f32.to_le_bytes());
    put(&fixture, "outside.glb", doc, bin);
    let error = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("outside.glb"), &|| false)
        .unwrap_err();
    assert!(format!("{error:#}").contains("animation envelope"));
}

#[test]
fn model_wrapper_budget_and_cancellation_precede_publication() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "bounded.glb", doc, bin);
    let mut backend = backend(&fixture, PreviewLimits::default());
    let raw = backend
        .decode_model(&selection("bounded.glb"), &|| false)
        .unwrap();
    let limits = PreviewLimits {
        max_cached_bytes: raw.memory_bytes,
        ..PreviewLimits::default()
    };
    assert!(
        format!(
            "{:#}",
            wrap_model_scene3d(raw, limits, &|| false).unwrap_err()
        )
        .contains("预算")
    );
    let raw = backend
        .decode_model(&selection("bounded.glb"), &|| false)
        .unwrap();
    let calls = Cell::new(0usize);
    let error = wrap_model_scene3d(raw, PreviewLimits::default(), &|| {
        calls.set(calls.get() + 1);
        calls.get() >= 4
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("取消"));
    assert!(
        backend
            .decode_model_scene3d(&selection("bounded.glb"), &|| false)
            .is_ok()
    );
}

#[test]
fn model_worker_routes_glb_to_scene_and_wrong_cpu_decode_rejects_before_palette() {
    use std::time::{Duration, Instant};
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "worker.glb", doc, bin);
    let mut backend = backend(&fixture, PreviewLimits::default());
    assert_eq!(
        backend
            .catalog
            .search("worker.glb", Some(AssetKind::Model))
            .count(),
        1
    );
    let wrong = PreviewSelection {
        kind: AssetKind::Model,
        name: "worker.glb".into(),
        index: 0,
        options: Default::default(),
        palette: PaletteSelection::Named("../invalid.pal".into()),
    };
    assert!(
        format!("{:#}", backend.decode(&wrong, &|| false).err().unwrap())
            .contains("PreviewAction::Model3d")
    );
    let service = crate::preview::PreviewService::new(egui::Context::default()).unwrap();
    service
        .request(PreviewRequest {
            mix: Default::default(),
            source: backend.source.clone(),
            refresh: false,
            action: PreviewAction::Model3d(selection("worker.glb")),
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let response = loop {
        if let Some(response) = service.try_recv().unwrap() {
            break response;
        }
        assert!(Instant::now() < deadline, "GLB worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(response.catalog.is_ok());
    match response.result.unwrap() {
        PreviewOutput::Scene3d(scene) => assert!(scene.model.is_some()),
        _ => panic!("Model3d must return the common Scene3d output"),
    }
}

#[test]
fn model_core_linear_rotation_underflow_reproduces_old_leak_and_is_rejected() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let unit = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., 0., 1., 0., 0., 0., 1.],
    );
    let tiny = 3.1e-23f32;
    let values = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., tiny, 0., 0., 0., tiny, 0.],
    );
    // Put the unsafe channel in clip 1, not just the default first clip.
    doc["animations"] = json!([
        {"samplers":[{"input":times,"output":unit}],
         "channels":[{"sampler":0,"target":{"node":0,"path":"rotation"}}]},
        {"samplers":[{"input":times,"output":values,"interpolation":"LINEAR"}],
         "channels":[{"sampler":0,"target":{"node":0,"path":"rotation"}}]}
    ]);
    let bytes = glb(doc, bin);
    let core = Model::from_glb(&bytes).unwrap();
    let before = core.clone();
    // Call the actual pinned core slerp, not a reimplementation or a mock.
    let sampled = core.animations[1].channels[0].sample(0.5);
    assert!(
        sampled[2] > 1.15,
        "core f32 normalisation must exhibit the regression: {sampled:?}"
    );
    let point = model_file::transform_point(&core.world_matrix_at(0, Some((1, 0.5))), [1., 0., 0.]);
    let legacy = node_envelopes(&core, &|| false).unwrap()[0];
    let legacy_radius = (legacy.translation + legacy.linear * 2.0f64.sqrt()) * 1.001 + 1.0e-5;
    assert!(
        f64::from(point[0].abs()) > legacy_radius,
        "core point {point:?} must escape the former envelope {legacy_radius}"
    );
    assert_eq!(core, before); // no endpoint or model mutation during sampling
    assert_eq!(core.animations[1].channels[0].values[0], [0., 0., tiny, 0.]);
    fs::write(fixture.0.join("tiny-linear.glb"), &bytes).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    // Both public-to-preview paths must reject before publishing any payload.
    let raw_error = backend
        .decode_model(&selection("tiny-linear.glb"), &|| false)
        .unwrap_err();
    let raw_diagnostic = format!("{raw_error:#}");
    assert!(
        raw_diagnostic.contains("LINEAR rotation norm"),
        "{raw_diagnostic}"
    );
    assert!(
        raw_diagnostic.contains("clip 1, node 0, key 0"),
        "{raw_diagnostic}"
    );
    let error = backend
        .decode_model_scene3d(&selection("tiny-linear.glb"), &|| false)
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("LINEAR rotation norm"), "{diagnostic}");
    assert!(diagnostic.contains("clip 1, node 0, key 0"), "{diagnostic}");
    assert!(diagnostic.contains("raw quaternion is not modified"));
    assert_eq!(fs::read(fixture.0.join("tiny-linear.glb")).unwrap(), bytes);
}

#[test]
fn model_core_near_affine_composition_reproduces_old_leak_and_is_rejected() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    bin[..36].copy_from_slice(
        &[1000.0f32, 0., 0., 999., 0., 0., 1000., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    doc["nodes"] = json!([
        {"translation":[1000000,0,0],"children":[1]},
        {"mesh":0,"matrix":[1,0,0,9e-6, 0,1,0,0, 0,0,1,0, 0,0,0,1]}
    ]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let translations = accessor(
        &mut doc,
        &mut bin,
        "VEC3",
        3,
        &[1.0e6, 0., 0., 1.0e6, 0., 0.],
    );
    doc["animations"] = json!([{"samplers":[{"input":times,"output":translations}],
        "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]);
    let bytes = glb(doc, bin);
    let core = Model::from_glb(&bytes).unwrap();
    let before = core.clone();
    let world = core.world_matrix_at(1, Some((0, 0.5)));
    // This is exactly the former (unsound) tolerance acceptance condition.
    assert!([3, 7, 11].into_iter().all(|i| world[i].abs() < 1.0e-5));
    assert!((world[15] - 1.).abs() < 1.0e-5);
    assert_eq!(world[0], 10.);
    let point = model_file::transform_point(&world, [1000., 0., 0.]);
    assert_eq!(point[0], 1010000.);
    let legacy = node_envelopes(&core, &|| false).unwrap()[1];
    let local = ModelBounds {
        min: [999., 0., 0.],
        max: [1000., 1., 0.],
    };
    let legacy_radius = (legacy.translation + legacy.linear * bound_radius(local)) * 1.001 + 1.0e-5;
    assert!(
        f64::from(point[0]) > legacy_radius,
        "core point {point:?} must escape the former envelope {legacy_radius}"
    );
    assert_eq!(core, before);
    fs::write(fixture.0.join("projective.glb"), &bytes).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let raw_error = backend
        .decode_model(&selection("projective.glb"), &|| false)
        .unwrap_err();
    let raw_diagnostic = format!("{raw_error:#}");
    assert!(raw_diagnostic.contains("GLB node 1"), "{raw_diagnostic}");
    assert!(
        raw_diagnostic.contains("strictly affine"),
        "{raw_diagnostic}"
    );
    let error = backend
        .decode_model_scene3d(&selection("projective.glb"), &|| false)
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("GLB node 1"), "{diagnostic}");
    assert!(diagnostic.contains("strictly affine"), "{diagnostic}");
    assert_eq!(fs::read(fixture.0.join("projective.glb")).unwrap(), bytes);
}

#[test]
fn model_strict_affine_guard_checks_every_bottom_row_lane_without_repair() {
    let identity = model_file::Trs::default().matrix();
    for lane in [3, 7, 11] {
        for tiny in [-9.0e-6, 9.0e-6, f32::MIN_POSITIVE] {
            let mut matrix = identity;
            matrix[lane] = tiny;
            let before = matrix;
            assert!(
                format!("{:#}", model3d::validate_matrix(&matrix).unwrap_err())
                    .contains("strictly affine")
            );
            assert_eq!(matrix, before);
        }
    }
    for w in [1.0f32 - 1.0e-6, 1.0 + 1.0e-6] {
        let mut matrix = identity;
        matrix[15] = w;
        assert!(model3d::validate_matrix(&matrix).is_err());
    }
    let mut affine = identity;
    affine[3] = -0.;
    affine[4] = 2.; // shear remains supported
    affine[0] = -3.;
    affine[10] = 0.; // singular linear transforms remain supported
    assert!(model3d::validate_matrix(&affine).is_ok());
}

#[test]
fn model_linear_nonunit_regular_keys_preserve_core_poses_and_stable_envelope() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 0.1, 2.]);
    let values = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., 2., 1., 0., 0., 2.0e-6, 0., 0., 0., -2., 1.],
    );
    doc["animations"] = json!([{"samplers":[{"input":times,"output":values}],
        "channels":[{"sampler":0,"target":{"node":0,"path":"rotation"}}]}]);
    let bytes = glb(doc, bin);
    let core = Model::from_glb(&bytes).unwrap();
    fs::write(fixture.0.join("nonunit-linear.glb"), &bytes).unwrap();
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("nonunit-linear.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    assert_eq!(payload.model.as_ref(), &core); // no silent normalisation
    let bounds = payload.animation_bounds.unwrap();
    for seconds in [-1., 0., 0.05, 0.1, 0.15, 1., 1.9, 2., 3.] {
        let world = payload.instance_world_matrix(0, Some(0), seconds).unwrap();
        assert_eq!(world, core.world_matrix_at(0, Some((0, seconds))));
        for point in &core.meshes[0].primitives[0].positions {
            let point = model_file::transform_point(&world, *point);
            assert!(
                (0..3)
                    .all(|axis| point[axis] >= bounds.min[axis] && point[axis] <= bounds.max[axis])
            );
        }
    }
}

#[test]
fn model_tiny_held_rotation_and_ignored_matrix_channels_remain_core_compatible() {
    let fixture = Fixture::with_startup_archives();
    for (name, interpolation, key_times, matrix) in [
        ("tiny-step.glb", "STEP", vec![0., 1.], false),
        ("tiny-single.glb", "LINEAR", vec![0.], false),
        ("tiny-equal.glb", "LINEAR", vec![1., 1.], false),
        ("tiny-matrix.glb", "LINEAR", vec![0., 1.], true),
    ] {
        let (mut doc, mut bin) = triangle();
        if matrix {
            doc["nodes"][0]["matrix"] = json!(model_file::Trs::default().matrix());
        }
        let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &key_times);
        let values = [0.0f32, 0., 3.1e-23, 0.].repeat(key_times.len());
        let output = accessor(&mut doc, &mut bin, "VEC4", 4, &values);
        doc["animations"] = json!([{"samplers":[{"input":times,"output":output,"interpolation":interpolation}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"rotation"}}]}]);
        let bytes = glb(doc, bin);
        let core = Model::from_glb(&bytes).unwrap();
        fs::write(fixture.0.join(name), &bytes).unwrap();
        let scene = backend(&fixture, PreviewLimits::default())
            .decode_model_scene3d(&selection(name), &|| false)
            .unwrap();
        let payload = scene.model.as_ref().unwrap();
        assert_eq!(payload.model.as_ref(), &core);
        let bounds = payload.animation_bounds.unwrap();
        for seconds in [-1., 0., 0.5, 1., 2.] {
            let world = payload.instance_world_matrix(0, Some(0), seconds).unwrap();
            assert_eq!(world, core.world_matrix_at(0, Some((0, seconds))));
            for point in &core.meshes[0].primitives[0].positions {
                let point = model_file::transform_point(&world, *point);
                assert!(
                    (0..3)
                        .all(|axis| point[axis] >= bounds.min[axis]
                            && point[axis] <= bounds.max[axis])
                );
            }
        }
    }
}

#[test]
fn model_linear_rotation_norm_guard_covers_both_interval_ends_and_threshold() {
    let fixture = Fixture::with_startup_archives();
    // The guard is deliberately a documented preview subset. Verify both
    // endpoints, including ordinary tiny values far above actual subnormals,
    // and avoid assuming the f32 literal 1e-6 lies exactly on its f64 boundary.
    for (first, last, rejected_key) in [
        (0.0f32, 1.0f32, Some(0usize)),
        (1.0, 0.0, Some(1)),
        (3.1e-23, 1.0, Some(0)),
        (1.0, 3.1e-23, Some(1)),
        (0.5e-6, 1.0, Some(0)),
        (1.0, 0.5e-6, Some(1)),
        (2.0e-6, 1.0, None),
        (1.0, 2.0e-6, None),
    ] {
        let (mut doc, mut bin) = triangle();
        let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
        let values = accessor(
            &mut doc,
            &mut bin,
            "VEC4",
            4,
            &[0., 0., first, 0., 0., 0., last, 0.],
        );
        doc["animations"] = json!([{"samplers":[{"input":times,"output":values}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"rotation"}}]}]);
        let bytes = glb(doc, bin);
        let core = Model::from_glb(&bytes).unwrap();
        let original = core.clone();
        let result = validate_model(&core, &|| false);
        if let Some(key) = rejected_key {
            let diagnostic = format!("{:#}", result.unwrap_err());
            assert!(diagnostic.contains("LINEAR rotation norm"), "{diagnostic}");
            assert!(
                diagnostic.contains(&format!("clip 0, node 0, key {key}")),
                "{diagnostic}"
            );
        } else {
            result.unwrap();
            fs::write(fixture.0.join("threshold.glb"), &bytes).unwrap();
            let scene = backend(&fixture, PreviewLimits::default())
                .decode_model_scene3d(&selection("threshold.glb"), &|| false)
                .unwrap();
            let payload = scene.model.as_ref().unwrap();
            assert_eq!(payload.model.as_ref(), &core);
            let bound = payload.animation_bounds.unwrap();
            for seconds in [0., 0.01, 0.5, 0.99, 1.] {
                let world = payload.instance_world_matrix(0, Some(0), seconds).unwrap();
                assert_eq!(world, core.world_matrix_at(0, Some((0, seconds))));
                for point in &core.meshes[0].primitives[0].positions {
                    let point = model_file::transform_point(&world, *point);
                    assert!((0..3).all(
                        |axis| point[axis] >= bound.min[axis] && point[axis] <= bound.max[axis]
                    ));
                }
            }
        }
        assert_eq!(core, original); // validation never repairs raw values
    }
}

#[test]
fn aircraft_pose_fly_uses_secondary_facing_and_unified_body_matrix() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let pose = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x1000,
        secondary_facing: 0x9000,
        pitch: 0.2,
        roll: -0.1,
        considered_aircraft: true,
        ground_slope: 7,
        ground_anchor: [12.5, -4.0],
        shadow_bottom: -3.25,
    };
    let out = pose.matrices().unwrap();
    let expected = ra2_map_voxel::vxl_raster::voxel_facing_step_u16(pose.secondary_facing) * 8;
    assert_eq!(out.body_facing, expected);
    assert_eq!(out.shadow_facing, expected);
    assert_eq!(out.native[0], out.native[1]);
    assert_eq!(out.native[0], out.native[2]);
    assert_eq!(out.viewport[0], out.viewport[1]);
    assert_eq!(out.viewport[0], out.viewport[2]);
    assert_eq!(out.shadow_viewer_scale, 0.5);
    assert_eq!(out.shadow_anchor, pose.ground_anchor);
    assert_eq!(out.shadow_bottom, pose.shadow_bottom);
    assert_eq!(out.shadow_slope, pose.ground_slope);
    let lower = out
        .shadow_projection_native
        .transform_point3(glam::Vec3::new(1.0, 2.0, -100.0));
    let higher = out
        .shadow_projection_native
        .transform_point3(glam::Vec3::new(1.0, 2.0, 100.0));
    assert_eq!(
        lower, higher,
        "projection flattens onto the supplied bottom plane"
    );
    assert_eq!(lower.z, 0.0);
}

#[test]
fn aircraft_pose_rocket_uses_primary_facing_and_ignores_secondary() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let base = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Rocket,
        primary_facing: 0x2800,
        secondary_facing: 0xe000,
        pitch: 0.35,
        roll: 0.0,
        considered_aircraft: false,
        ground_slope: 3,
        ground_anchor: [0.0, 0.0],
        shadow_bottom: 0.0,
    };
    let a = base.matrices().unwrap();
    let b = model3d::ModelAircraftPose3d {
        secondary_facing: 0x4000,
        ..base
    }
    .matrices()
    .unwrap();
    let expected = ra2_map_voxel::vxl_raster::voxel_facing_step_u16(base.primary_facing) * 8;
    assert_eq!(a.body_facing, expected);
    assert_eq!(a.shadow_facing, expected);
    assert_eq!(a.native, b.native);
    assert_eq!(a.shadow_native, b.shadow_native);
    assert_eq!(a.shadow_viewer_scale, 1.0);
}

#[test]
fn aircraft_pose_considered_aircraft_only_changes_shadow_viewer_scale() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let base = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x1000,
        secondary_facing: 0x6000,
        pitch: 0.1,
        roll: 0.15,
        considered_aircraft: false,
        ground_slope: 4,
        ground_anchor: [3.0, 8.0],
        shadow_bottom: -1.0,
    };
    let ordinary = base.matrices().unwrap();
    let aircraft = model3d::ModelAircraftPose3d {
        considered_aircraft: true,
        ..base
    }
    .matrices()
    .unwrap();
    assert_eq!(ordinary.native, aircraft.native);
    assert_eq!(ordinary.viewport, aircraft.viewport);
    assert_eq!(ordinary.shadow_native, aircraft.shadow_native);
    assert_eq!(ordinary.shadow_viewport, aircraft.shadow_viewport);
    assert_ne!(
        ordinary.shadow_projection_native,
        aircraft.shadow_projection_native
    );
    assert_eq!(ordinary.shadow_viewer_scale, 1.0);
    assert_eq!(aircraft.shadow_viewer_scale, 0.5);
}

#[test]
fn aircraft_pose_body_and_shadow_do_not_share_airborne_tilt_matrix() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let out = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x1000,
        secondary_facing: 0x7800,
        pitch: 0.3,
        roll: -0.25,
        considered_aircraft: true,
        ground_slope: 6,
        ground_anchor: [1.0, 2.0],
        shadow_bottom: -2.0,
    }
    .matrices()
    .unwrap();
    assert_ne!(out.native[0], out.shadow_native);
    assert_ne!(out.viewport[0], out.shadow_viewport);
}

#[test]
fn aircraft_pose_other_locomotor_uses_primary_and_ground_slope_without_tilt() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let pose = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Drive,
        primary_facing: 0x5000,
        secondary_facing: 0xb000,
        pitch: 0.0,
        roll: 0.0,
        considered_aircraft: false,
        ground_slope: 9,
        ground_anchor: [-5.0, 9.0],
        shadow_bottom: 2.0,
    };
    let out = pose.matrices().unwrap();
    let expected = ra2_map_voxel::vxl_raster::voxel_facing_step_u16(pose.primary_facing) * 8;
    assert_eq!(out.body_facing, expected);
    assert_eq!(out.shadow_facing, expected);
    assert_eq!(out.shadow_slope, pose.ground_slope);
    assert_ne!(out.native[0], out.shadow_native);
}

#[test]
fn aircraft_pose_rejects_invalid_domains_instead_of_clamping() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let valid = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0,
        secondary_facing: 0,
        pitch: 0.0,
        roll: 0.0,
        considered_aircraft: false,
        ground_slope: 0,
        ground_anchor: [0.0, 0.0],
        shadow_bottom: 0.0,
    };
    for invalid in [
        model3d::ModelAircraftPose3d {
            pitch: f32::NAN,
            ..valid
        },
        model3d::ModelAircraftPose3d {
            roll: f32::INFINITY,
            ..valid
        },
        model3d::ModelAircraftPose3d {
            ground_slope: 21,
            ..valid
        },
        model3d::ModelAircraftPose3d {
            ground_slope: 255,
            ..valid
        },
        model3d::ModelAircraftPose3d {
            ground_anchor: [f32::NAN, 0.0],
            ..valid
        },
        model3d::ModelAircraftPose3d {
            shadow_bottom: 1.1e7,
            ..valid
        },
        model3d::ModelAircraftPose3d {
            pitch: std::f32::consts::TAU + 0.01,
            ..valid
        },
    ] {
        assert!(invalid.matrices().is_err(), "{invalid:?}");
    }
    assert!(
        model3d::ModelAircraftPose3d {
            locomotor: LocomotorKind::Rocket,
            roll: 0.1,
            ..valid
        }
        .matrices()
        .is_err()
    );
    assert!(
        model3d::ModelAircraftPose3d {
            locomotor: LocomotorKind::Drive,
            pitch: 0.1,
            ..valid
        }
        .matrices()
        .is_err()
    );
}

fn isolated_clip_fixture() -> (Value, Vec<u8>) {
    let (mut doc, mut bin) = triangle();
    // The animated instance lives below a transform-only root: its envelope
    // must retain the whole hierarchy, not just the instance's local keys.
    doc["nodes"] = json!([
        {"translation":[3,4,5],"children":[1]},
        {"name":"near","mesh":0},
        {"name":"far","mesh":0,"translation":[100,0,0]}
    ]);
    doc["scenes"] = json!([{"nodes":[0,2]}]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let near = accessor(&mut doc, &mut bin, "VEC3", 3, &[0., 0., 0., 2., 0., 0.]);
    let far = accessor(
        &mut doc,
        &mut bin,
        "VEC3",
        3,
        &[100., 0., 0., 10000., 0., 0.],
    );
    doc["animations"] = json!([
        {"name":"near-motion", "samplers":[{"input":times,"output":near}],
         "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]},
        {"name":"far-motion", "samplers":[{"input":times,"output":far}],
         "channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]}
    ]);
    (doc, bin)
}

#[test]
fn model_per_instance_clip_envelopes_isolate_unselected_motion_and_include_rest_and_ancestors() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = isolated_clip_fixture();
    put(&fixture, "isolated.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("isolated.glb"), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    let near = payload
        .instances
        .iter()
        .position(|instance| instance.node == 1)
        .unwrap();
    let far = payload
        .instances
        .iter()
        .position(|instance| instance.node == 2)
        .unwrap();
    assert!(payload.animation_bounds.unwrap().max[0] > 10000.);
    for instance in &payload.instances {
        assert_eq!(instance.animation_bounds.len(), 2);
    }
    assert!(payload.instances[near].animation_bounds[0].unwrap().max[0] < 20.);
    assert!(payload.instances[near].animation_bounds[1].unwrap().max[0] < 20.);
    assert!(payload.instances[far].animation_bounds[0].unwrap().max[0] < 200.);
    assert!(payload.instances[far].animation_bounds[1].unwrap().max[0] > 10000.);
    let local = ModelBounds {
        min: [0.; 3],
        max: [1., 1., 0.],
    };
    for index in [near, far] {
        for clip in 0..2 {
            let bounds = payload.instances[index].animation_bounds[clip].unwrap();
            for pose in
                std::iter::once(None).chain((0..=20).map(|step| Some((clip, step as f32 / 20.))))
            {
                let matrix = payload
                    .model
                    .world_matrix_at(payload.instances[index].node, pose);
                for corner in corners(local) {
                    let point = model_file::transform_point(&matrix, corner);
                    assert!(
                        (0..3).all(|axis| point[axis] >= bounds.min[axis]
                            && point[axis] <= bounds.max[axis])
                    );
                }
            }
        }
    }
}

#[test]
fn model_per_clip_envelope_work_and_storage_are_bounded_before_publication() {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = isolated_clip_fixture();
    put(&fixture, "isolated.glb", doc, bin);
    let mut backend = backend(&fixture, PreviewLimits::default());
    let raw = backend
        .decode_model(&selection("isolated.glb"), &|| false)
        .unwrap();
    let limits = PreviewLimits {
        max_scan_entries: 5,
        ..PreviewLimits::default()
    };
    let error = wrap_model_scene3d(raw, limits, &|| false).unwrap_err();
    assert!(format!("{error:#}").contains("per-clip animation envelope hierarchy work"));
    let complete = backend
        .decode_model_scene3d(&selection("isolated.glb"), &|| false)
        .unwrap();
    let admitted_bytes = complete.model.as_ref().unwrap().memory_bytes;
    let raw = backend
        .decode_model(&selection("isolated.glb"), &|| false)
        .unwrap();
    let error = wrap_model_scene3d(
        raw,
        PreviewLimits {
            max_cached_bytes: admitted_bytes - 1,
            ..PreviewLimits::default()
        },
        &|| false,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("预算"));
    // A refused request leaves the source usable for the next request.
    assert!(
        backend
            .decode_model_scene3d(&selection("isolated.glb"), &|| false)
            .is_ok()
    );
}

#[test]
fn model_instance_clip_work_counts_empty_clips_and_checks_multiplication() {
    assert!(admit_instance_clip_work(MAX_INSTANCE_CLIP_ENVELOPES, 0).is_ok());
    assert!(admit_instance_clip_work(MAX_INSTANCE_CLIP_ENVELOPES, 1).is_ok());
    assert!(admit_instance_clip_work(MAX_INSTANCE_CLIP_ENVELOPES / 2, 2).is_ok());
    assert!(admit_instance_clip_work(MAX_INSTANCE_CLIP_ENVELOPES / 2 + 1, 2).is_err());
    assert!(admit_instance_clip_work(usize::MAX, 2).is_err());
    assert!(admit_instance_clip_work(MAX_INSTANCE_CLIP_ENVELOPES + 1, 0).is_err());
}

#[test]
fn model_rotation_envelope_keeps_the_actual_pivot_and_static_siblings_tight() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    doc["nodes"] = json!([
        {"mesh":0,"translation":[100,-200,300],"children":[1]},
        {"mesh":0}
    ]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let rotation = accessor(
        &mut doc,
        &mut bin,
        "VEC4",
        4,
        &[0., 0., 0., 1., 0., 0., 1., 0.],
    );
    doc["animations"] = json!([{"samplers":[{"input":times,"output":rotation}],
        "channels":[{"sampler":0,"target":{"node":1,"path":"rotation"}}]}]);
    put(&fixture, "pivot.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("pivot.glb"), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    for instance in &model.instances {
        let bounds = instance.animation_bounds[0].unwrap();
        if instance.node == 0 {
            assert_eq!(bounds.min, [100., -200., 300.]);
            assert_eq!(bounds.max, [101., -199., 300.]);
        } else {
            for axis in 0..3 {
                assert!(bounds.max[axis] - bounds.min[axis] < 5., "{bounds:?}");
            }
        }
        for step in 0..=400 {
            let matrix = model
                .model
                .world_matrix_at(instance.node, Some((0, step as f32 / 400.)));
            for corner in corners(ModelBounds {
                min: [0.; 3],
                max: [1., 1., 0.],
            }) {
                let point = model_file::transform_point(&matrix, corner);
                assert!(
                    (0..3)
                        .all(|axis| point[axis] >= bounds.min[axis]
                            && point[axis] <= bounds.max[axis])
                );
            }
        }
    }
}

#[test]
fn model_translation_envelope_preserves_thin_affine_geometry_and_parent_motion() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    doc["nodes"] = json!([
        {"matrix":[1,0,0,0,2,1,0,0,0,0,1,0,100,200,300,1],"children":[1]},
        {"children":[2]}, {"mesh":0}
    ]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let movement = accessor(&mut doc, &mut bin, "VEC3", 3, &[0., 0., 0., 2., -1., 0.]);
    doc["animations"] = json!([{"samplers":[{"input":times,"output":movement}],
        "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}]);
    put(&fixture, "thin.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("thin.glb"), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    let bounds = model.instances[0].animation_bounds[0].unwrap();
    assert!(
        bounds.max[2] - bounds.min[2] < 1.,
        "thin translated geometry inflated: {bounds:?}"
    );
    for step in 0..=200 {
        let matrix = model
            .model
            .world_matrix_at(2, Some((0, step as f32 / 200.)));
        for corner in corners(ModelBounds {
            min: [0.; 3],
            max: [1., 1., 0.],
        }) {
            let point = model_file::transform_point(&matrix, corner);
            assert!(
                (0..3)
                    .all(|axis| point[axis] >= bounds.min[axis] && point[axis] <= bounds.max[axis])
            );
        }
    }
}

#[test]
fn model_empty_primitives_keep_identity_without_polluting_visual_bounds() {
    let fixture = Fixture::with_startup_archives();
    let (mut doc, mut bin) = triangle();
    let empty = accessor(&mut doc, &mut bin, "VEC3", 3, &[]);
    let empty_indices = accessor(&mut doc, &mut bin, "SCALAR", 1, &[]);
    doc["accessors"][empty_indices]["componentType"] = json!(5125);
    doc["meshes"][0]["primitives"] = json!([
        {"attributes":{"POSITION":empty}},
        {"attributes":{"POSITION":0}},
        {"attributes":{"POSITION":0},"indices":empty_indices}
    ]);
    let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
    let movement = accessor(&mut doc, &mut bin, "VEC3", 3, &[0., 0., 0., 1., 0., 0.]);
    doc["animations"] = json!([{"samplers":[{"input":times,"output":movement}],
        "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]);
    put(&fixture, "mixed.glb", doc.clone(), bin.clone());
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("mixed.glb"), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    assert_eq!(model.instances.len(), 3);
    assert_eq!(
        model
            .instances
            .iter()
            .map(|i| i.primitive)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    for index in [0, 2] {
        assert!(scene.parts[index].bounds.is_none());
        assert_eq!(model.instances[index].animation_bounds, [None]);
    }
    assert!(model.instances[1].animation_bounds[0].is_some());
    assert_eq!(model.rest_bounds.unwrap().max, [1., 1., 0.]);
    doc["meshes"][0]["primitives"] = json!([{"attributes":{"POSITION":empty}}]);
    put(&fixture, "empty.glb", doc, bin);
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("empty.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.parts.len(), 1);
    assert!(scene.model.as_ref().unwrap().rest_bounds.is_none());
    assert!(scene.model.as_ref().unwrap().animation_bounds.is_none());
}

#[test]
#[ignore = "External real GLB; checks tighter pivot-centered continuous envelopes through the production VFS"]
fn model_real_drone_animation_fit_has_bounded_inflation_and_contains_intermediate_geometry() {
    let fixture = Fixture::with_startup_archives();
    fs::copy(
        "D:/Projects/cesium/digitalFarm/public/static/model/drone/drone1.glb",
        fixture.0.join("drone.glb"),
    )
    .unwrap();
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_model_scene3d(&selection("drone.glb"), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    let rest = model.rest_bounds.unwrap();
    let sweep = model.animation_bounds.unwrap();
    let extent = |b: ModelBounds| (0..3).map(|a| b.max[a] - b.min[a]).fold(0.0f32, f32::max);
    let ratio = extent(sweep) / extent(rest);
    eprintln!("drone extent inflation ratio={ratio}, rest={rest:?}, sweep={sweep:?}");
    assert!(
        ratio < 1.6,
        "drone framing remains excessively inflated: {ratio}"
    );
    for instance in &model.instances {
        let bounds = instance.animation_bounds[0].unwrap();
        let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
        for step in 0..=80 {
            let seconds = model.clips[0].time_range[0]
                + (model.clips[0].time_range[1] - model.clips[0].time_range[0]) * step as f32 / 80.;
            let matrix = model
                .model
                .world_matrix_at(instance.node, Some((0, seconds)));
            for point in &primitive.positions {
                let point = model_file::transform_point(&matrix, *point);
                assert!(
                    (0..3)
                        .all(|axis| point[axis] >= bounds.min[axis]
                            && point[axis] <= bounds.max[axis]),
                    "node={} t={seconds} point={point:?} bounds={bounds:?}",
                    instance.node
                );
            }
        }
    }
}

#[test]
fn model_subnormal_matrix_rounding_cannot_escape_the_continuous_envelope() {
    for animated_node in [0, 7] {
        let fixture = Fixture::with_startup_archives();
        let (mut doc, mut bin) = triangle();
        bin[7 * 4..8 * 4].copy_from_slice(&0.01f32.to_le_bytes());
        let scales = [1.0e-38f32, 1.0e-7, 1.0e7, 1.0e7, 1.0e7, 1.0e7, 1.0e7, 1.0e7];
        let nodes: Vec<_> = scales
            .iter()
            .enumerate()
            .map(|(index, &s)| {
                if index == 7 {
                    json!({"scale":[s,s,s],"mesh":0})
                } else {
                    json!({"scale":[s,s,s],"children":[index+1]})
                }
            })
            .collect();
        doc["nodes"] = json!(nodes);
        let times = accessor(&mut doc, &mut bin, "SCALAR", 1, &[0., 1.]);
        let rotations = accessor(
            &mut doc,
            &mut bin,
            "VEC4",
            4,
            &[0., 0., 0., 1., 0., 0., 1., 0.],
        );
        doc["animations"] = json!([{"samplers":[{"input":times,"output":rotations}],
            "channels":[{"sampler":0,"target":{"node":animated_node,"path":"rotation"}}]}]);
        put(&fixture, "subnormal.glb", doc, bin);
        let scene = backend(&fixture, PreviewLimits::default())
            .decode_model_scene3d(&selection("subnormal.glb"), &|| false)
            .unwrap();
        let model = scene.model.as_ref().unwrap();
        let bounds = model.instances[0].animation_bounds[0].unwrap();
        let first = model_file::transform_point(
            &model.model.world_matrix_at(7, Some((0, 0.))),
            [1., 0., 0.],
        );
        let ideal = scales.into_iter().map(f64::from).product::<f64>();
        assert!(
            f64::from(first[0]) > ideal * 1.3,
            "fixture must expose f32 subnormal rounding, not just normal relative error"
        );
        for step in 0..=400 {
            let matrix = model
                .model
                .world_matrix_at(7, Some((0, step as f32 / 400.)));
            for &point in &model.model.meshes[0].primitives[0].positions {
                let point = model_file::transform_point(&matrix, point);
                assert!(
                    (0..3)
                        .all(|axis| point[axis] >= bounds.min[axis]
                            && point[axis] <= bounds.max[axis]),
                    "animated={animated_node} step={step} point={point:?} bounds={bounds:?}"
                );
            }
        }
    }
}

#[test]
fn aircraft_legal_high_ramps_keep_native_model_fallback_and_raw_identity() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let base = model3d::ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x4000,
        secondary_facing: 0x7000,
        pitch: 0.2,
        roll: -0.1,
        considered_aircraft: true,
        ground_slope: 0,
        ground_anchor: [1., 2.],
        shadow_bottom: -3.,
    };
    let level = base.matrices().unwrap();
    for slope in 17..=20 {
        let pose = model3d::ModelAircraftPose3d {
            ground_slope: slope,
            ..base
        };
        let matrices = pose
            .matrices()
            .expect("all resolved TMP slopes must be accepted for GLB");
        assert_eq!(
            matrices.shadow_slope, slope,
            "do not erase terrain identity"
        );
        assert_eq!(
            matrices.native, level.native,
            "ground slope must not alter airborne body"
        );
        assert_eq!(
            matrices.shadow_native, level.shadow_native,
            "native Model body_draw_matrix uses level rotation for slopes above16"
        );
        assert_eq!(
            matrices.shadow_projection_native,
            level.shadow_projection_native
        );
    }
}

#[path = "model3d_sidecar_tests.rs"]
mod sidecar_tests;
