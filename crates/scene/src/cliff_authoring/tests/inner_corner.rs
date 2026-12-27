use super::*;

const CENTER: Cell = [53, 53];
const DIRECTIONS: [[i32; 2]; 4] = [[1, 1], [-1, 1], [1, -1], [-1, -1]];

fn notched_plateau(doc: &mut MapDocument, scene: &MapScene, outward: [i32; 2]) {
    let mut plateau = cliff_tools::rectangle([36, 36], [70, 70]);
    plateau.retain(|at| (0..2).any(|i| (i32::from(at[i]) - i32::from(CENTER[i])) * outward[i] < 0));
    cliff_tools::plan(doc, scene, plateau, 4)
        .unwrap()
        .apply(doc)
        .unwrap();
    doc.commit("notched plateau");
}

#[test]
fn inner_corners_have_a_continuous_diagonal_and_widen_after_reload() {
    let (doc, scene) = setup();
    for [ox, oy] in DIRECTIONS {
        let mut copy = doc.fork();
        notched_plateau(&mut copy, &scene, [ox, oy]);
        let before = copy.snapshot().bytes().unwrap();
        let plan = ramp(&copy, &scene, CENTER, CENTER, 4).unwrap();
        plan.apply(&mut copy).unwrap();
        complete(&copy, &scene, &plan);
        copy.commit("inner corner");
        let bytes = copy.snapshot().bytes().unwrap();
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "inner.map".into(),
            "test".into(),
            bytes.clone(),
        )
        .unwrap();
        let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
        complete(&reopened, &scene, &plan);
        let top = offset(CENTER, -ox, -oy).unwrap();
        let body = ramp_join::slope_cells(&reopened, &scene, [top], 4).unwrap();
        assert_eq!(body.len(), 16);
        for x in 0..4 {
            for y in 0..4 {
                let at = offset(top, x * ox, y * oy).unwrap();
                assert!(body.contains(&at));
                let v = value(&reopened, &scene, at);
                let id = scene.palette.raw_ids[&v.tile];
                let slope = scene.palette.templates[&(id, 0)].cells[0].unwrap().slope;
                let heights = crate::flatten_tools::RAMPS[slope as usize].map(|h| h + v.level);
                let expected = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(dx, dy)| {
                    let i = x + if ox > 0 { dx } else { 1 - dx };
                    let j = y + if oy > 0 { dy } else { 1 - dy };
                    8 - i.min(j) as u8
                });
                assert_eq!(heights, expected, "at {at:?} on corner {ox},{oy}");
            }
        }
        let end = offset(CENTER, 2 * ox, 4 * oy).unwrap();
        let base = infer_base(&reopened, &scene, CENTER);
        assert_eq!(base, 4);
        let wider = ramp(&reopened, &scene, CENTER, end, base).unwrap();
        assert!(body.iter().all(|at| wider.edits[at] == plan.edits[at]));
        copy.undo();
        assert_eq!(copy.snapshot().bytes().unwrap(), before);
        let direct = ramp(&copy, &scene, CENTER, end, 4).unwrap();
        assert_eq!(wider.edits, direct.edits);
        copy.redo();
        assert_eq!(copy.snapshot().bytes().unwrap(), bytes);
        wider.apply(&mut copy).unwrap();
        complete(&copy, &scene, &wider);
        assert_eq!(
            ramp_join::slope_cells(&copy, &scene, [top], 4)
                .unwrap()
                .len(),
            40
        );
    }
}

#[test]
fn inner_corners_reject_blocked_arms_without_changing_the_map() {
    let (mut doc, scene) = setup();
    notched_plateau(&mut doc, &scene, [1, 1]);
    let end = offset(CENTER, 4, 4).unwrap();
    for at in [offset(CENTER, 5, 0).unwrap(), offset(CENTER, 0, 5).unwrap()] {
        doc.set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
            .unwrap();
        doc.commit("blocked arm");
        let before = doc.snapshot().bytes().unwrap();
        assert!(ramp(&doc, &scene, CENTER, end, 4).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.undo();
    }
}
