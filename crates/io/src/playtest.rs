//! VERA offline -SPAWN options: one local player or observer and up to 119 AIs.
use anyhow::{Context, Result, ensure};
use vera20k_core::map::map_file::MapFile;
pub const MAX_PLAYTEST_PLAYERS: u8 = vera20k_core::skirmish_launch::SKIRMISH_MAX_SLOT_COUNT as u8;
pub const PLAYER_COLOR_COUNT: u8 = 8;
const BOT_FILE_NAME: &str = "editor-bot.wasm";

/// One validated snapshot; launch metadata and the staged file must use identical bytes.
pub(crate) struct PlaytestBot {
    pub(crate) bytes: Vec<u8>,
    digest: String,
}

/// Validate a computer-seat module with the engine's Bot limits, not the map-module ABI.
pub fn verify_bot(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() <= vera20k_core::map::ext_module_pack::MAX_MODULE_BYTES,
        "Wasm module exceeds 8 MiB"
    );
    vera20k_core::sim::ext_modules::PreparedExtModules::default()
        .add_bot(1, BOT_FILE_NAME, bytes)
        .map_err(anyhow::Error::msg)
        .context("试玩 AI 模块不符合引擎 Bot ABI")
}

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
    pub observer: bool,
    /// Empty uses native AI; otherwise all computer seats use this Wasm module.
    pub ai_bot: String,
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
            observer: false,
            ai_bot: String::new(),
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
    pub fn ai_capacity(&self, starts: usize) -> u8 {
        starts
            .saturating_sub(usize::from(!self.observer))
            .min(usize::from(MAX_PLAYTEST_PLAYERS - 1)) as u8
    }

    pub(crate) fn load_bot(&self) -> Result<Option<PlaytestBot>> {
        if self.mission || self.ai == 0 || self.ai_bot.is_empty() {
            return Ok(None);
        }
        let bytes = crate::wasm_mission::read_module(std::path::Path::new(&self.ai_bot))
            .with_context(|| format!("读取试玩 AI 模块失败：{}", self.ai_bot))?;
        verify_bot(&bytes)?;
        let digest = vera20k_core::util::sha256::sha256_hex(&bytes);
        Ok(Some(PlaytestBot { bytes, digest }))
    }

    pub(crate) fn stage_bot(bot: &PlaytestBot, folder: &std::path::Path) -> Result<()> {
        let bots = folder.join("settings/Bots");
        std::fs::create_dir_all(&bots)?;
        std::fs::write(bots.join(BOT_FILE_NAME), &bot.bytes)?;
        Ok(())
    }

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
        let bot = self.load_bot()?;
        self.spawn_ini_with_bot(map, setting, bot.as_ref())
    }

    pub(crate) fn spawn_ini_with_bot(
        &self,
        map: &MapFile,
        setting: vera20k_core::util::ares_launch::AresSetting,
        bot: Option<&PlaytestBot>,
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
            (self.observer
                || (self.side <= 9
                    && self.color < PLAYER_COLOR_COUNT
                    && self.start < MAX_PLAYTEST_PLAYERS))
                && self.ai_side <= 9
                && self.ai < MAX_PLAYTEST_PLAYERS
                && self.difficulty <= 2
                && vera20k_core::sim::game_options::is_selectable_game_speed(self.speed)
                && self.tech <= 10
                && self.credits <= i32::MAX as u32,
            "试玩参数超出 VERA -SPAWN 支持范围"
        );
        ensure!(
            !self.observer || self.ai >= 2,
            "旁观 AI 对战至少需要 2 个电脑"
        );
        let starts = map_player_starts(map);
        ensure!(
            self.observer || starts.contains(&self.start),
            "航点 {} 不在可试玩的起点范围内，试玩起点需从航点 0 连续编号",
            self.start
        );
        let available: Vec<_> = starts
            .into_iter()
            .filter(|&n| self.observer || n != self.start)
            .collect();
        ensure!(
            available.len() >= usize::from(self.ai),
            "地图有效玩家起点不足以容纳 {} 个 AI",
            self.ai
        );
        let yes = |v| if v { "Yes" } else { "No" };
        let mut out = format!(
            "[Settings]\nScenario=spawnmap.ini\nAres={ares}\nIsSinglePlayer=No\nGameMode=1\nSpecialHouseIsAlly=No\nPlayerCount=1\nAIPlayers={}\nGameSpeed={}\nSeed={}\nCredits={}\nUnitCount={}\nTechLevel={}\nBases={}\nSuperweapons={}\nCrates={}\nShortGame={}\n",
            self.ai,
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
        if self.observer {
            out.push_str("[IsSpectator]\nMulti1=yes\n[SpawnLocations]\n");
        } else {
            out.push_str(&format!(
                "Side={}\nColor={}\n[SpawnLocations]\nMulti1={}\n",
                self.side, self.color, self.start
            ));
        }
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
        let colors: Vec<_> = if self.observer {
            (0..PLAYER_COLOR_COUNT).collect()
        } else {
            (0..PLAYER_COLOR_COUNT)
                .filter(|&n| n != self.color)
                .chain(std::iter::once(self.color))
                .collect()
        };
        for (i, color) in colors.iter().cycle().take(usize::from(self.ai)).enumerate() {
            out.push_str(&format!("Multi{}={}\n", i + 2, color));
        }
        if self.ai > 0
            && let Some(bot) = bot
        {
            for (section, value) in [
                ("HouseBots", BOT_FILE_NAME),
                ("HouseBotDigests", bot.digest.as_str()),
            ] {
                out.push_str(&format!("[{section}]\n"));
                for i in 0..self.ai {
                    out.push_str(&format!("Multi{}={value}\n", i + 2));
                }
            }
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests;
