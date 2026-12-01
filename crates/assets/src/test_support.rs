use super::assets::*;
use std::path::PathBuf;

pub struct Fixture(pub PathBuf);

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Fixture {
    pub fn new() -> Self {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yr-editor-资源-{}-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        let mut iso = vec![0u8; 768];
        iso[..6].copy_from_slice(&[1, 2, 3, 3, 5, 7]);
        let mut unit = vec![0u8; 768];
        unit[3..6].copy_from_slice(&[15, 20, 25]);
        std::fs::write(path.join("isotem.pal"), &iso).unwrap();
        std::fs::write(path.join("unittem.pal"), &unit).unwrap();
        std::fs::write(path.join("temperat.pal"), &iso).unwrap();
        std::fs::write(
            path.join("temperatmd.ini"),
            b"[General]\nClearTile=0\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\n",
        )
        .unwrap();

        // A sparse-free 1x1 TMP template, with a 4x2 diamond (four pixels
        // in the first row, no coverage in the second), no extra/depth plane.
        let mut tmp = Vec::new();
        for value in [1u32, 1, 4, 2, 20] {
            tmp.extend(value.to_le_bytes());
        }
        tmp.resize(20 + 52, 0);
        tmp.extend([0, 1, 1, 0]);
        std::fs::write(path.join("clear01.tem"), tmp).unwrap();

        // One cropped 2x1 SHP frame at (1,2) in a declared 4x4 canvas.
        let mut shp = Vec::new();
        for value in [0u16, 4, 4, 1, 1, 2, 2, 1] {
            shp.extend(value.to_le_bytes());
        }
        shp.resize(28, 0);
        shp.extend(32u32.to_le_bytes());
        shp.extend([1, 0]);
        std::fs::write(path.join("gi.shp"), shp).unwrap();
        Self(path)
    }

    /// Empty native archives let synthetic resources use the normal mod loader.
    pub fn with_startup_archives() -> Self {
        let fixture = Self::new();
        for name in [
            "ra2md.mix",
            "ra2.mix",
            "cachemd.mix",
            "cache.mix",
            "localmd.mix",
            "local.mix",
            "conqmd.mix",
            "conquer.mix",
            "cameomd.mix",
            "cameo.mix",
        ] {
            std::fs::write(fixture.0.join(name), [0u8; 10]).unwrap();
        }
        fixture
    }

    pub fn install(&self) -> Install {
        Install::from_probe_root(&self.0).unwrap()
    }

    /// Distinct body/turret/building/unit pixels for shared-depth regressions.
    pub fn with_shp_turret() -> Self {
        let fixture = Self::new();
        let mut palette = vec![0; 768];
        palette[3..15].copy_from_slice(&[15, 20, 25, 0, 0, 50, 50, 0, 0, 0, 50, 0]);
        std::fs::write(fixture.0.join("unittem.pal"), palette).unwrap();
        for (name, count, color) in [
            ("body.shp", 2, 1),
            ("guntur.shp", 64, 3),
            ("block.shp", 2, 2),
            ("tank.shp", 2, 4),
        ] {
            let path = fixture.0.join(name);
            write_shp(&path, count);
            let mut bytes = std::fs::read(&path).unwrap();
            for (index, pixels) in bytes[8 + usize::from(count) * 24..]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .enumerate()
            {
                let values = if index < usize::from(count) / 2 {
                    if color == 1 { [1, 1] } else { [color, 0] }
                } else {
                    [0, 0]
                };
                *pixels = values;
            }
            std::fs::write(path, bytes).unwrap();
        }
        std::fs::write(
            fixture.0.join("rulesmd.ini"),
            b"[BuildingTypes]\n0=GUN\n1=BLOCK\n[VehicleTypes]\n0=TANK\n\
              [Animations]\n0=GUNTUR\n\
              [GUN]\nImage=BODY\nStrength=100\nTurret=yes\nTurretAnim=GUNTUR\n\
              TurretAnimYSort=512\nTurretAnimZAdjust=-30\n\
              [BLOCK]\nStrength=100\n[TANK]\nStrength=100\n",
        )
        .unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            b"[BODY]\nFoundation=1x1\nNormalZAdjust=60\n\
              [BLOCK]\nFoundation=1x1\n\
              [TANK]\nFacings=1\nWalkFrames=0\nStandingFrames=1\nYDrawOffset=-15\n\
              [GUNTUR]\nLoopEnd=32\n",
        )
        .unwrap();
        fixture
    }

    /// Native span tables for an asymmetric building voxel gun.
    pub fn with_voxel_turret() -> Self {
        let fixture = Self::with_shp_turret();
        let path = fixture.0.join("rulesmd.ini");
        let rules = std::fs::read_to_string(&path)
            .unwrap()
            .replace("TurretAnim=GUNTUR", "TurretAnim=SAM\nTurretAnimIsVoxel=yes");
        std::fs::write(path, rules).unwrap();
        let mut bytes = b"Voxel Animation\0".to_vec();
        for value in [1u32, 1, 1, 26] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 770]);
        bytes.extend([0; 28]);
        for value in [0u32, 5, 4, 9] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0, 1, 1, 0, 1, 0, 1, 1, 0, 1]);
        for value in [0u32, 8, 16] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(1.0f32.to_le_bytes());
        for value in [1.0f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [0.0f32, 0., 0., 12., 4., 8.] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([2, 1, 1, 4]);
        std::fs::write(fixture.0.join("sam.vxl"), bytes).unwrap();
        fixture
    }

    /// A voxel vehicle whose water model uses different palette indices.
    pub fn with_water_vehicle() -> Self {
        let fixture = Self::with_voxel_turret();
        let mut water = std::fs::read(fixture.0.join("sam.vxl")).unwrap();
        water[848] = 3;
        water[853] = 3;
        std::fs::write(fixture.0.join("water.vxl"), water).unwrap();
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[VehicleTypes]\n0=ROBO\n1=WATER\n[ROBO]\nImage=SAM\nStrength=100\n[WATER]\nStrength=100\n[OverlayTypes]\n0=DECK\n[DECK]\nLand=Road\nNoUseTileLandType=yes\n").unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[ROBO]\nUseBuffer=yes\n[SAM]\nVoxel=yes\nUseBuffer=no\n[WATER]\nVoxel=yes\nImage=ABSENT\nUseBuffer=no\n").unwrap();
        let path = fixture.0.join("temperatmd.ini");
        let theater = std::fs::read_to_string(&path)
            .unwrap()
            .replace("TilesInSet=1", "TilesInSet=2");
        std::fs::write(path, theater).unwrap();
        let mut tile = std::fs::read(fixture.0.join("clear01.tem")).unwrap();
        tile[20 + 41] = 9;
        std::fs::write(fixture.0.join("clear02.tem"), tile).unwrap();
        fixture
    }

    /// Small TMP images with stock CliffSet topology for authoring regressions.
    pub fn with_cliffs() -> Self {
        let fixture = Self::new();
        std::fs::write(fixture.0.join("temperatmd.ini"),b"[General]\nClearTile=0\nCliffSet=1\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\nMorphable=yes\n[TileSet0001]\nSetName=Cliff Set\nFileName=cliff\nTilesInSet=40\n").unwrap();
        for piece in 1..=40 {
            let (width, cells): (u32, Vec<Option<u8>>) = match piece {
                1 | 3 | 4 => (2, vec![Some(4), None, Some(0), Some(4), None, Some(0)]),
                2 | 8 => (1, vec![Some(4), Some(0)]),
                5..=7 => (2, vec![Some(4), Some(4), Some(0), Some(0)]),
                9..=11 => (2, vec![Some(4), Some(0), Some(0), None]),
                12..=14 => (1, vec![Some(0)]),
                15..=17 => (2, vec![Some(4), Some(0), Some(4), Some(0)]),
                18 | 22 => (2, vec![Some(4), Some(0)]),
                19..=21 => (3, vec![Some(4), Some(0), None, None, Some(4), Some(0)]),
                23..=25 => (2, vec![Some(4), Some(4)]),
                27 | 31 => (2, vec![Some(4), Some(4), Some(4), None]),
                28 | 32 => (2, vec![None, Some(4), Some(4), Some(4)]),
                35..=37 => (1, vec![Some(4), Some(4)]),
                _ => (1, vec![Some(4)]),
            };
            let mut bytes = Vec::new();
            for n in [width, cells.len() as u32 / width, 4, 2] {
                bytes.extend(n.to_le_bytes());
            }
            bytes.resize(16 + cells.len() * 4, 0);
            for (sub, cell) in cells.iter().enumerate() {
                let Some(height) = cell else {
                    continue;
                };
                let offset = bytes.len();
                bytes[16 + sub * 4..20 + sub * 4].copy_from_slice(&(offset as u32).to_le_bytes());
                bytes.resize(offset + 52, 0);
                bytes[offset + 40] = *height;
                bytes.extend([0, 1, 1, 0]);
            }
            std::fs::write(fixture.0.join(format!("cliff{piece:02}.tem")), bytes).unwrap();
        }
        fixture
    }

    /// Shore/road geometry and water cliff counterparts with tiny test images.
    pub fn with_joining() -> Self {
        let f = Self::with_authoring();
        let ini=std::fs::read_to_string(f.0.join("temperatmd.ini")).unwrap().replace("RampBase=5", "RampBase=10").replace("[TileSet0005]", "[TileSet0010]").replace("ClearTile=0", "ClearTile=0\nWaterSet=5\nShorePieces=6\nPavedRoads=7\nPavedRoadEnds=8\nWaterCliffs=9");
        std::fs::write(f.0.join("temperatmd.ini"),format!("{ini}\n[TileSet0005]\nFileName=water\nTilesInSet=14\n[TileSet0006]\nFileName=shore\nTilesInSet=40\n[TileSet0007]\nFileName=road\nTilesInSet=15\n[TileSet0008]\nFileName=end\nTilesInSet=4\n[TileSet0009]\nFileName=wcliff\nTilesInSet=22\n")).unwrap();
        for n in 1..=14 {
            write_surface(
                &f.0.join(format!("water{n:02}.tem")),
                if n <= 8 { 2 } else { 1 },
                &vec![9; if n <= 8 { 4 } else { 1 }],
            );
        }
        for n in 0..40 {
            let (w, pattern): (u32, Vec<u8>) = match n {
                0..=2 => (2, vec![14, 14, 10, 10]),
                3 => (1, vec![14, 10]),
                4 => (2, vec![14, 14, 10, 14, 10, 10]),
                5 => (2, vec![14, 14, 14, 10, 10, 10]),
                6..=7 => (2, vec![14, 10, 10, 10]),
                8..=10 => (2, vec![14, 10, 14, 10]),
                11 => (2, vec![14, 10]),
                12 => (3, vec![14, 14, 10, 14, 10, 10]),
                13 => (3, vec![14, 10, 10, 14, 14, 10]),
                14..=15 => (2, vec![10, 10, 14, 10]),
                16..=18 => (2, vec![10, 10, 14, 14]),
                19 => (1, vec![10, 14]),
                20 => (2, vec![10, 10, 10, 14, 14, 14]),
                21 => (2, vec![10, 10, 14, 10, 14, 14]),
                22..=23 => (2, vec![10, 10, 10, 14]),
                24..=26 => (2, vec![10, 14, 10, 14]),
                27 => (2, vec![10, 14]),
                28 => (3, vec![10, 14, 14, 10, 10, 14]),
                29 => (3, vec![10, 10, 14, 10, 14, 14]),
                30..=31 => (2, vec![10, 14, 10, 10]),
                32..=33 => (2, vec![14, 14, 14, 10]),
                34..=35 => (2, vec![14, 10, 14, 14]),
                36..=37 => (2, vec![10, 14, 14, 14]),
                _ => (2, vec![14, 14, 10, 14]),
            };
            write_surface(&f.0.join(format!("shore{:02}.tem", n + 1)), w, &pattern);
        }
        for n in 0..15 {
            let (w, h) = match n {
                0 => (1, 3),
                1 => (3, 1),
                9..=11 => (4, 3),
                12..=14 => (3, 4),
                _ => (3, 3),
            };
            write_surface(
                &f.0.join(format!("road{:02}.tem", n + 1)),
                w,
                &vec![11; (w * h) as usize],
            );
        }
        for n in 0..4 {
            write_surface(
                &f.0.join(format!("end{:02}.tem", n + 1)),
                if n % 2 == 0 { 1 } else { 3 },
                &[14; 3],
            );
        }
        // Deliberately omit the General key, as with the stock snow theater.
        let ini_path = f.0.join("temperatmd.ini");
        let ini = std::fs::read_to_string(&ini_path).unwrap();
        std::fs::write(
            ini_path,
            format!(
                "{ini}\n[TileSet0011]\nSetName=Paved Road Slopes\nFileName=prslpe\nTilesInSet=4\n"
            ),
        )
        .unwrap();
        for slope in 1..=4 {
            let path = f.0.join(format!("prslpe{slope:02}.tem"));
            write_surface(&path, if slope % 2 == 1 { 1 } else { 3 }, &[11; 3]);
            let mut bytes = std::fs::read(&path).unwrap();
            for sub in 0..3 {
                let offset =
                    u32::from_le_bytes(bytes[16 + sub * 4..20 + sub * 4].try_into().unwrap())
                        as usize;
                bytes[offset + 42] = slope;
            }
            std::fs::write(path, bytes).unwrap();
        }
        for n in 1..=22 {
            std::fs::copy(
                f.0.join(format!("cliff{n:02}.tem")),
                f.0.join(format!("wcliff{n:02}.tem")),
            )
            .unwrap();
        }
        f
    }

    /// Stock straight ramp ends and bridgehead geometry with tiny test images.
    pub fn with_authoring() -> Self {
        let f = Self::with_cliffs();
        std::fs::write(f.0.join("temperatmd.ini"),b"[General]\nClearTile=0\nCliffSet=1\nCliffRamps=2\nSlopeSetPieces=2\nBridgeSet=3\nWoodBridgeSet=4\nBridgeTopLeft1=1\nBridgeTopLeft2=2\nBridgeBottomRight1=3\nBridgeBottomRight2=3\nBridgeTopRight1=4\nBridgeTopRight2=5\nBridgeBottomLeft1=6\nBridgeBottomLeft2=6\nBridgeMiddle1=7\nBridgeMiddle2=12\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\nMorphable=yes\n[TileSet0001]\nSetName=Cliff Set\nFileName=cliff\nTilesInSet=40\n[TileSet0002]\nSetName=Cliff Ramps\nFileName=ramp\nTilesInSet=10\n[TileSet0003]\nSetName=Bridge\nFileName=bridge\nTilesInSet=16\n[TileSet0004]\nSetName=Wood Bridge\nFileName=wood\nTilesInSet=16\n").unwrap();
        let ini = std::fs::read_to_string(f.0.join("temperatmd.ini"))
            .unwrap()
            .replace("ClearTile=0", "ClearTile=0\nRampBase=5");
        std::fs::write(
            f.0.join("temperatmd.ini"),
            format!("{ini}\n[TileSet0005]\nSetName=Slopes\nFileName=slope\nTilesInSet=20\n"),
        )
        .unwrap();
        for slope in 1..=20 {
            write_tmp(
                &f.0.join(format!("slope{slope:02}.tem")),
                1,
                &[Some((0, slope))],
            );
        }
        type RampCells<'a> = (u32, &'a [Option<(u8, u8)>]);
        let ramps: &[RampCells<'_>] = &[
            (
                3,
                &[
                    None,
                    Some((3, 11)),
                    Some((3, 4)),
                    Some((4, 0)),
                    Some((3, 3)),
                    Some((2, 4)),
                    Some((0, 0)),
                    Some((0, 1)),
                    Some((1, 4)),
                    None,
                    Some((0, 8)),
                    Some((0, 4)),
                ],
            ),
            (
                3,
                &[
                    Some((3, 4)),
                    Some((3, 12)),
                    None,
                    Some((2, 4)),
                    Some((3, 1)),
                    Some((4, 0)),
                    Some((1, 4)),
                    Some((0, 3)),
                    Some((0, 0)),
                    Some((0, 4)),
                    Some((0, 7)),
                    None,
                ],
            ),
            (
                4,
                &[
                    Some((3, 3)),
                    Some((2, 3)),
                    Some((1, 3)),
                    Some((0, 3)),
                    Some((3, 10)),
                    Some((3, 2)),
                    Some((0, 4)),
                    Some((0, 7)),
                    None,
                    Some((4, 0)),
                    Some((0, 0)),
                    None,
                ],
            ),
            (
                4,
                &[
                    None,
                    Some((4, 0)),
                    Some((0, 0)),
                    None,
                    Some((3, 11)),
                    Some((3, 4)),
                    Some((0, 2)),
                    Some((0, 6)),
                    Some((3, 3)),
                    Some((2, 3)),
                    Some((1, 3)),
                    Some((0, 3)),
                ],
            ),
            (
                3,
                &[
                    None,
                    Some((0, 5)),
                    Some((0, 2)),
                    Some((0, 0)),
                    Some((0, 0)),
                    Some((1, 2)),
                    Some((4, 0)),
                    Some((3, 3)),
                    Some((2, 2)),
                    None,
                    Some((3, 10)),
                    Some((3, 2)),
                ],
            ),
            (
                3,
                &[
                    Some((0, 2)),
                    Some((0, 0)),
                    None,
                    Some((1, 2)),
                    Some((0, 3)),
                    Some((0, 0)),
                    Some((2, 2)),
                    None,
                    None,
                    Some((3, 2)),
                    None,
                    None,
                ],
            ),
            (2, &[Some((3, 1)), Some((4, 0)), Some((3, 9)), None]),
            (
                4,
                &[
                    None,
                    Some((0, 0)),
                    Some((4, 0)),
                    None,
                    Some((0, 5)),
                    Some((0, 0)),
                    Some((3, 4)),
                    Some((3, 12)),
                    Some((0, 1)),
                    Some((1, 1)),
                    Some((2, 1)),
                    Some((3, 1)),
                ],
            ),
            (
                4,
                &[
                    Some((0, 1)),
                    Some((1, 1)),
                    Some((2, 1)),
                    Some((3, 1)),
                    Some((0, 8)),
                    Some((0, 0)),
                    None,
                    None,
                    None,
                    Some((0, 0)),
                    None,
                    None,
                ],
            ),
            (2, &[Some((3, 2)), Some((3, 9)), Some((4, 0)), None]),
        ];
        for (i, (w, cells)) in ramps.iter().enumerate() {
            write_tmp(&f.0.join(format!("ramp{:02}.tem", i + 1)), *w, cells);
        }
        for prefix in ["bridge", "wood"] {
            for i in 0..16 {
                let (w, heights): (u32, Vec<u8>) = match i {
                    0 | 1 => (3, vec![4, 0, 0, 4, 4, 0, 4, 4, 0, 4, 4, 0, 4, 0, 0]),
                    2 => (2, vec![0, 4, 4, 4, 4, 4, 4, 4, 0, 4]),
                    3 | 4 => (5, vec![4, 4, 4, 4, 4, 0, 4, 4, 4, 0, 0, 0, 0, 0, 0]),
                    5 => (5, vec![0, 4, 4, 4, 0, 4, 4, 4, 4, 4]),
                    6..=10 => (2, vec![0, 0, 4, 0, 4, 0, 4, 0, 0, 0]),
                    _ => (5, vec![0, 4, 4, 4, 0, 0, 0, 0, 0, 0]),
                };
                let path = f.0.join(format!("{prefix}{:02}.tem", i + 1));
                write_tmp(
                    &path,
                    w,
                    &heights.iter().map(|&h| Some((h, 0))).collect::<Vec<_>>(),
                );
                if prefix == "wood" && i < 6 {
                    // Authored wood rims are identified by the damaged-data
                    // flag and the raised road strip in the pristine TMP.
                    let mut bytes = std::fs::read(&path).unwrap();
                    for (sub, height) in heights.into_iter().enumerate() {
                        let entry = 16 + sub * 4;
                        let offset = u32::from_le_bytes(bytes[entry..entry + 4].try_into().unwrap())
                            as usize;
                        bytes[offset + 36] |= 4;
                        if height == 4 {
                            bytes[offset + 41] = 11;
                        }
                    }
                    std::fs::write(path, bytes).unwrap();
                }
            }
        }
        let mut rules = String::from("[OverlayTypes]\n");
        for id in 0..255 {
            let name = match id {
                24 => "BRIDGE1".into(),
                25 => "BRIDGE2".into(),
                237 => "BRIDGEB1".into(),
                238 => "BRIDGEB2".into(),
                74..=101 => format!("LOBRDG{:02}", id - 73),
                205..=232 => format!("LOBRDB{:02}", id - 204),
                _ => format!("OV{id}"),
            };
            rules.push_str(&format!("{id}={name}\n"));
            if matches!(id,24|25|237|238|74..=101|205..=232) {
                write_shp(
                    &f.0.join(format!("{name}.tem")),
                    if matches!(id, 24 | 25 | 237 | 238) {
                        18
                    } else {
                        6
                    },
                );
            }
        }
        std::fs::write(f.0.join("rulesmd.ini"), rules).unwrap();
        f
    }
}

