# Mania Replay Renderer
**English | [中文](README.md)**

An offline replay renderer for osu!mania, built entirely by AI. Drop in an `.osr` replay, pick a skin and export an MP4 — no screen recording needed. It reads replays from both osu!stable and osu!lazer, and lets you choose visuals and scoring rules independently. Windows only. The UI is available in Chinese and English.

> Unofficial community tool, not affiliated with ppy Pty Ltd (the developers of osu!).

## Features
- **Replays from both clients**: reads osu!stable and osu!lazer replays and finds the beatmap by MD5 in your local stable and lazer libraries, in imported beatmap packs or in read-only external folders.
- **Re-judged and re-scored**: judges by stable or lazer rules (ScoreV1 / ScoreV2 / lazer), with DT, NC, HT, DC, HR, EZ, Mirror, Random and more.
- **stable render mode**: per-element skin fallback chain, multi-frame animations and lighting, SV changes, HUD, song-select intro and results screen.
- **lazer render mode** uses assets from your local osu!lazer installation for song select, loading, gameplay and results (experimental). Custom HUDs support scrolling keypress bars and both standard and Argon judgement counters.
- **Custom skins** can be loaded from folders or `.osk` files and stacked in any order. For missing textures, stable mode checks your local osu!stable installation first, then the built-in skin.
- **What you preview is what you export** — GPU preview and export share rendering logic. Scrub the timeline to check a frame or switch to CPU preview for gameplay.
- **Hardware-encoded export**: NVENC / AMF / QSV, with 16:9, 16:10 and 4:3 output at up to 240 fps.
- **Export queue**: keep adding exports while one runs; they finish one by one. A beatmap without a replay can be exported as an Auto play.
- **Recent replays**: the start page lists your local stable and lazer mania replays, grouped by beatmap, with filters and search.

## Make a replay video without installing osu!

**Drop one `.osr` and its beatmap together** or select multiple files in the file picker. You can include several `.osu`, `.osz` or beatmap `.zip` files, or drop a beatmap folder. The renderer looks for the exact difficulty and version used in the replay. Use stable mode and the built-in skin to export.

You can include **traditional `.osk` skins** in the same drop. One skin replaces only the top layer for the replay’s display mode. Multiple skins are all imported and highlighted at the top of **Settings → Skins** for you to choose from. Without osu!stable, the renderer saves skins in its own library and keeps them available after restart.

- Open a replay alone to search local libraries first. If the map is missing, supply files or a folder in the dialog. You can retry a mismatch or cancel to return to the previous preview at its paused position.
- Packages opened with a replay or supplied in the dialog are temporary. To keep the set, open **Details → Save to library** in the upper left. Playback position and queued exports stay unchanged.
- Loose charts and folders are read in place. Keep the replay and source files in place until export finishes. If the song audio is missing, only preview is available.

## Make a beatmap video without a replay

Select **All beatmaps** on the start screen or open **Replays and beatmaps** from the playback bar. Browse native mania beatmaps from stable, lazer, imported sets and external folders. Expand a set and click a difficulty to preview and export Auto play.

In both **Recent replays** and **All beatmaps**, search by title, artist, difficulty name or mapper. Use the filter button on the right of the search box to choose keys and a star range, or type `4K stars>=5 stars<6` to find 4K charts from 5 stars up to but excluding 6. Use `sr=5.51` to match the displayed 5.51★ rating. Plain numbers still match text. Ratings come from the local game libraries. Select **Include unrated** to keep charts with no recorded rating when filtering by stars.

- Drop an `.osu` file to preview it in place. Dropping an `.osz` on its own saves it to the renderer library. A single mania difficulty opens in Auto. For multiple difficulties, the app expands the imported set. Find it again under **All beatmaps → Imported**.
- In **Settings → Library**, check disk usage, move the library to an empty folder, start a new library while keeping the old one as a read-only source, or switch to an existing renderer library. The default folder is `%LOCALAPPDATA%\com.osr.replay-renderer\library`.
- Add a mapping folder as a read-only source to work directly with its files. Refresh **All beatmaps** after saving edits. Removing the folder from the list leaves its files in place.

