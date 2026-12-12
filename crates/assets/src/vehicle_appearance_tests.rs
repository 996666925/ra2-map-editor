use crate::{catalog::Catalog, test_support::Fixture};

#[test]
fn vehicle_bindings_keep_rules_image_and_distinct_art_for_shared_model() {
    let fixture = Fixture::new();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[VehicleTypes]\n0=SMALL\n1=LARGE\n2=MISSING\n[SMALL]\nImage=SMALLART\nVoxel=yes\n[LARGE]\nImage=LARGEART\nVoxel=yes\nNoShadow=yes\n[MISSING]\nVoxel=yes\n").unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[SMALLART]\nVoxel=yes\nModel=shared.glb\nModelSize=256\n[LARGEART]\nVoxel=yes\nModel=shared.glb\nModelSize=512\n").unwrap();
    std::fs::write(
        fixture.0.join("shared.glb"),
        vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., &[]),
    )
    .unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let small = catalog.vehicle_appearance("small").unwrap();
    let large = catalog.vehicle_appearance("LARGE").unwrap();
    assert_eq!(small.image, "SMALLART");
    assert_eq!(small.art_section, "SMALLART");
    assert_eq!(large.art_section, "LARGEART");
    assert_eq!(small.model_file, large.model_file);
    assert_eq!((small.model_size, large.model_size), (256, 512));
    assert!(!small.no_shadow);
    assert!(large.no_shadow);
    assert!(catalog.vehicle_appearance("MISSING").is_none());
}
