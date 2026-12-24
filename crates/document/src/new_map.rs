//! Authored blank maps: full Size diamond, clear TMP, empty overlays and starts.
use crate::raw_ini::{lcw_encode, pack_lines};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{source, tr};
use vera20k_core::util::lzo;

pub const MIN_MAP_DIMENSION: u16 = 20;
/// Maximum Size span supported by VERA20k's extended cell grid.
pub const MAX_MAP_SPAN: u16 = vera20k_core::map::cell_index::MAX_CELL_SIDE;
pub const MAX_MAP_DIMENSION: u16 = MAX_MAP_SPAN - MIN_MAP_DIMENSION;
pub const MAX_PLAYERS: u8 = vera20k_core::skirmish_launch::SKIRMISH_MAX_SLOT_COUNT as u8;
pub const THEATERS: [(&str, &str); 6] = [
    ("TEMPERATE", source!(map.temperate)),
    ("SNOW", source!(map.snow)),
    ("URBAN", source!(map.urban)),
    ("NEWURBAN", source!(map.new_urban)),
    ("DESERT", source!(map.desert)),
    ("LUNAR", source!(map.lunar)),
];

pub fn validate_title(title: &str) -> Result<()> {
    let title = title.trim();
    ensure!(
        !title.is_empty() && title.len() <= 120,
        tr!(map.map_name_required_cannot_exceed_120)
    );
    ensure!(
        !title.chars().any(|c| c.is_control() || c == ';'),
        tr!(map.map_name_cannot_contain_control_characters)
    );
    Ok(())
}

pub fn validate_author(author: &str) -> Result<()> {
    ensure!(
        author.trim().len() < 128,
        tr!(map.author_name_cannot_exceed_127_bytes)
    );
    ensure!(
        !author.chars().any(|c| c.is_control() || c == ';'),
        tr!(map.author_name_cannot_contain_control)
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
            tr!(map.unknown_map_theater)
        );
        validate_title(&self.title)?;
        validate_author(&self.author)?;
        ensure!(
            (MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION).contains(&self.width)
                && (MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION).contains(&self.height),
            tr!(
                map.map_width_height_each_between_min,
                min = MIN_MAP_DIMENSION,
                max = MAX_MAP_DIMENSION
            )
        );
        ensure!(
            u32::from(self.width) + u32::from(self.height) <= u32::from(MAX_MAP_SPAN),
            tr!(map.vera20k_limits_sum_map_width_height, max = MAX_MAP_SPAN)
        );
        ensure!(self.level <= 127, tr!(map.initial_elevation_between_0_127));
        let start_span = 2 * u32::from(self.height) - 18;
        ensure!(
            u32::from(self.level) + 1 < start_span,
            tr!(map.there_no_room_player_starts_elevation)
        );
        ensure!(
            (2..=MAX_PLAYERS).contains(&self.players),
            tr!(map.choose_between_2_max_player_starts, max = MAX_PLAYERS)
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
        let candidates: Vec<_> = (0..=32)
            .flat_map(|u| {
                (0..=32).map(move |v| {
                    (
                        3 + (width - 6) * u / 32,
                        low + 1 + (high - low - 1) * v / 32,
                    )
                })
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
                .context(tr!(map.playable_area_cannot_fit_required_number))?;
            starts.push(*next);
        }
        let mut wide_cells = false;
        for (index, (q, r)) in starts.into_iter().enumerate() {
            let x = q + r.div_ceil(2);
            let y = width + r / 2 - q;
            let (value, radix) = crate::cell_text::encode([x as u16, y as u16], 1000)?;
            wide_cells |= radix == crate::cell_text::WIDE_RADIX;
            out.extend_from_slice(format!("{index}={value}\r\n").as_bytes());
        }
        if wide_cells {
            let marker = b"\r\n[Lighting]\r\n";
            let position = out
                .windows(marker.len())
                .position(|window| window == marker)
                .context("generated map is missing its Lighting section")?;
            out.splice(
                position + 2..position + 2,
                b"VeraCellFormat=1\r\n".iter().copied(),
            );
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
