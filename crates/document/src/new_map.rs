//! Authored blank maps: full Size diamond, clear TMP, empty overlays and starts.
use crate::raw_ini::{lcw_encode, pack_lines};
use anyhow::{Context, Result, ensure};
use vera20k_core::util::lzo;

pub const MIN_MAP_DIMENSION: u16 = 20;
/// Maximum Size span supported by VERA20k's extended cell grid.
pub const MAX_MAP_SPAN: u16 = vera20k_core::map::cell_index::MAX_CELL_SIDE;
pub const MAX_MAP_DIMENSION: u16 = MAX_MAP_SPAN - MIN_MAP_DIMENSION;
pub const MAX_PLAYERS: u8 = vera20k_core::skirmish_launch::SKIRMISH_MAX_SLOT_COUNT as u8;
pub const THEATERS: [(&str, &str); 6] = [
    ("TEMPERATE", "温带"),
    ("SNOW", "雪地"),
    ("URBAN", "城市"),
    ("NEWURBAN", "新城市"),
    ("DESERT", "沙漠"),
    ("LUNAR", "月球"),
];

pub fn validate_title(title: &str) -> Result<()> {
    let title = title.trim();
    ensure!(
        !title.is_empty() && title.len() <= 120,
        "地图名称不能为空，最多 120 字节"
    );
    ensure!(
        !title.chars().any(|c| c.is_control() || c == ';'),
        "地图名称不能包含控制字符或分号"
    );
    Ok(())
}

pub fn validate_author(author: &str) -> Result<()> {
    ensure!(author.trim().len() < 128, "作者署名最多 127 字节");
    ensure!(
        !author.chars().any(|c| c.is_control() || c == ';'),
        "作者署名不能包含控制字符或分号"
    );
    Ok(())
}

