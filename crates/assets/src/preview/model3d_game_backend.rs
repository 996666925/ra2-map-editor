//! Bounded ART declaration inspection through the mounted preview source.
use super::*;
use crate::preview::model3d::{
    GameModelInstance3d, GameModelMetadata3d, GameModelPart3d, GameModelSelection3d,
};
use crate::preview::model3d_game::{
    GameModelLimits3d, GamePartSample3d, GamePrimitivePose3d, build_game_model_layout_with_limits,
};
use vera20k_core::{
    assets::mix_hash::crc_engine,
    rules::{
        art_data::{
            AnimTypeRuntimeConfig, ArtEntry, ArtRegistry, BuildingAnimConfig, DamageFireOffset,
            ModelDecl,
        },
        ini_parser::{
            IniFile,
            directives::{DirectiveOptions, process_directives},
        },
        ini_value::strtrim_ascii,
        object_type::DockPad,
    },
    util::native_string::{narrow_widened, widen_bytes},
};

#[path = "model3d_game_ares_budget.rs"]
mod ares_budget;
use ares_budget::{DirectiveInheritanceBudget, HeaderInheritanceBudget, INCLUDE_ENTRY_RESERVE};

const ART_SOURCE_BYTES_MAX: usize = 2 << 20;
const ART_SECTIONS_MAX: usize = 2048;
const ART_ENTRIES_MAX: usize = 32768;

#[derive(Debug)]
struct GameDeclaration {
    art_root: String,
    art_section: String,
    declaration: ModelDecl,
    turret_offset: [i32; 3],
    warnings: Vec<String>,
}

/// Tracks the composed ART working set until the declaration has been copied.
#[derive(Default)]
struct ArtReservations {
    authored: usize,
    sections: usize,
    entries: usize,
    temporary_bytes: usize,
    inheritance_bytes: usize,
    inheritance: HeaderInheritanceBudget,
    directives: DirectiveInheritanceBudget,
    directive_bytes: usize,
}

impl ArtReservations {
    fn temporary(&mut self, budget: &mut Budget, bytes: usize, label: &str) -> Result<()> {
        let temporary_bytes = add(self.temporary_bytes, bytes)?;
        budget.charge(bytes, label)?;
        self.temporary_bytes = temporary_bytes;
        Ok(())
    }