fn write_tmp(path: &std::path::Path, width: u32, cells: &[Option<(u8, u8)>]) {
    let mut bytes = Vec::new();
    for n in [width, cells.len() as u32 / width, 4, 2] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.resize(16 + cells.len() * 4, 0);
    for (sub, c) in cells.iter().enumerate() {
        if let Some((height, slope)) = c {
            let offset = bytes.len();
            bytes[16 + sub * 4..20 + sub * 4].copy_from_slice(&(offset as u32).to_le_bytes());
            bytes.resize(offset + 52, 0);
            bytes[offset + 40] = *height;
            bytes[offset + 42] = *slope;
            bytes.extend([0, 1, 1, 0]);
        }
    }
    std::fs::write(path, bytes).unwrap();
}
fn write_surface(path: &std::path::Path, width: u32, terrain: &[u8]) {
    write_tmp(path, width, &vec![Some((0, 0)); terrain.len()]);
    let mut b = std::fs::read(path).unwrap();
    for (sub, &terrain) in terrain.iter().enumerate() {
        let offset = u32::from_le_bytes(b[16 + sub * 4..20 + sub * 4].try_into().unwrap()) as usize;
        b[offset + 41] = terrain;
    }
    std::fs::write(path, b).unwrap();
}
pub(crate) fn write_shp(path: &std::path::Path, count: u16) {
    let mut bytes = Vec::new();
    for n in [0u16, 4, 4, count] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.resize(8 + usize::from(count) * 24, 0);
    for frame in 0..usize::from(count) {
        let start = 8 + frame * 24;
        for (n, v) in [1u16, 2, 2, 1].into_iter().enumerate() {
            bytes[start + n * 2..start + n * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        let offset = bytes.len() as u32;
        bytes[start + 20..start + 24].copy_from_slice(&offset.to_le_bytes());
        bytes.extend([1, 1]);
    }
    std::fs::write(path, bytes).unwrap();
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
