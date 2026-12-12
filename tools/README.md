# Development and verification tools

The development and verification tools are C# file-based applications. Run them from the repository root with **.NET SDK 10.0.300 or later** (or .NET 11 with the .NET 10 runtime installed):

```powershell
dotnet run tools/check_i18n.cs
# Equivalent shortcut:
just check-i18n

# Each verification tool documents its arguments:
dotnet run tools/verify_mission_audio.cs -- --help
```

All executable tool entry points are single-file C# applications; no Python or PowerShell tool scripts are retained. No project generation or manual C# build step is required. Shared implementation lives in `lib/` and is included by the entry-point directives; keep that directory beside the scripts.

## Tools

| Entry point | Purpose |
| --- | --- |
| `preview_picture_fixtures.cs` | PNG/WebP (lossy, lossless, alpha, animation and disguised extension) fixtures |
| `preview_vehicle_glb.cs` | Authored multi-part vehicle GLB fixture, preserving source mesh/material data |
| `preview_video_transport_fixtures.cs` | Independently verified AV1/Opus seek/source-switch fixtures |
| `preview_video_endurance.cs` | Owned-process long-video or repeated-transport runner with OS memory samples |
| `preview_video_report.cs` | Fail-closed native long-video evidence summary |
| `verify_p2_fa2.cs` | Native FinalAlert2/XCC map compatibility probe, with embedded C++ reference harness |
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

## Resource-preview tools

```powershell
dotnet run tools/preview_picture_fixtures.cs -- target/new-picture-fixtures
dotnet run tools/preview_vehicle_glb.cs -- path/to/source.glb target/new-vehicle.glb
dotnet run tools/preview_video_transport_fixtures.cs -- target/new-video-fixtures
dotnet run tools/preview_video_endurance.cs -- --executable path/to/editor.exe --output target/new-long-run --game-dir path/to/game
dotnet run tools/preview_video_endurance.cs -- --executable path/to/editor.exe --output target/new-transport-run --game-dir path/to/game --transport-rounds 50 --fixtures target/new-video-fixtures
dotnet run tools/preview_video_report.cs -- target/new-long-run
```

- The picture generator pins **Magick.NET-Q8-AnyCPU 15.1.2** (Apache-2.0) for WebP and PNG encoding. It requires a first-use NuGet restore, not Pillow or Python. Generated encoded bytes may differ from previous encoders; its tests check codec chunks, pixels, alpha and raw animation delays.
- The transport generator requires FFmpeg with `libaom-av1` and `libopus` on PATH, or an explicit `--ffmpeg`. It checks decoded video/audio before publishing `ready: true`. Fixture creation is not an editor acceptance run.
- The endurance runner sets preview environment variables only on its own child, never the calling shell. It samples only that process and terminates only that child on timeout. `--game-dir` defaults to the original local game path; override it elsewhere. Old `-Executable`, `-Output`, `-TransportRounds` and `-Fixtures` spellings remain accepted.
- Long-run summaries preserve missing EOF/release evidence, nonzero underruns and descriptive memory trends; these must not be presented as flawless audio or proof of no leaks.
- FinalAlert2 verification still uses the unchanged native reference harness and bundled decoder, not a C# reimplementation of the native algorithm. The C++ harness is embedded in the single C# file and emitted under the chosen verification output directory. A matching 32-bit MinGW compiler and FinalAlert2 installation remain required for real verification.
- Each of the six migrated tools accepts `--help` and `--self-test`. New fixture/endurance output directories must not already exist; prior reports and game data are not overwritten. The GLB tool refuses source/output aliases; the report tool intentionally rewrites only `analysis.json` in the supplied run directory.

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

C#-only inventory and the six migrated tools' isolated self-tests (local, manual execution only; not part of CI or just check):

```powershell
dotnet run tools/tests/preview_tools_tests.cs
# Or:
just test-preview-tools
```

This suite retains per-tool stdout/stderr and source hashes under a new `target/preview-tools-tests-*` directory. It rejects non-C# executable files and stale bytecode under `tools`; the `README.md` documentation is the only non-C# file allowed. No editor or game is launched by these self-tests.