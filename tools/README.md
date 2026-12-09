# Development and verification tools

The development and verification tools are C# file-based applications. Run them from the repository root with **.NET SDK 10.0.300 or later** (or .NET 11 with the .NET 10 runtime installed):

```powershell
dotnet run tools/check_i18n.cs
# Equivalent shortcut:
just check-i18n

# Each verification tool documents its arguments:
dotnet run tools/verify_mission_audio.cs -- --help
```

No project generation or manual C# build step is required. Shared implementation lives in `lib/` and is included by the entry-point directives; keep that directory beside the scripts.

## Tools

| Entry point | Purpose |
| --- | --- |
| `check_i18n.cs` | Translation keys, duplicate keys, and named-placeholder multiplicity |
| `verify_p5_cli.cs` | Headless editor CLI subprocess audit |
| `verify_mission_visibility.cs` | Fog, sidebar, cameo, radar and camera captures |
| `verify_mission_fog.cs` | Fog-of-war control comparisons |
| `verify_mission_lighting.cs` | Terrain lighting and transient effects |
| `verify_mission_map_area.cs` | LocalSize radar rebuilding and minimap input |
| `verify_mission_chrono_screen.cs` | Chrono-screen pixels, wall time and recovery |
| `verify_mission_scene_pause.cs` | Scenario pause timing and input recovery |
| `verify_mission_radar_pause.cs` | Radar movie timing and scenario pause |
| `verify_mission_talk_bubbles.cs` | Speech bubble SHP masks, clearing and expiry |
| `verify_mission_save_restore.cs` | Production save/load through existing capture routes |
| `verify_mission_lan.cs` | Two isolated LAN clients and strict replay audits |
| `verify_mission_audio.cs` | Trigger/team tone output through WASAPI |
| `verify_mission_movie_window.cs` | Natural movie return in the ordinary campaign GUI |
| `verify_mission_movie_audio.cs` | Movie soundtrack time/frequency matching |
| `verify_mission_intro_media.cs` | Intro video, soundtrack and subsequent task execution |
| `verify_mission_radar_media.cs` | Radar video/audio and pause-mode controls |
| `verify_mission_results.cs` | Campaign score/replay UI, EVA and next mission |
| `verify_mission_save_browser.cs` | Normal save/load browser and independent save audits |

For example:

```powershell
dotnet run tools/verify_mission_fog.cs -- --client <client.exe> --fixture <fixture-dir> --output <new-output-dir>
dotnet run tools/verify_mission_fog.cs -- --client <client.exe> --fixture <fixture-dir> --output <existing-output-dir> --analyze-only
dotnet run tools/verify_mission_movie_audio.cs -- --client <client.exe> --fixture <movie-fixture> --control-fixture <control-fixture> --ffmpeg <ffmpeg.exe> --output <new-output-dir>
```

## Prerequisites and safety

- The mission runners target the existing Windows client and generated fixtures. They retain JSON reports, raw captures, PNG previews, logs and input hashes. Reports also fingerprint the entry point and its recursively included C# sources. Their report `scope` fields describe the limits of each check; a passing report is not a claim of original-game parity.
- Visible-window tools require an unobstructed desktop. They only send input to the owned foreground client and stop if it loses foreground or changes its 1000×736 client extent. Do not operate other windows during a run. Task-local settings are restored on normal completion and handled failures.
- Audio tools restore the pinned **NAudio 2.2.1** and **MathNet.Numerics 5.0.0** NuGet packages on first use. NAudio captures the default Windows rendering endpoint through WASAPI, including per-packet device/QPC timestamps; MathNet provides FFTs. No microphone is used. Other applications playing audio can invalidate a run. Inactive endpoint periods remain absent from the sample timeline. `callback_flags` records WASAPI discontinuity and timestamp errors.
- Movie soundtrack/video reference tools still require an independently supplied FFmpeg executable via `--ffmpeg`.
- Lighting, LocalSize and LAN tools create isolated installations. MIX archives are hardlinked and must not be edited. The LAN tool requires four distinct available loopback UDP ports.
- Verification runners require a new output directory unless `--analyze-only` explicitly permits reanalysis. Never point a fixture/output option at your ordinary game settings or saves.

## Tests

```powershell
dotnet run tools/tests/verification_tests.cs
# Equivalent shortcut:
just test-tools
```

The tests run on Windows and exercise JSON/CLI handling, BGRA-to-PNG conversion, GPU hash rejection and timing checks, fail-closed receipt fields, bounded subprocess cleanup, shared-source fingerprints, tone/spectral analysis, packet timestamp mapping, bitmap-font recognition, and i18n positive/negative cases. They do not launch the game, inject input, or open an audio device. Full fixture-driven GUI, audio and LAN acceptance still requires the corresponding client and game installation.
