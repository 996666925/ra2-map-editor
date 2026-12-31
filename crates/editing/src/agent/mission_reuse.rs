//! Adapters to the GUI's inline authoring, markers and byte-preserving packages.
use super::{
    domains::{kind_name, mission_kind},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use mission::portable::{ExternalKind, ExternalRef, Options, Package};
use ra2_map_document::mission;
use ra2_map_mcp::domains::*;

fn external(source: &MissionPackageReference) -> ExternalRef {
    ExternalRef {
        kind: match &source.reference {
            PackageReferenceKind::Mission { category } => {
                ExternalKind::Mission(mission_kind(*category).into())
            }
            PackageReferenceKind::Waypoint { letters } => {
                ExternalKind::Waypoint { letters: *letters }
            }
            PackageReferenceKind::Country => ExternalKind::Country,
            PackageReferenceKind::Type { registry } => ExternalKind::Type {
                registry: registry.clone(),
            },
            PackageReferenceKind::Resource { name } => {
                ExternalKind::Resource { name: name.clone() }
            }
        },
        id: source.id.clone(),
    }
}
fn reference(source: &ExternalRef) -> Json {
    let kind = match &source.kind {
        ExternalKind::Mission(k) => json!({"kind":"mission","category":kind_name((*k).into())}),
        ExternalKind::Waypoint { letters } => json!({"kind":"waypoint","letters":letters}),
        ExternalKind::Country => json!({"kind":"country"}),
        ExternalKind::Type { registry } => json!({"kind":"type","registry":registry}),
        ExternalKind::Resource { name } => json!({"kind":"resource","name":name}),
    };
    json!({"reference":kind,"id":source.id})
}
pub(super) fn decode(encoded: &str) -> Result<Package> {
    ensure!(
        encoded.len() <= mission::portable::MAX_BYTES.div_ceil(3) * 4,
        "Package exceeds size limit"
    );
    let bytes = STANDARD
        .decode(encoded)
        .context("Package must be standard base64 of .r2logic bytes")?;
    Package::from_bytes(&bytes)
}
fn options(scene: &MapScene, remaps: &[MissionPackageRemap]) -> Result<Options> {
    let mut options = Options {
        external_definitions: scene.mission_definitions.as_ref().clone(),
        ..Default::default()
    };
    for remap in remaps {
        ensure!(
            options
                .remaps
                .insert(external(&remap.source), remap.target.clone())
                .is_none(),
            "Duplicate package remapping source"
        );
    }
    Ok(options)
}
fn allocation_row(allocation: &mission::portable::Allocation) -> Json {
    json!({
        "kind": "allocation", "category": allocation.kind,
        "source": allocation.source, "target": allocation.target,
    })
}

pub(super) fn export(page: &mut query::Page, document: &MapDocument, trigger: &str) -> Result<()> {
    let package = Package::export(document, trigger)?;
    let bytes = package.to_bytes()?;
    // Align on complete three-byte groups so only the final chunk can carry padding.
    const CHUNK_BYTES: usize = 32_768 / 4 * 3;
    let chunks = bytes.chunks(CHUNK_BYTES);
    let count = chunks.len();
    page.extend(chunks.enumerate(), |(index, data)| {
        json!({
            "chunk": index, "chunks": count, "data_base64": STANDARD.encode(data),
            "byte_length": bytes.len(), "root": package.root(), "name": package.name(),
            "package_version": package.version(), "format": "r2logic",
            "encoding": "concatenate_base64_chunks",
        })
    });
    Ok(())
}

pub(super) fn preview(
    page: &mut query::Page,
    document: &MapDocument,
    scene: &MapScene,
    encoded: &str,
    remaps: &[MissionPackageRemap],
) -> Result<()> {
    let package = decode(encoded)?;
    let preview = package.preview(document, &options(scene, remaps)?)?;
    page.push(|| {
        json!({
            "kind": "summary", "root": preview.root,
            "allocation_count": preview.allocations.len(),
            "requirement_count": preview.requirements.len(),
            "unresolved_count": preview.unresolved.len(),
            "ready": preview.unresolved.is_empty(),
        })
    });
    page.extend(&preview.allocations, allocation_row);
    page.extend(&preview.requirements, |requirement| {
        let issue = preview
            .issues
            .iter()
            .find(|i| i.requirement == *requirement);
        json!({
            "kind": "requirement", "source": reference(requirement),
            "resolved": !preview.unresolved.contains(requirement),
            "issue": issue.map(|i| &i.message),
        })
    });
    Ok(())
}

pub(super) fn import(
    document: &mut MapDocument,
    scene: &MapScene,
    encoded: &str,
    remaps: &[MissionPackageRemap],
) -> Result<Json> {
    let package = decode(encoded)?;
    let options = options(scene, remaps)?;
    let preview = package.preview(document, &options)?;
    let id = package.import(document, &options)?;
    Ok(json!({
        "id": id,
        "allocations": preview.allocations.iter().map(allocation_row).collect::<Vec<_>>(),
        "external_mappings": remaps.len(),
        "spatial_bindings_imported": false,
    }))
}

pub(super) fn inline(
    document: &mut MapDocument,
    scene: &MapScene,
    slot: &MissionSlot,
    spec: &InlineDefinition,
) -> Result<Json> {
    let kind = match spec.kind {
        InlineKind::Script => mission::Kind::Script,
        InlineKind::TaskForce => mission::Kind::TaskForce,
        InlineKind::Team => mission::Kind::Team,
        InlineKind::Trigger => mission::Kind::Trigger,
        InlineKind::Tag => mission::Kind::Tag,
        InlineKind::Variable => mission::Kind::Variable,
    };
    let requires_member = kind == mission::Kind::TaskForce
        || (kind == mission::Kind::Team && spec.task_force.is_none());
    let member = if requires_member {
        let member = spec
            .member
            .as_ref()
            .context("A real member type/count is required for a new TaskForce")?;
        ensure!(
            scene
                .mission_definitions
                .object_types
                .contains(&member.type_id),
            "Unknown member type; query object_types first"
        );
        Some(member)
    } else {
        None
    };
    let waypoint = if matches!(kind, mission::Kind::Script | mission::Kind::Team) {
        spec.waypoint
            .context("An existing waypoint index is required for Script/Team")?
    } else {
        0
    };
    let id = mission::inline::create_and_bind(
        document,
        &mission::inline::Slot {
            source_kind: mission_kind(slot.source_kind),
            source_id: slot.source_id.clone(),
            field: slot.field.clone(),
            row: slot.row.map(usize::from),
            index: usize::from(slot.index),
        },
        &mission::inline::NewDefinition {
            kind,
            name: spec.name.clone(),
            owner: spec.owner.clone(),
            script: spec.script.clone(),
            task_force: spec.task_force.clone(),
            trigger: spec.trigger.clone(),
            member_type: member.map(|m| m.type_id.clone()).unwrap_or_default(),
            member_count: member.map_or(0, |m| m.count),
            waypoint,
        },
    )?;
    Ok(json!({"id":id,"category":kind_name(kind),"bound_slot":slot}))
}
