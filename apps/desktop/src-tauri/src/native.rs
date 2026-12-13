//! Native desktop integrations: file/folder dialogs via `tauri-plugin-dialog`,
//! media directory scanning, external player launching (mpv, PotPlayer, system default),
//! and reveal-in-folder.

use std::path::{Path, PathBuf};
use std::process::Command;

use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::types::{OpenInPlayerResponseDto, PickMediaFilesResponseDto, PickPathResponseDto};

/// Supported video and audio file extensions for batch folder scans and file dialogs.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "flv", "wmv", "m4v", "ts", "mpg", "mpeg", "mp3", "wav",
    "flac", "m4a", "ogg", "aac", "opus", "wma",
];

fn file_path_to_string(fp: FilePath) -> Option<String> {
    match fp {
        FilePath::Path(p) => Some(p.to_string_lossy().into_owned()),
        FilePath::Url(u) => u
            .to_file_path()
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| Some(u.to_string())),
    }
}

/// Checks whether a path has a supported media file extension.
pub fn is_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            MEDIA_EXTENSIONS.iter().any(|&allowed| allowed == lower)
        })
        .unwrap_or(false)
}

/// Scans a directory (up to 2 levels deep) for supported media files.
pub fn scan_media_directory(dir: &Path) -> Vec<String> {
    let mut results = Vec::new();
    collect_media_files(dir, 0, 2, &mut results);
    results.sort();
    results
}

fn collect_media_files(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_media_file(&path) {
            out.push(path.to_string_lossy().into_owned());
        } else if path.is_dir() && depth < max_depth {
            collect_media_files(&path, depth + 1, max_depth, out);
        }
    }
}

/// Opens a native Tauri file or folder picker dialog and returns selected media paths.
pub async fn pick_media_files_dialog(
    app: &AppHandle,
    directory: bool,
) -> Result<PickMediaFilesResponseDto, String> {
    if directory {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title("选择包含视频/音频的文件夹")
            .pick_folder(move |folder| {
                let _ = tx.send(folder);
            });
        let folder = rx
            .await
            .map_err(|_| "folder picker channel closed".to_string())?;
        let paths = match folder.and_then(file_path_to_string) {
            Some(dir_str) => {
                let scanned = scan_media_directory(Path::new(&dir_str));
                if scanned.is_empty() {
                    vec![dir_str]
                } else {
                    scanned
                }
            }
            None => Vec::new(),
        };
        Ok(PickMediaFilesResponseDto { paths })
    } else {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title("选择视频或音频文件")
            .add_filter("视频与音频", MEDIA_EXTENSIONS)
            .pick_files(move |files| {
                let _ = tx.send(files);
            });
        let files = rx
            .await
            .map_err(|_| "file picker channel closed".to_string())?;
        let paths = files
            .unwrap_or_default()
            .into_iter()
            .filter_map(file_path_to_string)
            .collect();
        Ok(PickMediaFilesResponseDto { paths })
    }
}

/// Opens a native directory picker and returns the selected folder path itself (without media scanning).
pub async fn pick_directory_dialog(app: &AppHandle) -> Result<PickPathResponseDto, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("选择模型目录")
        .pick_folder(move |folder| {
            let _ = tx.send(folder);
        });
    let folder = rx
        .await
        .map_err(|_| "directory picker channel closed".to_string())?;
    Ok(PickPathResponseDto {
        path: folder.and_then(file_path_to_string),
    })
}

/// Opens a native file picker for selecting an executable (e.g. `whisper-cli.exe`).
pub async fn pick_executable_file_dialog(app: &AppHandle) -> Result<PickPathResponseDto, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let builder = app.dialog().file().set_title("选择 whisper-cli 可执行文件");
    #[cfg(target_os = "windows")]
    let builder = builder.add_filter("可执行文件", &["exe", "bat", "cmd"]);
    builder.pick_file(move |file| {
        let _ = tx.send(file);
    });
    let file = rx
        .await
        .map_err(|_| "executable picker channel closed".to_string())?;
    Ok(PickPathResponseDto {
        path: file.and_then(file_path_to_string),
    })
}

