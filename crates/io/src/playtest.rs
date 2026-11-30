//! VERA offline -SPAWN Battle options: one local player and up to 119 AI opponents.
use anyhow::{Context, Result, ensure};
use vera20k_core::map::map_file::MapFile;
pub const MAX_PLAYTEST_PLAYERS: u8 = vera20k_core::skirmish_launch::SKIRMISH_MAX_SLOT_COUNT as u8;
pub const PLAYER_COLOR_COUNT: u8 = 8;

pub use ra2_map_document::player_starts::indices as player_start_indices;

/// Keep the prefix whose waypoint numbers match the engine's gathered start indices.
/// The input is the sorted list of valid starts from `player_starts`.
pub fn contiguous_player_starts(mut starts: Vec<u8>) -> Vec<u8> {
    let count = starts
        .iter()
        .enumerate()
        .take_while(|&(index, &waypoint)| index == usize::from(waypoint))
        .count();
    starts.truncate(count);
    starts
}

pub fn map_player_starts(map: &MapFile) -> Vec<u8> {
    let (Ok(width), Ok(height)) = (
        i32::try_from(map.header.width),
        i32::try_from(map.header.height),
    ) else {
        return Vec::new();
    };
    let side = map.header.cell_grid().side();
    contiguous_player_starts(player_start_indices(
        map.ini
            .section_or_empty("Basic")
            .read_int("MaxPlayers", 0)
            .try_into()
            .ok(),
        map.waypoints
            .values()
            .filter(|w| {
                w.rx < side
                    && w.ry < side
                    && [w.rx, w.ry] != [0, 0]
                    && vera20k_core::map::playfield::size_diamond_contains(
                        width,
                        height,
                        (w.rx as i16, w.ry as i16),
                    )
            })
            .filter_map(|w| u8::try_from(w.index).ok()),
    ))
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayOptions {
    /// Window-system monitor name; None lets VERA follow the system.
    pub display: Option<String>,
    pub full_screen: bool,
    /// Existing VERA profile scale: 0 for Auto, otherwise 100 and up in steps of 50.
    pub zoom: u32,
    pub mission: bool,
    pub mission_difficulty: u8,
    pub side: u8,
    pub color: u8,
    pub start: u8,
    pub ai: u8,
    pub ai_side: u8,
    pub difficulty: u8,
    pub credits: u32,
    pub speed: u8,
    pub units: u8,
    pub tech: u8,
    pub superweapons: bool,
    pub crates: bool,
    pub short_game: bool,
    pub seed: i32,
}
impl Default for PlayOptions {
    fn default() -> Self {
        Self {
            display: None,
            full_screen: false,
            zoom: 100,
            mission: false,
            mission_difficulty: 1,
            side: 0,
            color: 0,
            start: 0,
            ai: 0,
            ai_side: 9,
            difficulty: 1,
            credits: 10000,
            speed: 4,
            units: 0,
            tech: 10,
            superweapons: true,
            crates: false,
            short_game: false,
            seed: 12345,
        }
    }
}
impl PlayOptions {
    pub(crate) fn write_settings(&self, directory: &std::path::Path) -> Result<()> {
        ensure!(
            self.zoom == 0 || ((100..=10_000).contains(&self.zoom) && self.zoom.is_multiple_of(50)),
            "试玩游戏缩放档位无效"
        );
        if let Some(display) = &self.display {
            ensure!(
                !display.is_empty() && !display.contains(['\r', '\n', '\0']),
                "试玩显示器设备名无效"
            );
        }
        let settings = format!(
            "[VERA]\r\nFullScreen={}\r\nDisplay={}\r\nZoom={}\r\n",
            if self.full_screen { "Yes" } else { "No" },
            self.display.as_deref().unwrap_or_default(),
            self.zoom,
        );
        std::fs::create_dir_all(directory)?;
        std::fs::write(directory.join("VERA.INI"), settings)?;
        Ok(())
    }

    pub fn spawn_ini(&self, map: &MapFile) -> Result<String> {
        self.spawn_ini_with_ares(map, vera20k_core::util::ares_launch::AresSetting::Auto)
    }
    pub(crate) fn spawn_ini_with_ares(
        &self,
        map: &MapFile,
        setting: vera20k_core::util::ares_launch::AresSetting,
    ) -> Result<String> {
        let ares = setting.ini_value();
        if self.mission {
            ensure!(
                self.mission_difficulty <= 2
                    && vera20k_core::sim::game_options::is_selectable_game_speed(self.speed),
                "任务难度或速度超出范围"
            );
            let player = map
                .ini
                .section_or_empty("Basic")
                .read_name("Player", 64)
                .context("任务缺少 [Basic] Player")?;
            let roster = vera20k_core::map::houses::parse_house_roster(&map.ini, &[], None);
            ensure!(
                roster.houses.iter().any(|h| h.name == player),
                "任务 Player 未在 [Houses] 中定义：{player}"
            );
            return Ok(format!(
                "[Settings]\nScenario=spawnmap.ini\nAres={ares}\nIsSinglePlayer=Yes\nCampaignID=-1\nSide=0\nDifficultyModeHuman={}\nDifficultyModeComputer={}\nGameSpeed={}\nBuildOffAlly=No\n",
                self.mission_difficulty,
                2 - self.mission_difficulty,
                self.speed
            ));
        }
        ensure!(
            self.side <= 9
                && self.ai_side <= 9
                && self.color < PLAYER_COLOR_COUNT
                && self.start < MAX_PLAYTEST_PLAYERS
                && self.ai < MAX_PLAYTEST_PLAYERS
                && self.difficulty <= 2
                && vera20k_core::sim::game_options::is_selectable_game_speed(self.speed)
                && self.tech <= 10
                && self.credits <= i32::MAX as u32,
            "试玩参数超出 VERA -SPAWN 支持范围"
        );
        let starts = map_player_starts(map);
        ensure!(
            starts.contains(&self.start),
            "航点 {} 不在可试玩的起点范围内，试玩起点需从航点 0 连续编号",
            self.start
        );
        let available: Vec<_> = starts.into_iter().filter(|&n| n != self.start).collect();
        ensure!(
            available.len() >= usize::from(self.ai),
            "地图有效玩家起点不足以容纳 {} 个 AI",
            self.ai
        );
        let yes = |v| if v { "Yes" } else { "No" };
        let mut out = format!(
            "[Settings]\nScenario=spawnmap.ini\nAres={ares}\nIsSinglePlayer=No\nGameMode=1\nSpecialHouseIsAlly=No\nPlayerCount=1\nAIPlayers={}\nSide={}\nColor={}\nGameSpeed={}\nSeed={}\nCredits={}\nUnitCount={}\nTechLevel={}\nBases={}\nSuperweapons={}\nCrates={}\nShortGame={}\n",
            self.ai,
            self.side,
            self.color,
            self.speed,
            self.seed,
            self.credits,
            self.units,
            self.tech,
            yes(map
                .ini
                .section_or_empty("MultiplayerDialogSettings")
                .read_bool("Bases", true)),
            yes(self.superweapons),
            yes(self.crates),
            yes(self.short_game)
        );
        out.push_str(&format!("[SpawnLocations]\nMulti1={}\n", self.start));
        for (i, start) in available.iter().take(usize::from(self.ai)).enumerate() {
            out.push_str(&format!("Multi{}={}\n", i + 2, start));
        }
        for (section, value) in [
            ("HouseHandicaps", self.difficulty),
            ("HouseCountries", self.ai_side),
        ] {
            out.push_str(&format!("[{section}]\n"));
            for i in 0..self.ai {
                out.push_str(&format!("Multi{}={}\n", i + 2, value));
            }
        }
        out.push_str("[HouseColors]\n");
        // Keep up to eight participants distinct; larger sessions reuse the
        // stock eight color priorities, without assuming Mod color indices.
        let colors: Vec<_> = (0..PLAYER_COLOR_COUNT)
            .filter(|&n| n != self.color)
            .chain(std::iter::once(self.color))
            .collect();
        for (i, color) in colors.iter().cycle().take(usize::from(self.ai)).enumerate() {
            out.push_str(&format!("Multi{}={}\n", i + 2, color));
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests;
