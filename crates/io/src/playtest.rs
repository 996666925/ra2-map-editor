//! VERA offline -SPAWN options: one local player or observer and up to 119 AIs.
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use vera20k_core::map::map_file::MapFile;
pub const MAX_PLAYTEST_PLAYERS: u8 = vera20k_core::skirmish_launch::SKIRMISH_MAX_SLOT_COUNT as u8;
pub const PLAYER_COLOR_COUNT: u8 = 8;
const BOT_FILE_NAME: &str = "editor-bot.wasm";

/// One validated snapshot; launch metadata and the staged file must use identical bytes.
pub(crate) struct PlaytestBot {
    pub(crate) bytes: Vec<u8>,
    digest: String,
}

/// Use VERA's regular-file checks for both manual bot validation and launch.
pub fn read_bot(path: &std::path::Path) -> Result<Vec<u8>> {
    crate::wasm_mission::read_module_file(vera20k_core::util::file_system::regular_file(path)?)
}

/// Validate a computer-seat module with the engine's Bot limits, not the map-module ABI.
pub fn verify_bot(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() <= vera20k_core::map::ext_module_pack::MAX_MODULE_BYTES,
        tr!(common.wasm_module_exceeds_8_mib)
    );
    vera20k_core::sim::ext_modules::PreparedExtModules::default()
        .add_bot(1, BOT_FILE_NAME, bytes)
        .map_err(anyhow::Error::msg)
        .context(tr!(playtest.playtest_ai_module_does_not_match))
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaytestFog {
    Map,
    On,
    Off,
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
    pub dropship_loadout: bool,
    pub automation_allowed: bool,
    pub crates: bool,
    pub short_game: bool,
    pub fog_of_war: PlaytestFog,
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
            dropship_loadout: false,
            automation_allowed: false,
            crates: false,
            short_game: false,
            fog_of_war: PlaytestFog::Map,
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
        let bytes = read_bot(std::path::Path::new(&self.ai_bot)).with_context(|| {
            tr!(
                playtest.failed_read_playtest_ai_module_path,
                path = self.ai_bot
            )
        })?;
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
            tr!(playtest.invalid_playtest_zoom_level)
        );
        if let Some(display) = &self.display {
            ensure!(
                !display.is_empty() && !display.contains(['\r', '\n', '\0']),
                tr!(playtest.invalid_playtest_monitor_device_name)
            );
        }
        let skirmish_setting = |enabled: bool| {
            if !self.mission && enabled {
                "Yes"
            } else {
                "No"
            }
        };
        let settings = format!(
            "[VERA]\r\nFullScreen={}\r\nDisplay={}\r\nZoom={}\r\nDropshipLoadout={}\r\nAutomationAllowed={}\r\n",
            if self.full_screen { "Yes" } else { "No" },
            self.display.as_deref().unwrap_or_default(),
            self.zoom,
            skirmish_setting(self.dropship_loadout),
            skirmish_setting(self.automation_allowed),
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
                tr!(playtest.mission_difficulty_speed_out_range)
            );
            let player = map
                .ini
                .section_or_empty("Basic")
                .read_name("Player", 64)
                .context(tr!(playtest.missing_player_mission_basic_section))?;
            let roster = vera20k_core::map::houses::parse_house_roster(&map.ini, &[], None);
            ensure!(
                roster.houses.iter().any(|h| h.name == player),
                tr!(
                    playtest.mission_player_not_defined_houses_player,
                    player = player
                )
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
                && self.difficulty <= 3
                && vera20k_core::sim::game_options::is_selectable_game_speed(self.speed)
                && self.tech <= 10
                && self.credits <= i32::MAX as u32,
            tr!(playtest.playtest_parameters_outside_range_supported)
        );
        ensure!(
            !self.observer || self.ai >= 2,
            tr!(playtest.observing_ai_match_requires_least_two)
        );
        let starts = map_player_starts(map);
        ensure!(
            self.observer || starts.contains(&self.start),
            tr!(
                playtest.waypoint_start_not_playable_starting,
                start = self.start
            )
        );
        let available: Vec<_> = starts
            .into_iter()
            .filter(|&n| self.observer || n != self.start)
            .collect();
        ensure!(
            available.len() >= usize::from(self.ai),
            tr!(playtest.map_does_not_enough_valid_starting, count = self.ai)
        );
        let yes = |v| if v { "Yes" } else { "No" };
        let bases = map
            .ini
            .section_or_empty("MultiplayerDialogSettings")
            .read_bool("Bases", true);
        let fog = match self.fog_of_war {
            PlaytestFog::Map => map
                .ini
                .section_or_empty("MultiplayerDialogSettings")
                .read_bool("FogOfWar", false),
            PlaytestFog::On => true,
            PlaytestFog::Off => false,
        };
        let mut out = format!(
            "[Settings]\nScenario=spawnmap.ini\nAres={ares}\nIsSinglePlayer=No\nGameMode=1\nSpecialHouseIsAlly=No\nPlayerCount=1\nAIPlayers={}\nGameSpeed={}\nSeed={}\nCredits={}\nUnitCount={}\nTechLevel={}\nBases={}\nSuperweapons={}\nCrates={}\nShortGame={}\nFogOfWar={}\n",
            self.ai,
            self.speed,
            self.seed,
            self.credits,
            self.units,
            self.tech,
            yes(bases),
            yes(self.superweapons),
            yes(self.crates),
            yes(bases && self.short_game),
            yes(fog)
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