    fn source(
        &mut self,
        name: &str,
        bytes: &[u8],
        ares: bool,
        budget: &mut Budget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.authored = add(self.authored, bytes.len())?;
        ensure!(
            self.authored <= ART_SOURCE_BYTES_MAX,
            "GameModel ART source/includes: cumulative source limit exceeded (2 MiB)"
        );
        self.temporary(
            budget,
            add(mul(bytes.len(), 128)?, 8192)?,
            "GameModel ART source/parser reserve",
        )?;
        if ares {
            self.inheritance.observe_source(bytes)?;
        }
        let inherits_crc = crc_engine(b"$Inherits");
        let include_sections = [crc_engine(b"#include"), crc_engine(b"$Include")];
        let mut in_include_section = false;
        let mut current_section = None;
        // Guard only record counts and copy-producing syntax. The locked INI
        // reader still owns all parsing, merge order, and typed lookup. Include
        // merge can consume an unterminated final entry, so scan that too.
        for physical in bytes.split(|byte| *byte == b'\n') {
            check(cancelled)?;
            let mut visible = [0u8; 511];
            let mut len = 0;
            for &byte in physical {
                if byte == 0 || len == visible.len() {
                    break;
                }
                if byte != b'\r' {
                    visible[len] = byte;
                    len += 1;
                }
            }
            let visible = &visible[..len];
            let widened = widen_bytes(visible);
            let trimmed = strtrim_ascii(&widened);
            if trimmed.starts_with('[')
                && let Some((section, tail)) = trimmed.split_once(']')
            {
                let section = &section[1..];
                let section_crc = crc_engine(&narrow_widened(section));
                current_section = Some(section_crc);
                in_include_section = ares && include_sections.contains(&section_crc);
                self.sections = add(self.sections, 1)?;
                ensure!(
                    self.sections <= ART_SECTIONS_MAX,
                    "GameModel ART source/includes: authored section limit exceeded (2048)"
                );
                if ares {
                    self.inheritance.observe_header()?;
                    if let Some(base) = header_base(tail) {
                        let base_crc = crc_engine(&narrow_widened(base));
                        self.directives.observe_name(base_crc, base, budget)?;
                        self.directives.observe_header_copy(
                            section_crc,
                            base_crc,
                            budget,
                            cancelled,
                        )?;
                        self.inheritance.observe_copy(in_include_section)?;
                    }
                    self.directives.observe_name(section_crc, section, budget)?;
                }
                continue;
            }
            let payload = widened
                .split_once(';')
                .map_or(widened.as_str(), |(head, _)| strtrim_ascii(head));
            if let Some((key, value)) = payload.split_once('=') {
                let key = strtrim_ascii(key);
                let value = strtrim_ascii(value);
                if key.is_empty() || value.is_empty() {
                    continue;
                }
                self.entries = add(self.entries, 1)?;
                ensure!(
                    self.entries <= ART_ENTRIES_MAX,
                    "GameModel ART source/includes: authored entry limit exceeded (32768)"
                );
                if in_include_section {
                    // Each authored include entry can supply a generation of
                    // path/identity history and a diagnostic. Include aliases
                    // are covered by the same native section CRC lookup. The
                    // maximum depth is 64 below the root; successful VFS
                    // path elements are <=512 B, and the still-unvalidated
                    // final name can be up to 1022 B after byte widening.
                    self.temporary(
                        budget,
                        INCLUDE_ENTRY_RESERVE,
                        "GameModel ART include traversal",
                    )?;
                }
                if ares {
                    let crc = crc_engine(&narrow_widened(key));
                    if crc == inherits_crc
                        && let Some(section) = current_section
                    {
                        self.directives
                            .observe_directive(section, value, budget, cancelled)?;
                    }
                    self.inheritance
                        .observe_entry(key, crc, value.len(), inherits_crc)
                        .with_context(|| format!("GameModel ART source {name}"))?;
                }
            }
        }
        let prefix_reserve = self
            .inheritance
            .prefix_reserve(self.sections, self.entries, cancelled)
            .with_context(|| {
                format!("GameModel ART source {name}: Ares header inheritance preflight")
            })?;
        if prefix_reserve > self.inheritance_bytes {
            self.temporary(
                budget,
                prefix_reserve - self.inheritance_bytes,
                "GameModel ART Ares header inheritance memory reserve",
            )?;
            self.inheritance_bytes = prefix_reserve;
        }
        let directive_reserve = self
            .directives
            .prefix_reserve(
                &self.inheritance,
                (self.sections, self.entries),
                DirectiveOptions::production().max_depth,
                budget,
                cancelled,
            )
            .with_context(|| format!("GameModel ART source {name}: $Inherits preflight"))?;
        if directive_reserve > self.directive_bytes {
            self.temporary(
                budget,
                directive_reserve - self.directive_bytes,
                "GameModel ART $Inherits memory reserve",
            )?;
            self.directive_bytes = directive_reserve;
        }
        Ok(())
    }
}

fn header_base(tail: &str) -> Option<&str> {
    // Mirror the locked core's header pre-hook (signed-byte blanks). Comments
    // and ordinary colons in a value/header tail never require this guard.
    let blank = |c: char| matches!(u32::from(c), 0x01..=0x20 | 0x80..=0xff);
    let base = tail
        .trim_start_matches(blank)
        .strip_prefix(':')?
        .trim_start_matches(blank)
        .strip_prefix('[')?
        .trim_start_matches(blank);
    let end = base.find([']', ';'])?;
    let name = base[..end].trim_end_matches(blank);
    (base[end..].starts_with(']') && !name.is_empty()).then_some(name)
}

