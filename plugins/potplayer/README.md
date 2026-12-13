# SubForge Integration for PotPlayer

SubForge supports two seamless workflows with PotPlayer on Windows:

## 1. Zero-Configuration Sidecar Subtitles (Recommended)

By default, SubForge writes sidecar subtitles right next to your video using standard player naming:

```text
movie.mkv
movie.zh.srt   (or movie.zh.ass)
```

PotPlayer automatically detects and loads matching sidecar subtitle files when opening the video.

To enable automatic hot-reload while SubForge streams incremental chunks:
1. Open PotPlayer Preferences (`F5`).
2. Navigate to **Subtitles** → enable **Reload subtitle when file changes** (or press `Alt+E` to reload manually).

## 2. Live Watch-and-Translate Bridge (`subforge_bridge.ps1`)

Run the PowerShell bridge script to connect PotPlayer to SubForge's local HTTP server (`http://127.0.0.1:47823`):

```powershell
# Ensure SubForge desktop app or `subforge serve` is running, then:
.\subforge_bridge.ps1 -MediaPath "D:\Videos\movie.mkv" -TargetLang "zh" -LaunchPotPlayer
```

Or attach to an already-open media file and advance playhead scheduling:

```powershell
.\subforge_bridge.ps1 -MediaPath "D:\Videos\movie.mkv" -TargetLang "zh" -StartSeconds 120
```

### Parameters
| Parameter | Default | Description |
|---|---|---|
| `-MediaPath` | *(required)* | Full path to the video file |
| `-TargetLang` | `zh` | Target subtitle language code (`zh`, `en`, `ja`, etc.) |
| `-ServerUrl` | `http://127.0.0.1:47823` | SubForge LocalServer base URL |
| `-StartSeconds` | `0` | Initial playback position in seconds |
| `-PollSeconds` | `2` | Sync interval for playhead & subtitle updates |
| `-LaunchPotPlayer` | `$false` | Automatically launch PotPlayer with the video |
| `-PotPlayerPath` | Auto-detected | Optional explicit path to `PotPlayerMini64.exe` |