#[derive(Clone, Debug)]
pub struct NewMapOptions {
    pub title: String,
    pub author: String,
    pub theater: String,
    pub width: u16,
    pub height: u16,
    pub level: u8,
    pub players: u8,
}
impl Default for NewMapOptions {
    fn default() -> Self {
        Self {
            title: "New Map".into(),
            author: String::new(),
            theater: "TEMPERATE".into(),
            width: 80,
            height: 80,
            level: 0,
            players: 2,
        }
    }
}
impl NewMapOptions {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            THEATERS.iter().any(|(id, _)| *id == self.theater),
            "未知地图环境"
        );
        validate_title(&self.title)?;
        validate_author(&self.author)?;
        ensure!(
            (MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION).contains(&self.width)
                && (MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION).contains(&self.height),
            "地图宽度和高度须在 {MIN_MAP_DIMENSION}～{MAX_MAP_DIMENSION} 之间（含边界）"
        );
        ensure!(
            u32::from(self.width) + u32::from(self.height) <= u32::from(MAX_MAP_SPAN),
            "VERA20k 要求地图宽度＋高度不超过 {MAX_MAP_SPAN}"
        );
        ensure!(self.level <= 127, "初始高度须在 0～127 之间");
        let start_span = 2 * u32::from(self.height) - 18;
        ensure!(
            u32::from(self.level) + 1 < start_span,
            "当前地图高度无法在该初始地面高度下容纳玩家起点，请降低地面高度或增大地图高度"
        );
        ensure!(
            (2..=MAX_PLAYERS).contains(&self.players),
            "玩家起点数量须在 2～{MAX_PLAYERS} 之间"
        );
        Ok(())
    }
    /// Native Size order begins at (1, width), followed by increasing x+y.
    /// Explicit records keep creation independent of runtime fill randomness.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let width = u32::from(self.width);
        let height = u32::from(self.height);
        let mut terrain = Vec::with_capacity((height * (2 * width - 1) * 11 + 4) as usize);
        for sum in width + 1..=width + 2 * height {
            for x in 0..=sum {
                let y = sum - x;
                if x.abs_diff(y) >= width {
                    continue;
                }
                terrain.extend_from_slice(&(x as u16).to_le_bytes());
                terrain.extend_from_slice(&(y as u16).to_le_bytes());
                terrain.extend_from_slice(&0i32.to_le_bytes());
                terrain.extend_from_slice(&[0, self.level, 0]);
            }
        }
        terrain.extend_from_slice(&[0; 4]);
        let side = usize::from(
            vera20k_core::map::cell_index::CellGrid::for_map_size(width as i32, height as i32)
                .side(),
        );
        let mut out = format!(
            "; Created by YR Map Editor\r\n\
             [Basic]\r\nName={}\r\nAuthor={}\r\nNewINIFormat=4\r\nMultiplayerOnly=yes\r\nMaxPlayers={}\r\n\
             [Map]\r\nTheater={}\r\nSize=0,0,{width},{height}\r\n\
             LocalSize=2,4,{},{}\r\nLevel={}\r\nFill=Clear\r\n\
             [Lighting]\r\nAmbient=1.000000\r\nRed=1.000000\r\nGreen=1.000000\r\nBlue=1.000000\r\n\
             [IsoMapPack5]\r\n",
            self.title.trim(),
            self.author.trim(),
            self.players,
            self.theater,
            width - 4,
            height - 10,
            self.level
        )
        .into_bytes();
        out.extend(pack_lines(&lzo::compress_chunks(&terrain, 8192), b"\r\n"));
        for (section, value) in [("OverlayPack", 255), ("OverlayDataPack", 0)] {
            out.extend_from_slice(format!("[{section}]\r\n").as_bytes());
            out.extend(pack_lines(&lcw_encode(&vec![value; side * side]), b"\r\n"));
        }
        out.extend_from_slice(b"[Waypoints]\r\n");
        // Distribute starts around an inset rectangle in projected map space.
        // Two players face diagonally, then add the remaining corners/edges.
        let positions = [
            (1, 1),
            (3, 3),
            (3, 1),
            (1, 3),
            (2, 1),
            (2, 3),
            (1, 2),
            (3, 2),
        ];
        // Membership uses x+y against twice LocalSize's top/height.
        // Keep starts inside both the geometric and elevated playfield.
        let low = 8 + u32::from(self.level);
        let high = 2 * height - 10;
        let mut starts: Vec<_> = positions
            .iter()
            .take(self.players as usize)
            .map(|&(u, v)| (2 + (width - 4) * u / 4, low + (high - low) * v / 4))
            .filter(|&(_, r)| r > low)
            .collect();
        // Narrow but valid high-ground intervals can quantize two of the
        // eight preferred positions to the same cell. Fill those slots from
        // the candidate pool instead of emitting duplicate waypoints.
        let mut distinct = std::collections::HashSet::new();
        starts.retain(|point| distinct.insert(*point));
        // Preserve the first eight starts. Add well-spaced points by maximizing
        // distance to the closest existing start in projected map space.
        // Sampling strictly inside the bounds also works for 20x20 at level 14.
        // Waypoints still pack Y*1000+X, so extended-grid starts need X < 1000.
        let candidates: Vec<_> = (0..=32)
            .flat_map(|u| {
                (0..=32)
                    .map(move |v| {
                        (
                            3 + (width - 6) * u / 32,
                            low + 1 + (high - low - 1) * v / 32,
                        )
                    })
                    .filter(|&(q, r)| q + r.div_ceil(2) < 1000)
            })
            .collect();
        while starts.len() < usize::from(self.players) {
            let next = candidates
                .iter()
                .filter(|point| !starts.contains(point))
                .max_by_key(|&&(q, r)| {
                    starts
                        .iter()
                        .map(|&(sq, sr)| 4 * q.abs_diff(sq).pow(2) + r.abs_diff(sr).pow(2))
                        .min()
                        .unwrap_or(0)
                })
                .context("可玩区域无法容纳所需的不同玩家起点")?;
            starts.push(*next);
        }
        for (index, (q, r)) in starts.into_iter().enumerate() {
            let x = q + r.div_ceil(2);
            let y = width + r / 2 - q;
            out.extend_from_slice(format!("{index}={}\r\n", y * 1000 + x).as_bytes());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