impl Backend {
    pub(in crate::preview) fn decode_game_model_scene3d(
        &mut self,
        selection: &GameModelSelection3d,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<scene3d::Scene3d>> {
        self.begin_model_request(cancelled)?;
        let mut budget = Budget {
            limit: self.limits.max_cached_bytes,
            used: 0,
        };
        budget.charge(4096, "GameModel request metadata")?;
        let mut dependencies = Vec::new();
        let mut declaration = self.read_game_model_declaration(
            &selection.art_section,
            &mut budget,
            &mut dependencies,
            cancelled,
        )?;
        let model_name = checked_model_name(&declaration, selection.expected_model.as_deref())?;
        let (page_brightness, light_warnings) =
            self.read_game_model_light(&mut budget, &mut dependencies, cancelled)?;
        let mut payload = self
            .decode_model_in_request(
                &model3d::ModelSelection3d {
                    name: model_name,
                    load_sidecars: selection.load_sidecars,
                },
                &mut budget,
                &mut dependencies,
                cancelled,
            )
            .context("GameModel declared GLB")?;
        let art_warnings = std::mem::take(&mut declaration.warnings);
        let game = materialize_game(
            &payload.model,
            declaration,
            page_brightness,
            &mut budget,
            cancelled,
        )?;
        let payload_mut = Arc::get_mut(&mut payload)
            .context("GameModel requires exclusive unpublished payload")?;
        if game.parts.iter().any(|part| part.clip.is_some()) {
            payload_mut.warnings.push("Game animation framing uses per-instance conservative hierarchy envelopes for each named part clip, including between-key rotations; bounds can be loose. ModelSize and mounts apply separately.".into());
        }
        payload_mut.game = Some(game);
        payload_mut.warnings.extend(art_warnings);
        payload_mut.warnings.extend(light_warnings);
        payload_mut.warnings.push(
            "ART Game inspection applies ModelSize, named part poses and a static bottom shadow projection. It does not model Rules admission, runtime object state, map atlas composition or terrain depth sorting.".into(),
        );
        payload_mut.memory_bytes = budget.used;
        wrap_model_scene3d(payload, self.limits, cancelled)
    }

    fn read_game_model_declaration(
        &mut self,
        section: &str,
        budget: &mut Budget,
        dependencies: &mut Vec<scene3d::Dependency3d>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GameDeclaration> {
        check(cancelled)?;
        ensure!(
            !section.trim().is_empty()
                && section.len() <= 512
                && !section.chars().any(char::is_control),
            "GameModel declaration: invalid ART section name"
        );
        let art_root = self.manager.ini_roots().art().to_owned();
        let ares = self.manager.ships_ares();
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(ares);
        let mut reserves = ArtReservations::default();
        let (ini, _) = self
            .scene3d_asset(
                &art_root,
                true,
                budget,
                dependencies,
                cancelled,
                |bytes, budget| {
                    reserves.source(&art_root, bytes, ares, budget, cancelled)?;
                    check(cancelled)?;
                    IniFile::from_bytes(bytes).context("GameModel ART source: locked core IniFile")
                },
            )
            .context("GameModel mounted ART root")?
            .context("GameModel ART source: missing mounted root")?;
        let (ini, warnings) = if ares {
            // Core may continue on a missing Ares include. A failed VFS read
            // or editor preflight is fatal even in non-strict core mode.
            let mut fatal = None;
            let expansion = process_directives(
                ini,
                &art_root,
                |name| {
                    if fatal.is_some() {
                        return Err("GameModel ART include loading already failed".into());
                    }
                    match self.scene3d_asset(
                        name,
                        false,
                        budget,
                        dependencies,
                        cancelled,
                        |bytes, budget| {
                            reserves.source(name, bytes, ares, budget, cancelled)?;
                            reserves.temporary(
                                budget,
                                bytes.len(),
                                "GameModel ART include transport",
                            )?;
                            Ok(bytes.to_vec())
                        },
                    ) {
                        Ok(value) => Ok(value.map(|(bytes, _)| bytes)),
                        Err(error) => {
                            fatal = Some(error.context(format!("GameModel ART include {name}")));
                            Err("GameModel ART include loading failed".into())
                        }
                    }
                },
                DirectiveOptions {
                    strict: false,
                    ..DirectiveOptions::production()
                },
            );
            if let Some(error) = fatal {
                return Err(error);
            }
            check(cancelled)?;
            let expanded = expansion.context("GameModel ART source/includes")?;
            let warnings = expanded
                .diagnostics
                .into_iter()
                .map(|diagnostic| format!("GameModel ART {diagnostic}"))
                .collect();
            (expanded.ini, warnings)
        } else {
            (ini, Vec::new())
        };
        let (art_section, declaration, turret_offset) =
            extract_declaration(&ini, section.trim(), budget, cancelled)?;
        let temporary_bytes = add(reserves.temporary_bytes, reserves.directives.graph_bytes())?;
        drop(ini);
        drop(reserves);
        budget.release(temporary_bytes);
        let warning_bytes = warnings
            .iter()
            .try_fold(0, |total, warning| add(total, warning.capacity()))?;
        budget.charge(
            add(
                add(
                    art_root.capacity(),
                    add(art_section.capacity(), declaration.file.capacity())?,
                )?,
                add(
                    mul(warnings.capacity(), size_of::<String>())?,
                    warning_bytes,
                )?,
            )?,
            "GameModel retained ART declaration and diagnostics",
        )?;
        Ok(GameDeclaration {
            art_root,
            art_section,
            declaration,
            turret_offset,
            warnings,
        })
    }

    fn read_game_model_light(
        &mut self,
        budget: &mut Budget,
        dependencies: &mut Vec<scene3d::Dependency3d>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<([f32; 32], Vec<String>)> {
        let vpl = self.scene3d_asset(
            "VOXELS.VPL",
            false,
            budget,
            dependencies,
            cancelled,
            |bytes, budget| {
                // Account for every page the core will allocate, even when the
                // shading curve only samples pages 0..31. Invalid input is local.
                if let Ok(pages) = word(bytes, 8)
                    && pages <= bytes.len().saturating_sub(784) / 256
                {
                    budget.charge(
                        add(mul(pages, 256)?, size_of::<VplFile>())?,
                        "GameModel VPL parser pages",
                    )?;
                }
                Ok(VplFile::from_bytes(bytes))
            },
        )?;
        let palette = self.scene3d_asset(
            "unittem.pal",
            false,
            budget,
            dependencies,
            cancelled,
            |bytes, budget| {
                budget.charge(4096, "GameModel unittem.pal parser")?;
                Ok(Palette::from_bytes(bytes))
            },
        )?;
        let mut warnings = Vec::new();
        let vpl = light_resource(vpl, "VOXELS.VPL", &mut warnings).filter(|vpl| {
            if !vpl.pages_slice().is_empty() {
                return true;
            }
            warnings.push("GameModel lighting: VOXELS.VPL has no pages; using retail curve".into());
            false
        });
        let palette = light_resource(palette, "unittem.pal", &mut warnings).filter(|pal| {
            if (32..240u8).any(|index| {
                let c = pal.color(index);
                c.r != 0 || c.g != 0 || c.b != 0
            }) {
                return true;
            }
            warnings.push("GameModel lighting: unittem.pal has no lightness in entries 32..239; using retail curve".into());
            false
        });
        check(cancelled)?;
        Ok((
            game_light::page_brightness(vpl.as_ref(), palette.as_ref()),
            warnings,
        ))
    }
}

fn light_resource<T, E: std::fmt::Display>(
    source: Option<(std::result::Result<T, E>, String)>,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<T> {
    match source {
        Some((Ok(value), _)) => Some(value),
        Some((Err(error), _)) => {
            warnings.push(format!(
                "GameModel lighting: invalid {name} ({error}); using retail curve"
            ));
            None
        }
        None => {
            warnings.push(format!(
                "GameModel lighting: missing {name}; using retail curve"
            ));
            None
        }
    }
}

fn checked_model_name(declaration: &GameDeclaration, expected: Option<&str>) -> Result<String> {
    let name = &declaration.declaration.file;
    validate_name(name).context("GameModel declaration: invalid Model virtual name")?;
    let name = name.replace('\\', "/");
    ensure!(
        name.rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("glb")),
        "GameModel declaration [{}]: Model={name} is not a GLB",
        declaration.art_section
    );
    if let Some(expected) = expected {
        validate_name(expected)
            .context("GameModel declaration: invalid expected Model virtual name")?;
        ensure!(
            name.eq_ignore_ascii_case(&expected.replace('\\', "/")),
            "GameModel declaration [{}]: Model={name} does not match selected GLB {expected}; no resource substituted",
            declaration.art_section
        );
    }
    Ok(name)
}

fn materialize_game(
    model: &Model,
    declaration: GameDeclaration,
    page_brightness: [f32; 32],
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<GameModelMetadata3d> {
    let mut limits = GameModelLimits3d::default();
    limits.max_bytes = limits.max_bytes.min(budget.available());
    let layout =
        build_game_model_layout_with_limits(model, declaration.declaration.size, limits, cancelled)
            .context("GameModel named part layout / ModelSize")?;
    budget.charge(layout.memory_bytes(), "GameModel layout/core scratch")?;
    let body_rest_bounds = layout.body_rest_bounds();
    let tilt_half_sizes = match declaration.declaration.voxels {
        // Match locked voxel_asset_catalog::tilt_half_sizes for ART sizes.
        Some([x, y]) => [f32::from(y) * 0.5 + 0.5, f32::from(x) * 0.5],
        None => vera20k_core::rules::voxel_asset_catalog::model_tilt_half_sizes(
            body_rest_bounds,
            declaration.declaration.size,
        )
        .context("GameModel native tilt half sizes")?,
    };
    let count = layout
        .parts()
        .iter()
        .try_fold(0, |count, part| add(count, part.instances().len()))?;
    budget.charge(
        add(
            size_of::<GameModelMetadata3d>(),
            add(
                mul(layout.parts().len(), size_of::<GameModelPart3d>())?,
                mul(count, size_of::<GameModelInstance3d>())?,
            )?,
        )?,
        "GameModel owned part/instance metadata",
    )?;
    let largest_part = layout
        .parts()
        .iter()
        .map(|part| part.instances().len())
        .max()
        .unwrap_or(0);
    budget.charge(
        add(
            size_of::<GamePartSample3d>(),
            mul(largest_part, size_of::<GamePrimitivePose3d>())?,
        )?,
        "GameModel rest sample scratch",
    )?;
    let mut parts = Vec::with_capacity(layout.parts().len());
    let mut instances = Vec::with_capacity(count);
    for part in layout.parts() {
        check(cancelled)?;
        let start = instances.len();
        let rest = layout
            .sample_part(part.part, None, cancelled)?
            .context("GameModel layout lost a named part")?;
        instances.extend(
            rest.primitives
                .into_iter()
                .map(|primitive| GameModelInstance3d {
                    part: part.part,
                    node: primitive.node,
                    mesh: primitive.mesh,
                    primitive: primitive.primitive,
                    rest_world: primitive.raw_world,
                    animation_bounds: None,
                }),
        );
        parts.push(GameModelPart3d {
            part: part.part,
            root_node: part.root_node,
            clip: part.clip,
            frame_count: part
                .clip
                .map_or(1, |clip| model.animations[clip].frame_count()),
            rest_bounds: part.rest_bounds,
            instances: start..instances.len(),
        });
    }
    let animation_bounds =
        game_instance_envelopes(model, &parts, &mut instances, budget, cancelled)?;
    check(cancelled)?;
    Ok(GameModelMetadata3d {
        art_root: declaration.art_root,
        art_section: declaration.art_section,
        declaration: declaration.declaration,
        turret_offset: declaration.turret_offset,
        tilt_half_sizes,
        page_brightness,
        gltf_to_voxels: layout.gltf_to_voxels(),
        body_rest_bounds,
        parts,
        instances,
        animation_bounds,
    })
}

/// One conservative hierarchy pass per unique selected GAME clip. Shared
/// fallback clips are evaluated once, raw-only clips are excluded, and full
/// ancestor chains are retained even when a named part lies outside the scene.
/// No key-sampling approximation or Cartesian product of part frames is used.
fn game_instance_envelopes(
    model: &Model,
    parts: &[GameModelPart3d],
    instances: &mut [GameModelInstance3d],
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<ModelBounds>> {
    budget.charge(
        add(
            envelope_scratch_bytes(model.nodes.len())?,
            mul(instances.len(), 128)?,
        )?,
        "GameModel animation hierarchy and primitive bounds scratch",
    )?;
    let clips: std::collections::BTreeSet<_> = parts.iter().filter_map(|part| part.clip).collect();
    let work = clips
        .iter()
        .try_fold(mul(model.nodes.len(), clips.len())?, |total, &clip| {
            model.animations[clip]
                .channels
                .iter()
                .try_fold(total, |total, channel| {
                    add(total, add(1, channel.values.len())?)
                })
        })?;
    ensure!(
        work <= GameModelLimits3d::default().max_work,
        "GameModel animation envelope work limit exceeded"
    );
    let mut local_bounds = std::collections::BTreeMap::new();
    let mut locals = Vec::with_capacity(instances.len());
    for instance in instances.iter_mut() {
        check(cancelled)?;
        let key = (instance.mesh, instance.primitive);
        let local = if let Some(bounds) = local_bounds.get(&key) {
            *bounds
        } else {
            let mut bounds = None;
            let primitive = &model.meshes[instance.mesh].primitives[instance.primitive];
            if !primitive.indices.is_empty() {
                for (index, position) in primitive.positions.iter().enumerate() {
                    if index.is_multiple_of(1024) {
                        check(cancelled)?;
                    }
                    include(&mut bounds, *position)?;
                }
            }
            local_bounds.insert(key, bounds);
            bounds
        };
        let mut world = None;
        if let Some(local) = local {
            for corner in corners(local) {
                include(
                    &mut world,
                    model_file::transform_point(&instance.rest_world, corner),
                )?;
            }
        }
        instance.animation_bounds = world;
        locals.push(local);
    }
    for clip in clips {
        check(cancelled)?;
        let envelopes = node_envelopes_for_clips(model, &|index| index == clip, cancelled)?;
        for part in parts.iter().filter(|part| part.clip == Some(clip)) {
            for index in part.instances.clone() {
                check(cancelled)?;
                instances[index].animation_bounds = locals[index]
                    .map(|local| envelopes[instances[index].node].bounds(local))
                    .transpose()?;
            }
        }
    }
    let mut combined = None;
    for instance in instances {
        check(cancelled)?;
        if let Some(bounds) = instance.animation_bounds {
            include(&mut combined, bounds.min)?;
            include(&mut combined, bounds.max)?;
        }
    }
    Ok(combined)
}

fn extract_declaration(
    ini: &IniFile,
    section: &str,
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<(String, ModelDecl, [i32; 3])> {
    check(cancelled)?;
    let reserve = registry_peak(ini, cancelled)?;
    budget.charge(reserve, "GameModel production ArtRegistry reserve")?;
    let registry = ArtRegistry::from_ini(ini);
    check(cancelled)?;
    let (actual, declaration) = registry.resolve_declared_model(section, section)
        .with_context(|| format!("GameModel declaration [{section}]: no valid production Model= + ModelSize= declaration; no raw/VXL fallback"))?;
    let turret_offset = registry
        .get(section)
        .or_else(|| registry.get(actual))
        .map_or([0; 3], |art| art.turret_offset);
    let result = (actual.to_owned(), declaration.clone(), turret_offset);
    drop(registry);
    budget.release(reserve);
    Ok(result)
}

fn registry_peak(ini: &IniFile, cancelled: &dyn Fn() -> bool) -> Result<usize> {
    let names = ini.section_names();
    let count = names.len();
    ensure!(
        count <= ART_SECTIONS_MAX,
        "GameModel declaration: ART section limit exceeded (2048)"
    );
    // The locked from_ini inserts one ArtEntry and folded index for each
    // section in either the ordinary or VERA maps, plus ordinary hide/height,
    // theater, and AnimConfigs index/vector entries. Account for their
    // capacity and simultaneous old/new backing during growth (4x).
    let row = size_of::<(String, ArtEntry)>()
        + size_of::<(String, String)>()
        + size_of::<(String, bool)>()
        + size_of::<(String, i32)>()
        + size_of::<(String, (bool, bool))>()
        + size_of::<(String, u32)>()
        + size_of::<AnimTypeRuntimeConfig>()
        + 8; // hash-table control bytes across the maps above
    // ArtEntry already includes the inline 21 power flags and the fixed
    // AddOccupy/RemoveOccupy arrays. Out-of-line buffers are the building
    // animation Vec (<=21, grows to 32), up to three 15-native-byte names
    // per slot (<=30 UTF-8 B each), plus eight pads, eight damage offsets
    // and ten muzzle positions. Include allocator rounding for the small names.
    let slots = 32 * size_of::<BuildingAnimConfig>()
        + 21 * 3 * 64
        + 8 * size_of::<DockPad>()
        + 8 * size_of::<DamageFireOffset>()
        + 10 * size_of::<(i32, i32)>();
    let mut bytes = add(
        size_of::<ArtRegistry>() + 16 * 1024,
        mul(count, 4 * row + slots)?,
    )?;
    let mut entries = 0;
    for name in names {
        check(cancelled)?;
        let Some(body) = ini.section(name) else {
            continue;
        };
        // Folded names use Unicode uppercase, so include its actual UTF-8
        // length. Up to four owned folded keys and three originals cover
        // maps, temporary image IDs and the selected declaration's clone.
        let folded_bytes = name
            .chars()
            .flat_map(char::to_uppercase)
            .map(char::len_utf8)
            .sum::<usize>();
        bytes = add(bytes, add(mul(folded_bytes, 4)?, mul(name.len(), 3)?)?)?;
        let mut longest = 0;
        for key in body.physical_keys() {
            entries = add(entries, 1)?;
            ensure!(
                entries <= ART_ENTRIES_MAX,
                "GameModel declaration: ART entry limit exceeded (32768)"
            );
            // Use the native-visible value, including CRC-key lookup, just as
            // from_ini does. All of its other owned file/name values truncate
            // or copy the input (or the section ID). 32 such strings cover
            // ArtEntry declarations/filenames, runtime Image/AlphaImage/
            // CustomPalette/CreateUnit, and reader temporaries. The general
            // string allowance also includes allocator rounding and diagnostics.
            longest = longest.max(body.raw_value(key).map_or(0, str::len));
        }
        bytes = add(bytes, mul(32, add(longest, 32)?)?)?;
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "model3d_game_backend_tests.rs"]
mod tests;