fn find_potplayer_executable() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let candidates = [
            r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe",
            r"C:\Program Files\DAUM\PotPlayer\PotPlayer64.exe",
            r"C:\Program Files (x86)\DAUM\PotPlayer\PotPlayerMini.exe",
            r"C:\Program Files (x86)\DAUM\PotPlayer\PotPlayer.exe",
        ];
        for cand in candidates {
            let path = PathBuf::from(cand);
            if path.exists() {
                return Some(path);
            }
        }
    }
    Some(PathBuf::from("PotPlayerMini64.exe"))
}

/// Launches an external video player (mpv, PotPlayer, OS default) or reveals the file in Explorer/Finder.
pub fn open_in_external_player(
    media_path: &str,
    subtitle_path: Option<&str>,
    player: &str,
) -> Result<OpenInPlayerResponseDto, String> {
    let media_name = Path::new(media_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(media_path);

    match player.to_ascii_lowercase().as_str() {
        "mpv" => {
            let mut cmd = Command::new("mpv");
            if let Some(sub) = subtitle_path.filter(|s| !s.trim().is_empty()) {
                cmd.arg(format!("--sub-file={sub}"));
            }
            cmd.arg(media_path);
            match cmd.spawn() {
                Ok(_) => Ok(OpenInPlayerResponseDto {
                    ok: true,
                    message: format!("已使用 mpv 打开 {media_name}"),
                }),
                Err(err) => Ok(OpenInPlayerResponseDto {
                    ok: false,
                    message: format!("无法启动 mpv（请确认 mpv 已加入 PATH）：{err}"),
                }),
            }
        }
        "potplayer" => {
            let exe = find_potplayer_executable().unwrap_or_else(|| PathBuf::from("PotPlayerMini64.exe"));
            let mut cmd = Command::new(&exe);
            cmd.arg(media_path);
            if let Some(sub) = subtitle_path.filter(|s| !s.trim().is_empty()) {
                cmd.arg(format!("/sub={sub}"));
            }
            match cmd.spawn() {
                Ok(_) => Ok(OpenInPlayerResponseDto {
                    ok: true,
                    message: format!("已使用 PotPlayer 打开 {media_name}"),
                }),
                Err(err) => Ok(OpenInPlayerResponseDto {
                    ok: false,
                    message: format!("未找到 PotPlayer 可执行文件（{}）：{err}", exe.display()),
                }),
            }
        }
        "reveal" | "folder" | "explorer" => {
            let target = subtitle_path
                .filter(|s| !s.trim().is_empty() && Path::new(s).exists())
                .unwrap_or(media_path);
            reveal_in_file_manager(target)?;
            Ok(OpenInPlayerResponseDto {
                ok: true,
                message: format!("已在文件管理器中定位 {media_name}"),
            })
        }
        _ => {
            open_with_os_default(media_path)?;
            Ok(OpenInPlayerResponseDto {
                ok: true,
                message: format!("已唤起系统默认播放器打开 {media_name}"),
            })
        }
    }
}

/// Reveals a file or folder in Windows Explorer / macOS Finder / Linux file manager.
pub fn reveal_in_file_manager(target_path: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let path = Path::new(target_path);
        let mut cmd = Command::new("explorer.exe");
        if path.is_file() {
            cmd.arg(format!("/select,{}", target_path));
        } else {
            cmd.arg(target_path);
        }
        cmd.spawn()
            .map_err(|e| format!("无法打开资源管理器：{e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .args(["-R", target_path])
            .spawn()
            .map_err(|e| format!("无法打开 Finder：{e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = Path::new(target_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| target_path.to_string());
        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("无法打开文件管理器：{e}"))?;
        Ok(())
    }
}

/// Opens a file with the OS default registered application.
pub fn open_with_os_default(target_path: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", target_path])
            .creation_flags(CREATE_NO_WINDOW);
        cmd.spawn()
            .map_err(|e| format!("无法唤起默认应用：{e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(target_path)
            .spawn()
            .map_err(|e| format!("无法唤起默认应用：{e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(target_path)
            .spawn()
            .map_err(|e| format!("无法唤起默认应用：{e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_media_extensions_case_insensitively() {
        assert!(is_media_file(Path::new("movie.MKV")));
        assert!(is_media_file(Path::new("lecture.mp4")));
        assert!(is_media_file(Path::new("podcast.flac")));
        assert!(!is_media_file(Path::new("notes.txt")));
        assert!(!is_media_file(Path::new("subtitles.srt")));
    }
}