## Quick start
1. Download `mania-replay-renderer-v<version>.zip` from [Releases](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest), **extract the whole archive**, then run `mania-replay-renderer.exe`. Keep the `tools` folder next to the exe.
2. You need Windows 10 or 11 x64 and the WebView2 runtime. Export requires a working GPU.
3. If you have osu! installed, launch it once to build its library. Without either client, you can import beatmaps and use stable visuals with the built-in skin. Lazer visuals require a local osu!lazer installation.
4. Drop an `.osr` onto the window, or pick a replay from the list on the start page. If the app can't find a folder, click **Scan again** or choose it manually. For stable, select the installation folder containing `osu!.exe` or `osu!.db`. For lazer, select the data folder containing `client.realm`. You can also change these folders in **Settings → Library**.
5. Move to the right edge to change skins, scroll speed or the local song offset in **Quick adjustments**. Switching skins replaces only the top layer. Manage the stack in **Settings → Skins**. Preview and export follow the gameplay aspect ratio of the selected osu! client by default, with 16:9 as the fallback. You can lock the ratio to 16:9, 4:3 or 16:10 in **Settings → Display**. Close Settings and scrub the timeline to preview. Click **Export MP4** in the bottom bar and pick resolution, frame rate, bitrate and destination.
6. See the [user guide (Chinese)](docs/release/使用说明.txt) for export settings, offset, hit-error bars, scene fonts and command-line options. See the [release notes](https://github.com/AquaStoneLZS/mania-replay-renderer/releases) for changes (in Chinese).

Playback shortcuts are suspended while a text field has focus.

| Action | How |
|---|---|
| Play / pause | `Space` |
| Seek back / forward | `←` / `→` (±5 s), add `Shift` for ±1 s |
| Jump to gameplay start / results | `Home` / `End` |
| Open / close settings | `Ctrl+O` |
| Show / hide all floating panels | `Shift+Tab` |
| Show / hide the in-game leaderboard | `Tab` (GPU gameplay preview) |
| Switch GPU / CPU rendering | `G` |
| Show / hide performance info | `D` |
| Search replays | `Ctrl+F`, or just start typing on the start page |
| Close the current panel (clears the settings search first) | `Esc` |

## Notes

- Stable mode supports upscroll skins and renders HD, FI and FL masks from the replay. Mask gradients and transition timings are approximate.
- **Volume.** In **Settings → Audio**, master, music and effects follow the selected client. Missing values default to 50%, 100% and 25%, respectively. The bottom slider adjusts master volume for both preview and export. The mute button only silences the preview.
- **Hitsounds and keysounds.** Both modes support skin hitsounds, beatmap hitsounds and custom samples assigned to individual notes. In stable mode, turn off **Use beatmap hitsounds** to use skin sounds for notes. Lazer mode follows your local lazer setting. In both modes, `Sample` events in the beatmap’s `[Events]` section play automatically at their scheduled times, even with beatmap hitsounds off. Set effects volume to 0% to hear only the song. Neither mode adds mechanical keyboard sounds.
1. **It does not start or exits immediately**: most likely the WebView2 runtime is missing. Install Microsoft's WebView2 Evergreen bootstrapper first.
2. **Export is unavailable**: make sure the archive was fully extracted and `tools\ffmpeg` sits next to the exe.
3. **lazer render mode is unavailable**: osu!lazer must be installed. Without it the app falls back to the stable mode and tells you.
4. **No hardware encoder**: the app tries Windows Media Foundation. If no encoder works, try a lower resolution or frame rate and check your graphics driver.
5. **Judgements and scores** are recalculated from the beatmap and recorded inputs. In a local test set, all six judgement counts, the score and the maximum combo matched the original result in 15,360 of 15,606 stable V1 replays and all 242 ScoreV2 replays. Some holds, regrabs and hits near window boundaries can still differ. To compare with the original score, select the scoring mode used for the play under **Quick adjustments → More replay options**. See [test results and limitations](docs/dev/judging.md#长条对账基准与限制) (in Chinese).
6. **Not supported yet**: storyboard visuals, audio from separate `.osb` files and background videos; Random (RD) replays without a random seed, and stable RD replays that also use Mirror (you get a notice).
7. **Report problems** in an issue. Include your Windows version, GPU, osu! version (stable / lazer), render mode and steps to reproduce. Choose **Settings → Performance & diagnostics → Copy diagnostics** and review the text before posting it, as file names may contain player names. Replays, beatmaps and skins are personal data — please do not commit them to the repository. Read the [contributing guide](CONTRIBUTING.md) before opening a pull request.

## Settings
Press `Ctrl+O` to open Settings. Scroll through all eight sections or click an icon on the left to jump to a section. You can also start typing to search. Try “offset” to see both the local song offset and the global offset. See the [user guide (Chinese)](docs/release/使用说明.txt) for details.

To upgrade, extract the new release to a fresh folder. Settings and the default library live in `%LOCALAPPDATA%\com.osr.replay-renderer`. Back up your beatmaps and skins before deleting that folder.

**Settings → Skins → Default skin source** defaults to **Auto (prefer osu!stable)**. Song select, gameplay and results use your enabled skins first. Missing textures come from your local osu!stable installation when available. The built-in green skin fills any remaining gaps. Select **Built-in (green)** to keep the previous look. This setting does not affect lazer.

The stable intro follows local language, original title and key count grouping settings. Difficulties in the same beatmap set share a thumbnail and keep their individual gameplay backgrounds. Difficulty badges use grades from your local beatmap database. Some skins have badges that cover the piano icon. You can enter a global rank under **Settings → Profile** or leave it blank to hide it. The renderer never looks up ranks online.

Lazer mode follows the new results screen setting in your local osu!lazer installation. When enabled, GPU preview and export show the first page of the default Argon, Argon Pro, Triangles and Legacy layouts. A custom `Results.json` triggers the classic results screen.

**Settings → Performance & diagnostics → Preview resolution** affects the preview only. If playback stutters, try 720 or 540 pixels high. You can still export at 4K. **Settings → Skins → Skin textures** follows osu! by default. You can also select HD or SD manually.

**Settings → Performance & diagnostics → Preview GPU memory and RAM** estimates preview resources. It excludes driver caches, window compositing and export jobs.

Exports render at the selected resolution and keep the preview’s texture mode by default. If you edited only the `@2x` images, you can keep those HD textures in a native 720p video. Expand **Advanced options** in the export dialog to toggle full power mode, override textures for one export or enable supersampling for videos under 1080 pixels high.

**Settings → Display → Lane colour (RGBA)** follows the active skin by default. Choose **All lanes** or **Per lane** to adjust colour and opacity. osu!stable and osu!lazer share your custom colours. Each key count, such as 4K or 7K, has its own per-lane settings. To see the beatmap background through the lanes, set background dim below 100% in **Quick adjustments**. The renderer saves these settings locally and uses them for both preview and export.

## Command-line export
Build the command-line tools from source. The release ZIP ships the desktop app and its FFmpeg runtime. Run this example from the repository root with your own replay, skin folder and beatmap.

```powershell
.\build-all.cmd -Tools
.\temp\build-latest\export-replay.exe ".\play.osr" ".\skin" ".\video.mp4" --chart ".\map.osu" --score-mode v1
```

To export Auto, use an `.osu` as the first argument and omit `--chart`. Set the playback rate with `--rate`. For replays without `--chart`, the renderer looks up the beatmap by MD5 in `osu!.db`, then in your local osu!lazer library.

| Option | Effect |
|---|---|
| `--render-mode stable\|lazer` | Render mode, default `stable` |
| `--master-volume`, `--music-volume`, `--effect-volume` | Set individual levels from 0 to 1. Unspecified levels follow the selected client. |
| `--no-stable-beatmap-hitsounds` | Use skin sounds for notes in stable mode. Automatic background samples still play. |
| `--score-mode v1\|v2\|lazer` | Scoring rules, default `v1` |
| `--resolution WIDTHxHEIGHT`, `--fps`, `--bitrate` | Use a [supported size](docs/dev/export.md) such as `1600x1200` or `1920x1200`. For 16:9 you can also use `720p`, `1080p`, `1440p` or `2160p`. Default is 1080p60, H.264 at 12 Mbps |
| `--full-power` | Full-power mode: NV12 conversion on the GPU, less transfer |
| `--score-meter`, `--score-meter-size`, `--progress-bar` | Hit-error bar and progress bar styles |
| `--stage center`, `--stage-pan` | Stage position: centered, then panned |
| `--bg-brightness` | Gameplay background brightness from `0` (fully dimmed) to `1` (full brightness). By default, stable uses `0` and lazer follows your local game settings. |
| `--ffmpeg` | Path to `ffmpeg.exe`, default `tools/ffmpeg/` next to the program |

See `export-replay --help` or the [CLI guide (Chinese)](docs/dev/cli.md) for all options. Progress appears in the terminal. Press Ctrl+C to cancel.

## Privacy
- The app processes replays, beatmaps and skins locally. It never uploads them or collects usage statistics.
- The app only contacts GitHub to check for updates. By default, it checks at startup and reuses recent results stored on your device. Turn off automatic checks in **Settings → About** to check only when you choose. The app shows a notice and never downloads or installs updates.
- Logs are kept in the `logs` folder of the app's data folder (the newest 5 only) and are never uploaded either.
- The app opens osu!stable's `osu!.db` and `Data/r` and osu!lazer's `client.realm` and resource files in read-only mode.
- When osu!stable is detected, choose between the renderer’s skin library and the game’s `Skins` folder before importing traditional skins. Only the second option writes to the game folder. The renderer keeps copies for lazer mode and imported fonts in its own data folder.

## Building from source
You need Windows x64, Rust (stable-x86_64-pc-windows-msvc), [wasm-pack](https://rustwasm.github.io/wasm-pack/) and the WebView2 runtime. The build runs without Node.js or tauri-cli. Frontend tests require Node.js.

```powershell
.\build-all.cmd
```

- Put a self-built LGPL `ffmpeg.exe` and its `LICENSE.txt` into `tools/ffmpeg/`; see [docs/dev/toolchain.md](docs/dev/toolchain.md) (Chinese).
- Output lands in `temp/build-latest/`. By default only the main program is built; `-Tools` also builds the command-line tools, `-Dist` is the fully optimized release build, `-Test` runs the tests afterwards.
- Developer documentation starts at [docs/README.md](docs/README.md) (Chinese); the rules for AI coding assistants are in [AGENTS.md](AGENTS.md) (Chinese).

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md) (Chinese).

## References
- [osu!lazer](https://github.com/ppy/osu) and [osu-framework](https://github.com/ppy/osu-framework) (MIT): the port source of the lazer render mode and the official reference for mania judgement rules.
- [YAVSRG → prelude](https://github.com/YAVSRG/YAVSRG) (MIT): port source of the stable mania judgement windows and scoring engine, and the replay-reconciliation method.
- [rplpa](https://github.com/Wieku/rplpa) (MIT): reference for the `.osr` binary format.
- [osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator) (MIT): application skeleton, Tauri layout and skin.ini parsing.
- [osu! skinning wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini): the `[Mania]` section and skin element fallback rules.
- [danser-go](https://github.com/Wieku/danser-go) and [interlude](https://github.com/YAVSRG/YAVSRG) (GPL; architecture and rendering reference only, no code used).
- [mania-hub](https://github.com/aleju03/mania-hub) (no license; public ideas only): the scroll-speed formula.
- [osumania_map_analyser](https://github.com/LeoBlackMT/osumania_map_analyser) (MIT): reference for the documentation structure and README layout; no code used.

## License
This project is released under the [MIT license](LICENSE). Copyright notices of ported sources and the licenses of the bundled font and FFmpeg are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

The textures, sounds and fonts used by the lazer render mode (osu-resources, CC-BY-NC 4.0) are only read at runtime from your own osu!lazer install and are not included in this repository or the release archive.
