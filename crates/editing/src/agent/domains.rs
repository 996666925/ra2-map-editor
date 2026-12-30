//! Domain commands call the document services used by the graphical editor.
use super::*;
use ra2_map_document::{
    crate_settings, lighting, map_settings,
    mission::{self, Kind},
};
use ra2_map_mcp::domains::*;

pub(super) fn mission_kind(kind: MissionKind) -> Kind {
    match kind {
        MissionKind::Basic => Kind::Basic,
        MissionKind::House => Kind::House,
        MissionKind::Trigger => Kind::Trigger,
        MissionKind::Tag => Kind::Tag,
        MissionKind::CellTag => Kind::CellTag,
        MissionKind::TaskForce => Kind::TaskForce,
        MissionKind::Script => Kind::Script,
        MissionKind::Team => Kind::Team,
        MissionKind::Variable => Kind::Variable,
        MissionKind::AiTrigger => Kind::AiTrigger,
        MissionKind::Global => Kind::Global,
    }
}
pub(super) fn kind_name(kind: Kind) -> String {
    match kind {
        Kind::Basic => "basic",
        Kind::House => "house",
        Kind::Trigger => "trigger",
        Kind::Tag => "tag",
        Kind::CellTag => "cell_tag",
        Kind::TaskForce => "task_force",
        Kind::Script => "script",
        Kind::Team => "team",
        Kind::Variable => "variable",
        Kind::AiTrigger => "ai_trigger",
        Kind::Global => "global",
    }
    .into()
}
fn enum_name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .into()
}
fn diagnostics(document: &MapDocument, scene: &MapScene) -> Vec<Json> {
    mission::diagnostics(document,Some(&scene.mission_definitions)).into_iter().map(|d|json!({"category":kind_name(d.issue.kind),"id":d.issue.id,"field":d.field,"severity":format!("{:?}",d.severity),"message":d.issue.message,"cell":d.issue.cell})).collect()
}
fn ini_source_sha256(document: &MapDocument) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(document.base.raw.bytes.as_ref()))
}
fn ini_target(source_sha256: &str, section: &str, key: &str, target: &Target) -> IniEntryTarget {
    IniEntryTarget {
        source_sha256: source_sha256.into(),
        section: section.into(),
        key: key.into(),
        entry: match target {
            Target::IniLine(line) => IniEntryIdentity::Line { line: *line },
            Target::IniNew(_, _) => IniEntryIdentity::Pending,
            _ => unreachable!("physical INI entries only"),
        },
    }
}
fn check_ini_edit(document: &MapDocument, section: &str, key: &str) -> Result<()> {
    ra2_map_document::ini_edit::validate_target(section, key)?;
    ensure!(
        !matches!(
            section,
            "Tubes"
                | "TunnelPortalBackup"
                | "TunnelPortalFacing"
                | "TunnelReverse"
                | "EditorStartupGarrison"
                | "VeraDerelicts"
                | "EditorTriggerInfo"
                | "YRMapEditorLayersPack"
                | "VeraWasmRulesPack"
                | "VeraWasmUIPack"
                | "YRMapEditorProduction"
                | "YRMapEditorProductionAIBuildThis"
                | "YRMapEditorProductionTechLevel"
                | "YRMapEditorProductionBuildLimit"
                | "YRMapEditorProductionBaseNodes"
        ) && section != vera20k_core::map::ext_module_pack::SECTION,
        "Use the dedicated typed editor command for this structured INI section"
    );
    ensure!(
        !mission::Kind::ALL
            .iter()
            .any(|kind| kind.registry() == section)
            && !["Events", "Actions", "AITriggerTypesEnable"].contains(&section)
            && !mission::Kind::ALL
                .iter()
                .filter(|kind| kind.section_definition())
                .any(|kind| mission::ids(document, *kind).iter().any(|id| id == section)),
        "Use mission_edit for mission definitions"
    );
    Ok(())
}
fn ini_repeated_section(document: &MapDocument, section: &str) -> bool {
    document
        .base
        .raw
        .lines
        .iter()
        .filter(|row| {
            row.section == section
                && document.base.raw.bytes[row.bytes.clone()]
                    .trim_ascii_start()
                    .starts_with(b"[")
        })
        .take(2)
        .count()
        > 1
}
fn ini_native_ambiguous(document: &MapDocument, section: &str, key: &str) -> bool {
    ini_repeated_section(document, section)
        || !document.base.reads_ares
            && document
                .physical_ini_entries(section)
                .iter()
                .filter(|(_, candidate, _)| candidate == key)
                .take(2)
                .count()
                > 1
}
fn ini_effective_target(document: &MapDocument, section: &str, key: &str) -> Option<Target> {
    let mut entries = document
        .physical_ini_entries(section)
        .into_iter()
        .filter(|(_, candidate, bytes)| candidate == key && !bytes.is_empty());
    if document.base.reads_ares {
        entries.next_back()
    } else {
        entries.next()
    }
    .map(|(target, _, _)| target)
}
pub(super) fn query(document: &MapDocument, scene: &MapScene, query: &Query) -> Result<Vec<Json>> {
    Ok(match query {
        Query::SymmetryMapping {axis,offset,cells} => {
            let mode=crate::editing::symmetry::mode(*axis);
            crate::editing::symmetry::check_offset(scene,mode,*offset)?;
            cells.iter().map(|&cell| {
                let target=document.check_cell(cell).ok().and_then(|_|crate::editing::symmetry::mirror_cell(scene,cell,mode,*offset));
                json!({"cell":cell,"target":target,"available":target.is_some(),"on_axis":target==Some(cell),"axis":axis,"offset":offset,"units":"logical_cells"})
            }).collect()
        },
        Query::RoomOptions => {
            let draft=ra2_map_document::room_options::Draft::read(document);
            ra2_map_document::room_options::FIELDS.iter().map(|(key,label,default,min,max,boolean)|json!({"key":key,"label":label,"engine_default":default,"minimum":min,"maximum":max,"boolean":boolean,"default":draft.defaults.get(*key).copied().flatten(),"forced":draft.forced.get(*key).copied().flatten(),"inherit_value":null,"units":if *key=="GameSpeed" {"0=fastest, 6=slowest"}else{"semantic_value"}})).collect()
        },
        Query::Recoveries => bail!("Recovery listings require an application_context_id"),
        Query::Tunnels => crate::editing::tunnel_edit::query(document),
        Query::TunnelArtFamilies => crate::editing::tunnel_edit::art_families(scene),
        Query::MapUiTree => {
            let draft=ra2_map_ui::map_ui_layout::Draft::read(document);
            draft.parts.iter().map(|p|json!({"name":p.name,"parent":p.parent,"children":p.children,"fields":p.fields.iter().map(|(key,value)|json!({"key":key,"value":value})).collect::<Vec<_>>(),"root_index":draft.roots.iter().position(|r|r.eq_ignore_ascii_case(&p.name)),"source":"current_document"})).collect()
        },
        Query::MapUiArt => scene.mission_resources.choices.get("UiArt").into_iter().flatten().map(|(name,source)|json!({"name":name,"source":source})).collect(),
        Query::MapUiGeometry {screen} => {
            ensure!((320..=7680).contains(&screen.width) && (200..=4320).contains(&screen.height),"Invalid virtual screen size");
            let draft=ra2_map_ui::map_ui_layout::Draft::read(document);
            draft.parts.iter().map(|p|{
                let size=draft.geometry_size(&p.name);
                let rect=draft.geometry_rect(&p.name,screen.pixels());
                let hold=p.fields.iter().find(|(key,_)|key.eq_ignore_ascii_case("Hold")).map_or("TopLeft",|(_,value)|value.as_str());
                json!({"name":p.name,"parent":p.parent,"hold":hold,"screen":screen,"units":"logical_game_pixels","size":size.as_ref().ok(),"rect":rect.as_ref().ok(),"available":rect.is_ok(),"reason":rect.err().map(|e|e.to_string()),"measurement":"explicit_dimensions_only","engine_font_or_dynamic_preview":false})
            }).collect()
        },
        Query::InformationFields => {
            use ra2_map_document::map_information::{Draft, FIELDS, Kind};
            let draft = Draft::read(document);
            FIELDS.iter().map(|f| {
                let constraint = match f.kind {
                    Kind::Boolean => json!({"kind":"boolean"}),
                    Kind::Integer(min,max) => json!({"kind":"integer","minimum":min,"maximum":max}),
                    Kind::Fraction => json!({"kind":"fraction"}),
                    Kind::Text(max) => json!({"kind":"text","max_length":max}),
                    Kind::Briefing => json!({"kind":"briefing"}),
                    Kind::Speed => json!({"kind":"speed"}),
                    Kind::Choice(options) => json!({"kind":"choice","options":options}),
                    Kind::Units => json!({"kind":"csv","items":"type_id","max_bytes":510-f.key.len()}),
                    Kind::Limits => json!({"kind":"csv","items":"integer","minimum":-1,"max_bytes":510-f.key.len()}),
                    Kind::NonNegativeNumber => json!({"kind":"number","minimum":0}),
                };
                json!({"section":f.section,"key":f.key,"label":f.label,"group":format!("{:?}",f.group),"snow_only":f.snow_only,"constraint":constraint,"value":draft.values.get(&(f.section,f.key))})
            }).collect()
        },
        Query::Production => {
            use ra2_map_document::production_settings::{self, Restriction};
            let disabled = production_settings::read(document);
            Restriction::ALL.iter().map(|r| {
                let restriction = match r {
                    Restriction::Air => ProductionRestriction::Air,
                    Restriction::Naval => ProductionRestriction::Naval,
                    Restriction::Land => ProductionRestriction::Land,
                    Restriction::Infantry => ProductionRestriction::Infantry,
                    Restriction::Buildings => ProductionRestriction::Buildings,
                    Restriction::Defenses => ProductionRestriction::Defenses,
                    Restriction::SuperweaponBuildings => ProductionRestriction::SuperweaponBuildings,
                    Restriction::Spies => ProductionRestriction::Spies,
                    Restriction::StolenTech => ProductionRestriction::StolenTech,
                };
                json!({"restriction":restriction,"label":r.label(),"disabled":disabled.contains(r),"affected_types":scene.catalog.production_inventory.as_ref().map(|inventory|inventory.iter().filter(|(_,groups)|groups.contains(r)).map(|(id,_)|id).collect::<Vec<_>>())})
            }).collect()
        },
        Query::BaseNodes {house} => ra2_map_document::base_nodes::read(document,house)?.iter().enumerate().map(|(index,n)|json!({"index":index,"building":n.building,"cell":n.cell,"control":n.control(),"raw_bytes":n.raw,"matching_object_ids":ra2_map_document::base_nodes::matching_structures(document,house,n).iter().map(u64::to_string).collect::<Vec<_>>()})).collect(),
        Query::ScriptOpcodes => mission::schema::scripts::opcodes().map(|op|json!({"opcode":op.id,"name":op.name,"hint":op.hint,"parameters":op.parameters.iter().map(|p|json!({"index":p.index,"label":p.label,"kind":format!("{:?}",p.kind)})).collect::<Vec<_>>()})).collect(),
        Query::ObjectTypes{section,filter}=>scene.catalog.object_types.iter().filter(|(s,_)|section.is_none_or(|section|section.name()==s.as_str())).flat_map(|(section,ids)|ids.iter().filter(|id|filter.as_ref().is_none_or(|q|id.to_lowercase().contains(&q.to_lowercase())||scene.catalog.object_name(id).to_lowercase().contains(&q.to_lowercase()))).map(move |id|json!({"section":section,"type_id":id,"name":scene.catalog.object_name(id),"footprint_offsets":placement::offsets(scene,section,id),"renderable":scene.sprites.get(section,id).is_some_and(|s|s.image.is_some()),"resource_revision":scene.revision.id(),"source":"active_resource_catalog"}))).collect(),
        Query::ObjectProperties{object_id}=>{
            let included=object_id.starts_with("included:");
            let id=object_id.strip_prefix("included:").unwrap_or(object_id).parse::<u64>().context("object_id must be a decimal identity or a returned included identity")?;
            let r=if included {scene.included_record_entries().find(|(entry,_)|*entry==id).map(|(_,r)|r)}else{document.record(id)}.context("Object does not exist in this document/candidate")?;
            let values=r.fields();
            let mut fields=vec![json!({"key":"type_id","value":r.type_id(),"writable":r.section!="Waypoints","source":"current_document"})];
            if r.section=="Waypoints" {fields.push(json!({"key":"index","value":r.key,"writable":true,"minimum":0,"maximum":18277,"command":"renumber_waypoint"}));}
            if matches!(r.section.as_str(),"Structures"|"Units"|"Infantry"|"Aircraft"){
                fields.extend([json!({"key":"owner","value":values.first(),"writable":true}),json!({"key":"health","value":values.get(2),"writable":true,"minimum":0,"maximum":256}),json!({"key":"facing","value":values.get(if r.section=="Infantry"{7}else{5}),"writable":true,"minimum":0,"maximum":255,"unit":"256 directions per turn"}),json!({"key":"startup_owner","value":ra2_map_document::startup_owner::get(document,r),"writable":ra2_map_document::startup_owner::available(document,r),"minimum":0,"maximum":119})]);
            }
            if r.section=="Structures"{fields.extend([json!({"key":"derelict","value":r.derelict,"writable":true}),json!({"key":"startup_garrison","value":ra2_map_document::startup_garrison::infantry(document,r),"writable":true,"source":"managed_mission_graph"})]);}
            for field in ra2_map_document::object_properties::fields(&r.section){
                let (kind,min,max)=match field.kind{ra2_map_document::object_properties::Kind::Text=>("text",None,None),ra2_map_document::object_properties::Kind::Flag=>("flag",Some(0),Some(1)),ra2_map_document::object_properties::Kind::Number(min,max)=>("number",Some(min),Some(max))};
                fields.push(json!({"key":field.index.to_string(),"index":field.index,"name":field.name,"kind":kind,"value":values.get(field.index),"minimum":min,"maximum":max,"writable":true}));
            }
            if included {for field in &mut fields {field["writable"]=json!(false);field["source"]=json!("resolved_include");}}
            fields
        },
        Query::TerrainTemplates{tile_id,filter}=>scene.brushes.iter().filter(|b|tile_id.is_none_or(|id|b.key.tile_id==id) && filter.as_ref().is_none_or(|q|b.label.to_lowercase().contains(&q.to_lowercase()))).map(|b|json!({"tile_id":b.key.tile_id,"variant":b.key.variant,"subtile":b.key.sub_tile,"raw":b.raw,"label":b.label,"template":scene.palette.templates.get(&(b.key.tile_id,b.key.variant)).map(|t|json!({"width":t.width,"height":t.height,"cells":t.cells.iter().map(|v|v.map(|v|json!({"height":v.height,"slope":v.slope,"terrain":v.terrain}))).collect::<Vec<_>>()})),"can_fill":fill_tools::material(scene,b).is_ok(),"resource_revision":scene.revision.id()})).collect(),
        Query::TerrainMaterials=>scene.brushes.iter().filter(|b|fill_tools::material(scene,b).is_ok()).map(|b|json!({"material":b.raw,"tile_id":b.key.tile_id,"label":b.label})).collect(),
        Query::TerrainCatalog{..}|Query::TerrainDetails{..}|Query::TerrainAtlas{..}=>bail!("Terrain discovery uses the resource query path"),
        Query::OverlayTypes{filter}=>scene.catalog.overlays.iter().enumerate().filter(|(_,id)|filter.as_ref().is_none_or(|q|id.to_lowercase().contains(&q.to_lowercase())||scene.catalog.object_name(id).to_lowercase().contains(&q.to_lowercase()))).map(|(index,id)|{let mut frames:Vec<_>=scene.sprites.overlay_frames.keys().filter_map(|(name,frame)|(name==id).then_some(*frame)).collect();frames.sort();json!({"type_id":id,"index":index,"name":scene.catalog.object_name(id),"prepared_frames":frames,"writable":index<document.base.overlay_type_limit(),"resource_revision":scene.revision.id()})}).collect(),
        Query::MapSettings=>vec![json!({"size":[document.base.header.width,document.base.header.height],"local":map_settings::Options::from_document(document).local,"fill_level":document.base.header.level,"resize_constraints":{"minimum_dimension":20,"maximum_dimension":1004,"maximum_span":ra2_map_document::new_map::MAX_MAP_SPAN,"local_margins":{"left":2,"top":2,"right":2,"bottom":6}},"title":document.ini_text("Basic","Name"),"author":document.ini_text("Basic","Author"),"starting_bases":map_settings::starting_bases(document),"lighting":lighting::Draft::read(document).values,"crates":crate_settings::Draft::read(document).values,"source":"current_document"})],
        Query::MissionDefinitions {category,filter}=>{
            let kind=mission_kind(*category);
            scene.mission_definitions.candidates(document,kind).into_iter().filter(|(id,_)|filter.as_ref().is_none_or(|q|id.to_lowercase().contains(&q.to_lowercase()))).map(|(id,external)|json!({"id":id,"category":category,"external":external,"source":if external {&scene.mission_definitions.source} else {"current_document"}})).collect()
        }
        Query::MissionFields {category,id}=>mission::fields(document,mission_kind(*category),id).into_iter().map(|(key,value)|json!({"key":key,"value":String::from_utf8_lossy(&value),"raw_bytes":value})).collect(),
        Query::MissionReferences {category,id}=>mission::references(document).into_iter().filter(|r|category.is_none_or(|kind|r.to.0==mission_kind(kind) || r.from.0==mission_kind(kind)) && id.as_ref().is_none_or(|id|r.from.1==*id || r.to.1==*id)).map(|r|json!({"from":{"category":kind_name(r.from.0),"id":r.from.1},"field":r.field,"to":{"category":kind_name(r.to.0),"id":r.to.1},"cell":r.cell})).collect(),
        Query::MissionDiagnostics=>diagnostics(document,scene),
        Query::TriggerColors=>mission::markers::MarkerColor::ALL.iter().map(|c|json!({"color":c.name(),"rgb":c.rgb()})).collect(),
        Query::TriggerMarkers{trigger}=>mission::ids(document,Kind::Trigger).into_iter().filter(|id|trigger.as_ref().is_none_or(|t|t.eq_ignore_ascii_case(id))).map(|id|{let marker=mission::markers::read(document,&id);json!({"trigger":id,"color":marker.color.map(|c|c.name()),"raw_bytes":marker.raw,"has_opaque_tail":marker.has_opaque_tail,"source":"editor_only_metadata"})}).collect(),
        Query::MissionPackageExport{trigger}=>mission_reuse::export(document,trigger)?,
        Query::MissionPackagePreview{package_base64,remaps}=>mission_reuse::preview(document,scene,package_base64,remaps)?,
        Query::MissionTemplatePreview{..}=>bail!("Template reference requires the application library resolver"),
        Query::MissionOpcodes {list}=>mission::schema::opcodes(matches!(list,TriggerList::Events)).map(|op|json!({"opcode":op.id,"name":op.name,"hint":op.hint,"parameter_type":op.parameter_type,"parameters":op.parameters.iter().map(|p|json!({"index":p.index,"label":p.label,"kind":format!("{:?}",p.kind)})).collect::<Vec<_>>()})).collect(),
        Query::Objects {section,type_id}=>document.record_iter().map(|(id,r)|(id,r,false)).chain(scene.included_record_entries().map(|(id,r)|(id,r,true))).filter(|(_,r,_)|section.as_ref().is_none_or(|s|r.section==*s) && type_id.as_ref().is_none_or(|t|r.type_id()==*t)).map(|(id,r,included)|json!({"object_id":if included {format!("included:{id}")}else{id.to_string()},"object_ref":(!included).then_some(id),"section":r.section,"type_id":r.type_id(),"cell":r.cell(),"fields":r.fields(),"raw_bytes":r.value,"included":included,"writable":!included,"source":if included {"resolved_include"}else{"current_document"}})).collect(),
        Query::IniSections=>document.ini_section_names().into_iter().map(|section|json!({"section":section})).collect(),
        Query::IniFields {section}=>document.ini_entries(section).into_iter().map(|(target,key,value)|json!({"key":key,"value":String::from_utf8_lossy(&value),"raw_bytes":value,"physical_target":format!("{target:?}")})).collect(),
        Query::IniEntries {section} => {
            let source = ini_source_sha256(document);
            let entries = document.physical_ini_entries(section);
            let mut effective = BTreeMap::new();
            let mut counts = BTreeMap::new();
            let repeated_section=ini_repeated_section(document,section);
            for (target, key, bytes) in &entries {
                *counts.entry(key.clone()).or_insert(0usize)+=1;
                if !bytes.is_empty() {
                    if document.base.reads_ares { effective.insert(key.clone(), target.clone()); }
                    else { effective.entry(key.clone()).or_insert_with(||target.clone()); }
                }
            }
            entries.iter().map(|(target,key,bytes)| {
                let permission=check_ini_edit(document,section,key);
                json!({"target":ini_target(&source,section,key,target),"section":section,"key":key,"raw_bytes":bytes,"value":String::from_utf8_lossy(bytes),"effective":effective.get(key).is_some_and(|selected| selected==target),"effective_source":"document_logical_reader","native_effective_ambiguous":repeated_section || !document.base.reads_ares && counts[key]>1,"dialect":if document.base.reads_ares {"ares"} else {"vanilla"},"writable":permission.is_ok(),"write_blocker":permission.err().map(|error|error.to_string())})
            }).collect()
        },
    })
}
pub(super) fn map_ui(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[MapUiOperation],
) -> Result<Vec<Json>> {
    use ra2_map_ui::map_ui_layout::Draft;
    let original = Draft::read(document);
    let mut draft = original.clone();
    let mut results = Vec::new();
    let layout_fields = |layout: &MapUiLayout| {
        let mut fields = Vec::new();
        if let Some(hold) = layout.hold {
            fields.push(("Hold".to_string(), Some(enum_name(hold))));
        }
        for (key, value) in [
            ("X", layout.x.map(|v| v.to_string())),
            ("Y", layout.y.map(|v| v.to_string())),
            ("Width", layout.width.map(|v| v.to_string())),
            ("Height", layout.height.map(|v| v.to_string())),
        ] {
            if let Some(value) = value {
                fields.push((key.to_string(), Some(value)));
            }
        }
        fields
    };
    for operation in operations {
        let patch = |fields: &[MissionField]| {
            fields
                .iter()
                .map(|f| (f.key.clone(), f.value.value().map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        match operation {
            MapUiOperation::ArtReference { name, resource } => {
                let actual = resource.as_ref().map(|value| {
                    scene.mission_resources.choices.get("UiArt").into_iter().flatten()
                        .find(|(name,_)|name.eq_ignore_ascii_case(value))
                        .map(|(name,_)|name.as_str())
                        .context("UiArt resource is not loaded; refresh resources and query map_ui_art first")
                }).transpose()?;
                draft.set_art_reference(name, actual)?;
            }
            MapUiOperation::Drag { name, dx, dy, grid } => {
                draft.drag_component(name, [*dx, *dy], grid.map(MapUiGrid::pixels))?
            }
            MapUiOperation::Resize {
                name,
                screen,
                handle,
                dx,
                dy,
                grid,
            } => draft.resize_component(
                name,
                screen.pixels(),
                handle.edge(),
                [*dx, *dy],
                grid.map(MapUiGrid::pixels),
            )?,
            MapUiOperation::Reanchor {
                name,
                screen,
                anchor,
            } => draft.reanchor_component(name, screen.pixels(), &enum_name(anchor))?,
            MapUiOperation::Align {
                names,
                screen,
                alignment,
            } => {
                let (axis, along) = alignment.axis_and_along();
                draft.arrange_components(names, screen.pixels(), axis, Some(along))?;
            }
            MapUiOperation::Distribute {
                names,
                screen,
                axis,
            } => draft.arrange_components(
                names,
                screen.pixels(),
                if matches!(axis, MapUiAxis::Horizontal) {
                    0
                } else {
                    1
                },
                None,
            )?,
            MapUiOperation::Template { template, name } => draft.insert_template(
                match template {
                    MapUiTemplate::Objectives => 0,
                    MapUiTemplate::Actions => 1,
                    MapUiTemplate::Status => 2,
                },
                name,
            )?,
            MapUiOperation::Nudge { name, dx, dy } => {
                draft.nudge_component(name, *dx as f32, *dy as f32)?
            }
            MapUiOperation::Create {
                name,
                kind,
                parent,
                layout,
                fields,
            } => {
                ensure!(
                    !fields
                        .iter()
                        .any(|field| field.key.eq_ignore_ascii_case("Type")),
                    "Create kind declares Type; do not repeat it in fields"
                );
                let geometry = layout.as_ref().map(&layout_fields);
                if let Some(geometry) = &geometry {
                    ensure!(
                        !fields.iter().any(|field| geometry
                            .iter()
                            .any(|(key, _)| key.eq_ignore_ascii_case(&field.key))),
                        "Layout and fields repeat a geometry key; specify it once"
                    );
                }
                draft.create_component(name, &enum_name(kind), parent.as_deref())?;
                draft.patch_component(name, &patch(fields))?;
                if let Some(geometry) = geometry {
                    draft.patch_geometry(name, &geometry)?;
                }
            }
            MapUiOperation::Layout { name, layout } => {
                draft.patch_geometry(name, &layout_fields(layout))?
            }
            MapUiOperation::Patch { name, fields } => {
                draft.patch_component(name, &patch(fields))?
            }
            MapUiOperation::Rename { name, new_name } => draft.rename_component(name, new_name)?,
            MapUiOperation::Clone { name, new_name } => draft.clone_component(name, new_name)?,
            MapUiOperation::Delete { name, subtree } => draft.delete_component(name, *subtree)?,
            MapUiOperation::Move {
                name,
                parent,
                before,
            } => draft.move_component(name, parent.as_deref(), before.as_deref())?,
        }
        let opaque_anchor = match operation {
            MapUiOperation::Create { fields, .. } | MapUiOperation::Patch { fields, .. } => fields
                .iter()
                .any(|field| field.key.eq_ignore_ascii_case("Anchor")),
            _ => false,
        };
        let mut result = json!({"operation":operation,"status":"prepared"});
        if opaque_anchor {
            result["notes"] = json!([
                "Anchor is preserved as opaque data and does not set the built-in anchor. Use typed layout.hold or the actual INI key Hold. Query map_ui_geometry.hold to inspect the effective anchor."
            ]);
        }
        results.push(result);
    }
    draft.apply(&original, document)?;
    Ok(results)
}
pub(super) fn settings(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[SettingsOperation],
) -> Result<Vec<Json>> {
    let mut results = Vec::new();
    let mut lights = false;
    let mut crates = false;
    // One baseline digest per physical-edit batch, never one digest per row.
    let ini_source = operations
        .iter()
        .any(|op| matches!(op, SettingsOperation::IniEntry { .. }))
        .then(|| ini_source_sha256(document));
    for op in operations {
        match op {
            SettingsOperation::RoomOption { key, target, value } => {
                let mut draft = ra2_map_document::room_options::Draft::read(document);
                draft.set(
                    matches!(target, RoomOptionTarget::Forced),
                    &enum_name(key),
                    *value,
                )?;
                draft.apply(document)?;
            }
            SettingsOperation::Players { count } => {
                ra2_map_document::player_starts::set_count(document, *count)?
            }
            SettingsOperation::Information {
                section,
                key,
                value,
            } => {
                use ra2_map_document::map_information::{Draft, FIELDS};
                let section = enum_name(section);
                let field = FIELDS
                    .iter()
                    .find(|f| f.section == section && f.key == *key)
                    .context("Unknown map information field; query information_fields")?;
                let mut draft = Draft::read(document);
                draft.values.insert(
                    (field.section, field.key),
                    value.value().unwrap_or_default().into(),
                );
                draft.apply(document)?;
            }
            SettingsOperation::Production { disabled } => {
                use ra2_map_document::production_settings::{self, Restriction as R};
                let restrictions = disabled
                    .iter()
                    .map(|r| match r {
                        ProductionRestriction::Air => R::Air,
                        ProductionRestriction::Naval => R::Naval,
                        ProductionRestriction::Land => R::Land,
                        ProductionRestriction::Infantry => R::Infantry,
                        ProductionRestriction::Buildings => R::Buildings,
                        ProductionRestriction::Defenses => R::Defenses,
                        ProductionRestriction::SuperweaponBuildings => R::SuperweaponBuildings,
                        ProductionRestriction::Spies => R::Spies,
                        ProductionRestriction::StolenTech => R::StolenTech,
                    })
                    .collect();
                production_settings::apply(
                    document,
                    &restrictions,
                    scene.catalog.production_inventory.as_deref(),
                )?;
            }
            SettingsOperation::Rename { title } => map_settings::rename(document, title)?,
            SettingsOperation::Author { author } => map_settings::set_author(document, author)?,
            SettingsOperation::StartingBases { enabled } => {
                map_settings::set_starting_bases(document, *enabled)?
            }
            SettingsOperation::Lighting { key, value } => {
                document.set_ini(
                    "Lighting",
                    &enum_name(key),
                    value.value().map(|v| v.as_bytes().to_vec()),
                )?;
                lights = true;
            }
            SettingsOperation::Crate { key, value } => {
                document.set_ini(
                    "CrateRules",
                    &enum_name(key),
                    value.value().map(|v| v.as_bytes().to_vec()),
                )?;
                crates = true;
            }
            SettingsOperation::Ini {
                section,
                key,
                value,
                expected,
            } => {
                check_ini_edit(document, section, key)?;
                if let Some(expected) = expected {
                    if let IniExpected::Bytes { bytes } = expected {
                        ensure!(bytes.len() <= 480, "INI expected bytes exceed 480 bytes");
                    }
                    let mut rows = document
                        .physical_ini_entries(section)
                        .into_iter()
                        .filter(|(_, candidate, _)| candidate == key);
                    let selected = if document.base.reads_ares {
                        rows.next_back()
                    } else {
                        rows.next()
                    };
                    ensure!(
                        match (expected, selected) {
                            (IniExpected::Missing, None) => true,
                            (IniExpected::Bytes { bytes }, Some((_, _, old))) => *bytes == old,
                            _ => false,
                        },
                        "INI expected raw bytes do not match the section/key target"
                    );
                }
                document.set_ini(section, key, value.value().map(|v| v.as_bytes().to_vec()))?;
                lights |= section == "Lighting";
                crates |= section == "CrateRules";
            }
            SettingsOperation::IniEntry {
                target,
                value,
                expected,
            } => {
                ensure!(expected.len() <= 480, "INI expected bytes exceed 480 bytes");
                ensure!(
                    Some(&target.source_sha256) == ini_source.as_ref(),
                    "INI physical target belongs to a different source baseline"
                );
                let physical = match target.entry {
                    IniEntryIdentity::Line { line } => Target::IniLine(line),
                    IniEntryIdentity::Pending => {
                        Target::IniNew(target.section.clone(), target.key.clone())
                    }
                };
                let (section, key, _) = document
                    .ini_entry(&physical)
                    .context("INI physical entry does not exist in this document/candidate")?;
                ensure!(
                    section == target.section && key == target.key,
                    "INI physical target section/key does not match"
                );
                check_ini_edit(document, &section, &key)?;
                let bytes = match value {
                    IniBytePatch::Set { bytes } => Some(bytes.clone()),
                    IniBytePatch::Delete => None,
                };
                document.set_ini_entry(physical, expected, bytes)?;
                lights |= section == "Lighting";
                crates |= section == "CrateRules";
            }
        }
        results.push(json!({"operation":op,"status":"prepared"}));
    }
    if lights {
        lighting::Draft::read(document).validate()?;
    }
    if crates {
        crate_settings::Draft::read(document).validate()?;
    }
    let ini_diagnostics = ini_source.as_ref().map(|_| {
        let issues = diagnostics(document,scene);
        json!({"error_count":issues.iter().filter(|issue|issue["severity"]=="Error").count(),"issue_count":issues.len(),"query":{"kind":"mission_diagnostics"}})
    });
    for (op, result) in operations.iter().zip(&mut results) {
        if let SettingsOperation::IniEntry { target, .. } = op {
            result["effective_raw_bytes"] = json!(document.ini_value(&target.section, &target.key));
            result["effective_source"] = json!("document_logical_reader");
            result["native_effective_ambiguous"] =
                json!(ini_native_ambiguous(document, &target.section, &target.key));
            result["effective_target"] = json!(
                ini_effective_target(document, &target.section, &target.key).map(|physical| {
                    ini_target(
                        ini_source.as_ref().unwrap(),
                        &target.section,
                        &target.key,
                        &physical,
                    )
                })
            );
            result["diagnostics"] = ini_diagnostics.clone().unwrap();
            result["validation_scope"] = json!("field_constraints_and_lighting_crates");
        }
    }
    Ok(results)
}
fn existing(document: &MapDocument, kind: Kind, id: &str) -> Result<()> {
    ensure!(
        mission::ids(document, kind)
            .iter()
            .any(|old| mission::same_id(kind, old, id)),
        "Mission definition does not exist: {id}"
    );
    Ok(())
}
fn list_value(list: TriggerList) -> (&'static str, bool) {
    match list {
        TriggerList::Events => ("Events", true),
        TriggerList::Actions => ("Actions", false),
    }
}
fn edit_rows(
    document: &mut MapDocument,
    trigger: &str,
    list: TriggerList,
    edit: impl FnOnce(&MapDocument, &mut Vec<Vec<String>>, bool) -> Result<()>,
) -> Result<()> {
    existing(document, Kind::Trigger, trigger)?;
    let (section, event) = list_value(list);
    let mut rows = mission::decode_list(&document.ini_text(section, trigger), event)?;
    edit(document, &mut rows, event)?;
    ensure!(rows.len() <= 40, "Trigger supports at most 40 rows");
    mission::write_fields(
        document,
        Kind::Trigger,
        trigger,
        &[(section.into(), mission::encode_list(&rows).into_bytes())],
    )
}
fn instruction_kind(kind: InstructionKind) -> Kind {
    match kind {
        InstructionKind::TaskForce => Kind::TaskForce,
        InstructionKind::Script => Kind::Script,
    }
}
// Only changed numeric slots are written. Opaque extension fields keep their exact bytes.
fn instruction_rows(
    document: &mut MapDocument,
    kind: InstructionKind,
    id: &str,
    edit: InstructionEdit,
) -> Result<()> {
    let category = instruction_kind(kind);
    existing(document, category, id)?;
    let raw = mission::fields(document, category, id);
    let mut fields: BTreeMap<_, _> = raw
        .iter()
        .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
        .collect();
    use mission::schema::scripts::{self, Edit};
    let edit = match edit {
        InstructionEdit::Insert { index } => Edit::Insert(index.into()),
        InstructionEdit::Copy { index } => Edit::Copy(index.into()),
        InstructionEdit::Delete { index } => Edit::Remove(index.into()),
        InstructionEdit::Move { from, to } => Edit::Move(from.into(), to.into()),
    };
    scripts::edit(&mut fields, matches!(kind, InstructionKind::Script), edit)?;
    let keys: BTreeSet<_> = raw
        .iter()
        .map(|(k, _)| k)
        .chain(fields.keys())
        .filter(|k| k.parse::<usize>().is_ok())
        .collect();
    let changes = keys
        .into_iter()
        .filter_map(|key| {
            let old = raw
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_slice());
            let new = fields.get(key).map(|v| v.as_bytes());
            (old != new).then(|| (key.clone(), new.unwrap_or_default().to_vec()))
        })
        .collect::<Vec<_>>();
    mission::write_fields(document, category, id, &changes)
}
pub(super) fn mission(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[MissionOperation],
) -> Result<Vec<Json>> {
    let old_errors: BTreeSet<_> = diagnostics(document, scene)
        .into_iter()
        .filter(|d| d["severity"] == "Error")
        .map(|d| d.to_string())
        .collect();
    let mut results = Vec::new();
    for op in operations {
        let output = match op {
            MissionOperation::InlineCreate { slot, definition } => {
                mission_reuse::inline(document, scene, slot, definition)?
            }
            MissionOperation::TriggerColor { triggers, color } => {
                let color = color.as_ref().map(|c| {
                    mission::markers::MarkerColor::from_name(enum_name(c).as_bytes())
                        .expect("typed marker name")
                });
                json!({"changed":mission::markers::set_colors(document,triggers,color)?})
            }
            MissionOperation::PackageImportTemplate { .. } => {
                bail!("Template reference requires the application library resolver")
            }
            MissionOperation::PackageImport {
                package_base64,
                remaps,
            } => mission_reuse::import(document, scene, package_base64, remaps)?,
            MissionOperation::BaseAppend {
                house,
                building,
                cell,
            } => {
                ensure!(
                    scene
                        .catalog
                        .object_types
                        .get("Structures")
                        .is_some_and(|types| types.contains(building)),
                    "Unknown building type; query object_types"
                );
                json!({"index":ra2_map_document::base_nodes::append(document,house,building,*cell)?})
            }
            MissionOperation::BaseMove { house, index, cell } => {
                ra2_map_document::base_nodes::move_node(
                    document,
                    house,
                    usize::from(*index),
                    *cell,
                )?;
                json!({"index":index})
            }
            MissionOperation::BaseDelete { house, index } => {
                ra2_map_document::base_nodes::remove(document, house, usize::from(*index))?;
                json!({"deleted":index})
            }
            MissionOperation::BaseReorder { house, from, to } => {
                ra2_map_document::base_nodes::reorder(
                    document,
                    house,
                    usize::from(*from),
                    usize::from(*to),
                )?;
                json!({"index":to})
            }
            MissionOperation::BaseRebuild {
                house,
                index,
                enabled,
            } => {
                ra2_map_document::base_nodes::set_rebuild(
                    document,
                    house,
                    usize::from(*index),
                    *enabled,
                )?;
                json!({"index":index,"rebuild":enabled})
            }
            MissionOperation::BaseImport { house } => {
                json!({"imported":ra2_map_document::base_nodes::import_structures(document,house)?})
            }
            MissionOperation::InstructionRows { kind, id, edit } => {
                instruction_rows(document, *kind, id, *edit)?;
                json!({"id":id})
            }
            MissionOperation::InstructionSet {
                kind,
                id,
                index,
                instruction,
            } => {
                let category = instruction_kind(*kind);
                existing(document, category, id)?;
                let key = index.to_string();
                ensure!(
                    mission::fields(document, category, id)
                        .iter()
                        .any(|(k, _)| k == &key),
                    "Instruction does not exist; insert a row first"
                );
                let value = match (kind, instruction) {
                    (InstructionKind::TaskForce, Instruction::Force { count, type_id }) => {
                        ensure!(
                            *index < 6 && *count > 0 && *count <= 1000,
                            "Invalid task force row or count"
                        );
                        ensure!(
                            scene.mission_definitions.object_types.contains(type_id),
                            "Unknown task force type; query object_types"
                        );
                        format!("{count},{type_id}")
                    }
                    (InstructionKind::Script, Instruction::Script { opcode, parameter }) => {
                        let schema = mission::schema::scripts::opcode(*opcode)
                            .context("Unknown script opcode; query script_opcodes")?;
                        for p in schema.parameters {
                            if let Some(error) = mission::schema::parameter_error(
                                document,
                                p.kind,
                                &parameter.to_string(),
                            ) {
                                bail!("{error}");
                            }
                        }
                        if *opcode == 6 {
                            ensure!(
                                *parameter > 0
                                    && mission::fields(document, category, id)
                                        .iter()
                                        .any(|(k, _)| k == &(*parameter - 1).to_string()),
                                "Script jump target does not exist"
                            );
                        }
                        format!("{opcode},{parameter}")
                    }
                    _ => bail!("Instruction kind does not match its list"),
                };
                mission::write_fields(document, category, id, &[(key, value.into_bytes())])?;
                json!({"id":id,"index":index})
            }
            MissionOperation::Create {
                kind,
                id,
                owner,
                cell,
            } => {
                mission::create(document, mission_kind(*kind), id, owner, *cell)?;
                json!({"id":id})
            }
            MissionOperation::Patch { kind, id, fields } => {
                let kind = mission_kind(*kind);
                existing(document, kind, id)?;
                let mut keys = BTreeSet::new();
                for field in fields {
                    ensure!(keys.insert(&field.key), "Repeated mission field");
                    ensure!(
                        kind.section_definition()
                            || mission::fields(document, kind, id)
                                .iter()
                                .any(|(key, _)| key == &field.key),
                        "Field does not belong to this mission definition"
                    );
                    if kind == Kind::Basic && field.key == "Name" {
                        ra2_map_document::new_map::validate_title(
                            field.value.value().unwrap_or(""),
                        )?;
                    }
                    if kind == Kind::Basic && field.key == "Author" {
                        ra2_map_document::new_map::validate_author(
                            field.value.value().unwrap_or(""),
                        )?;
                    }
                }
                mission::write_fields(
                    document,
                    kind,
                    id,
                    &fields
                        .iter()
                        .map(|f| {
                            (
                                f.key.clone(),
                                f.value.value().unwrap_or("").as_bytes().to_vec(),
                            )
                        })
                        .collect::<Vec<_>>(),
                )?;
                json!({"id":id})
            }
            MissionOperation::Delete { kind, id, .. } => {
                mission::delete(document, mission_kind(*kind), id)?;
                json!({"deleted":id})
            }
            MissionOperation::Rename { kind, id, new_id } => {
                mission::graph::rename(document, mission_kind(*kind), id, new_id)?;
                json!({"id":new_id})
            }
            MissionOperation::Copy {
                kind,
                id,
                new_id,
                dependencies,
            } => {
                let copies =
                    mission::graph::copy(document, mission_kind(*kind), id, new_id, *dependencies)?;
                json!({"copies":copies.into_iter().map(|(kind,old,new)|json!({"category":kind_name(kind),"source":old,"id":new})).collect::<Vec<_>>()})
            }
            MissionOperation::TriggerTemplate { template } => {
                use mission::authoring::Template as T;
                let template = match template {
                    TriggerTemplate::Empty => T::Empty,
                    TriggerTemplate::TimedVictory => T::TimedVictory,
                    TriggerTemplate::Reinforcement => T::Reinforcement,
                    TriggerTemplate::EnterCell => T::EnterCell,
                    TriggerTemplate::Destroyed => T::Destroyed,
                    TriggerTemplate::LocalVariable => T::LocalVariable,
                };
                json!({"id":mission::authoring::create(document,template)?})
            }
            MissionOperation::TriggerBatch {
                triggers,
                owner,
                enabled,
                difficulties,
                group,
            } => {
                mission::authoring::batch_edit(
                    document,
                    triggers,
                    &mission::authoring::BatchEdit {
                        owner: owner.clone(),
                        enabled: *enabled,
                        difficulties: *difficulties,
                        group: group.clone(),
                    },
                )?;
                json!({"triggers":triggers})
            }
            MissionOperation::TriggerDuplicate {
                id,
                dependencies,
                difficulty,
            } => {
                let id = if let Some(difficulty) = difficulty {
                    mission::authoring::duplicate_variant(
                        document,
                        id,
                        match difficulty {
                            Difficulty::Easy => 0,
                            Difficulty::Normal => 1,
                            Difficulty::Hard => 2,
                        },
                        *dependencies,
                    )?
                } else {
                    mission::authoring::duplicate_with_dependencies(document, id, *dependencies)?
                };
                json!({"id":id})
            }
            MissionOperation::TriggerDelete { id } => {
                mission::authoring::delete(document, id)?;
                json!({"deleted":id})
            }
            MissionOperation::Bind {
                tag,
                cell,
                object_ref,
                replace,
            } => {
                mission::authoring::bind(document, tag, *cell, *object_ref, *replace)?;
                json!({"tag":tag,"cell":cell})
            }
            MissionOperation::RowInsert {
                trigger,
                list,
                index,
                opcode,
            } => {
                edit_rows(document, trigger, *list, |_, rows, event| {
                    let index = usize::from(*index);
                    ensure!(index <= rows.len(), "Row index exceeds list length");
                    rows.insert(
                        index,
                        mission::schema::row(event, *opcode)
                            .context("Unknown opcode; query mission_opcodes")?,
                    );
                    Ok(())
                })?;
                json!({"trigger":trigger,"row":index})
            }
            MissionOperation::RowDelete {
                trigger,
                list,
                index,
            } => {
                edit_rows(document, trigger, *list, |_, rows, _| {
                    let index = usize::from(*index);
                    ensure!(index < rows.len(), "Row no longer exists");
                    rows.remove(index);
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::RowMove {
                trigger,
                list,
                from,
                to,
            } => {
                edit_rows(document, trigger, *list, |_, rows, _| {
                    let (from, to) = (usize::from(*from), usize::from(*to));
                    ensure!(from < rows.len() && to < rows.len(), "Row no longer exists");
                    let row = rows.remove(from);
                    rows.insert(to, row);
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::RowParameter {
                trigger,
                list,
                row,
                index,
                value,
            } => {
                edit_rows(document, trigger, *list, |doc, rows, event| {
                    let row = rows
                        .get_mut(usize::from(*row))
                        .context("Row no longer exists")?;
                    let opcode = mission::schema::opcode(event, row[0].parse()?)
                        .context("Unknown opcode remains opaque; use a supported row")?;
                    let parameter = opcode
                        .parameters
                        .iter()
                        .find(|p| p.index == usize::from(*index))
                        .context("Index is not an editable opcode parameter")?;
                    if let Some(error) =
                        mission::schema::parameter_error(doc, parameter.kind, value)
                    {
                        bail!("{error}");
                    }
                    ensure!(
                        !value.contains([',', ';', '\n', '\r']),
                        "Parameter contains a CSV delimiter or newline"
                    );
                    row[usize::from(*index)] = value.clone();
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::Reinforcement {
                name,
                owner,
                seconds,
                team,
                waypoint,
                members,
                script,
            } => {
                for member in members {
                    ensure!(
                        scene
                            .mission_definitions
                            .object_types
                            .contains(&member.type_id),
                        "Unknown reinforcement type {}; query real assets first",
                        member.type_id
                    );
                }
                json!({"id":mission::authoring::create_reinforcement(document,&mission::authoring::ReinforcementSpec {name:name.clone(),owner:owner.clone(),seconds:*seconds,team:team.clone(),waypoint:*waypoint,members:members.iter().map(|m|(m.count,m.type_id.clone())).collect(),script:script.clone()})?})
            }
        };
        // A package can be 4 MiB. Receipts carry its result, never another copy of its payload.
        let operation = if let MissionOperation::PackageImport {
            package_base64,
            remaps,
        } = op
        {
            json!({"op":"package_import","base64_length":package_base64.len(),"remap_count":remaps.len()})
        } else {
            serde_json::to_value(op)?
        };
        results.push(json!({"operation":operation,"result":output}));
    }
    let errors: Vec<_> = diagnostics(document, scene)
        .into_iter()
        .filter(|d| d["severity"] == "Error" && !old_errors.contains(&d.to_string()))
        .collect();
    ensure!(
        errors.is_empty(),
        "Mission validation failed: {}",
        serde_json::to_string(&errors)?
    );
    Ok(results)
}
