use serde::Serialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

mod audio_format;
mod data_protection;
mod export_file;
mod mp3;
mod protected_recording;
mod recordings;
mod settings;
use recordings::{PlaybackStore, RecordingStore};
use settings::Settings;

const DISPLAY_NAME: &str = "Nexa Simple Recorder";
const APP_DATA_DIRECTORY: &str = "Simple Voice Recorder";
const PORTABLE_DATA_DIRECTORY: &str = "Simple-Voice-Recorder-PortableData";

struct AppPaths {
    root: PathBuf,
    portable: bool,
    settings_lock: Mutex<()>,
}

impl AppPaths {
    fn detect() -> Result<Self, String> {
        if cfg!(feature = "portable") {
            let executable = env::current_exe()
                .map_err(|error| format!("アプリの保存場所を確認できませんでした: {error}"))?;
            let executable_directory = executable
                .parent()
                .ok_or_else(|| "アプリの保存場所を確認できませんでした。".to_string())?;
            return Ok(Self {
                root: executable_directory.join(PORTABLE_DATA_DIRECTORY),
                portable: true,
                settings_lock: Mutex::new(()),
            });
        }

        let app_data = env::var_os("APPDATA")
            .ok_or_else(|| "AppDataフォルダを確認できませんでした。".to_string())?;
        Ok(Self {
            root: PathBuf::from(app_data).join(APP_DATA_DIRECTORY),
            portable: false,
            settings_lock: Mutex::new(()),
        })
    }

    fn prepare(&self) -> Result<fs::File, String> {
        fs::create_dir_all(&self.root)
            .map_err(|error| format!("設定フォルダを作成できませんでした: {error}"))?;
        let lock = settings::lock_instance(&self.root)
            .map_err(|e| format!("Could not open this data folder for exclusive use. Close other instances and try again. {e}"))?;
        fs::create_dir_all(self.webview_data())
            .map_err(|error| format!("WebViewデータフォルダを作成できませんでした: {error}"))?;

        if self.portable && !self.settings_file().exists() {
            let legacy_settings = self
                .root
                .parent()
                .map(|directory| directory.join("data/settings.json"));
            if let Some(legacy_settings) = legacy_settings.filter(|path| path.is_file()) {
                let bytes = fs::read(legacy_settings).map_err(|e| e.to_string())?;
                settings::atomic_write(&self.settings_file(), &bytes)
                    .map_err(|e| format!("以前の設定を移行できませんでした: {e}"))?;
            }
        }

        Ok(lock)
    }

    fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    fn webview_data(&self) -> PathBuf {
        self.root.join("WebView")
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordingFile {
    name: String,
    size: u64,
    modified_at: u64,
    owned: bool,
}

fn update_settings(paths: &AppPaths, update: impl FnOnce(&mut Settings)) -> Result<(), String> {
    let _guard = paths.settings_lock.lock().map_err(|e| e.to_string())?;
    let (mut settings, _) = settings::read(&paths.root)?;
    update(&mut settings);
    settings::write(&paths.root, &settings)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    recovery: Option<String>,
}

#[tauri::command]
fn get_settings(paths: State<'_, AppPaths>) -> Result<SettingsView, String> {
    let _guard = paths.settings_lock.lock().map_err(|e| e.to_string())?;
    let (settings, recovery) = settings::read(&paths.root)?;
    Ok(SettingsView { settings, recovery })
}

fn configured_folder(paths: &AppPaths) -> Result<PathBuf, String> {
    let _guard = paths.settings_lock.lock().map_err(|e| e.to_string())?;
    let folder = settings::read(&paths.root)?
        .0
        .save_folder
        .ok_or_else(|| "保存先フォルダが設定されていません。".to_string())?;
    let path = PathBuf::from(folder);
    if !path.exists() {
        return Err(
            "設定されている保存先フォルダが存在しません。保存先を選び直してください。".to_string(),
        );
    }
    if !path.is_dir() {
        return Err(
            "設定されている保存先はフォルダではありません。保存先を選び直してください。"
                .to_string(),
        );
    }
    Ok(path)
}

#[tauri::command]
fn set_default_format(paths: State<'_, AppPaths>, format: String) -> Result<(), String> {
    if !matches!(format.as_str(), "webm" | "mp3") {
        return Err("保存形式が正しくありません。".to_string());
    }
    update_settings(&paths, |settings| settings.default_format = Some(format))
}

#[tauri::command]
async fn choose_save_folder(
    app: tauri::AppHandle,
    language: String,
    recovery_id: Option<u32>,
) -> Result<Option<String>, String> {
    let title = if language == "en" {
        "Choose a folder for recordings"
    } else {
        "録音ファイルの保存先を選択"
    };
    let selected = rfd::AsyncFileDialog::new()
        .set_title(title)
        .pick_folder()
        .await;

    let Some(path) = selected else {
        return Ok(None);
    };
    let path = path.path();
    if !path.is_dir() {
        return Err("選択した保存先フォルダが存在しません。".to_string());
    }

    let path_text = path.to_string_lossy().into_owned();
    if let Some(id) = recovery_id {
        app.state::<RecordingStore>()
            .select_recovery_folder(id, path.to_path_buf())?;
    } else {
        update_settings(&app.state::<AppPaths>(), |settings| {
            settings.save_folder = Some(path_text.clone())
        })?;
    }
    Ok(Some(path_text))
}

#[tauri::command]
async fn begin_recording(app: tauri::AppHandle, format: String) -> Result<u32, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = app.state::<AppPaths>();
        app.state::<RecordingStore>()
            .begin_capture(&paths.root, &format)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn recover_recording(
    recordings: State<'_, RecordingStore>,
) -> Result<Option<recordings::Recovery>, String> {
    recordings.recovery()
}

#[tauri::command]
async fn append_recording(
    app: tauri::AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let number = |name: &str| -> Result<u64, String> {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| "録音転送の指定が正しくありません。".into())
    };
    let id = u32::try_from(number("x-recording-id")?).map_err(|_| "録音IDが正しくありません。")?;
    let offset = number("x-recording-offset")?;
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("録音データはバイナリで転送してください。".into());
    };
    if data.is_empty() || data.len() > recordings::MAX_CHUNK_BYTES {
        return Err("録音データの転送サイズが正しくありません。".into());
    }
    let data = data.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<RecordingStore>().append(id, offset, &data)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn seal_recording(app: tauri::AppHandle, id: u32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<RecordingStore>().seal(id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_recording(
    app: tauri::AppHandle,
    id: u32,
    file_name: String,
) -> Result<recordings::SavedRecording, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = app.state::<AppPaths>();
        let recordings = app.state::<RecordingStore>();
        let folder = match recordings.recovery_folder(id)? {
            Some(folder) => folder,
            None => configured_folder(&paths)?,
        };
        recordings.save(id, &folder, &file_name)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn discard_recording(recordings: State<'_, RecordingStore>, id: u32) -> Result<(), String> {
    recordings.discard(id)
}

#[tauri::command]
fn open_recording(
    paths: State<'_, AppPaths>,
    playback: State<'_, PlaybackStore>,
    file_name: String,
) -> Result<u32, String> {
    let folder = configured_folder(&paths)?;
    playback.open(&folder, &file_name)
}

#[tauri::command]
fn close_recording(playback: State<'_, PlaybackStore>) {
    playback.close();
}

#[tauri::command]
async fn export_legal() -> Result<bool, String> {
    const ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/release-licenses.zip"));
    let installed_archive = if ARCHIVE.is_empty() {
        let executable = env::current_exe().map_err(|e| e.to_string())?;
        let path = executable.with_file_name("Licenses.zip");
        match fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                    "Could not read the installed license archive: {error}"
                ))
            }
        }
    } else {
        None
    };
    let (name, bytes) = match installed_archive.as_deref().unwrap_or(ARCHIVE) {
        [] => (
            "THIRD_PARTY_NOTICES.md",
            include_bytes!("../../THIRD_PARTY_NOTICES.md").as_slice(),
        ),
        bytes => ("Nexa-Simple-Recorder-Licenses.zip", bytes),
    };
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_file_name(name)
        .save_file()
        .await
    else {
        return Ok(false);
    };
    settings::atomic_write(file.path(), bytes).map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
fn close_app(
    window: tauri::WebviewWindow,
    recordings: State<'_, RecordingStore>,
) -> Result<(), String> {
    if recordings.busy() {
        return Err("Please wait for the recording to finish saving.".into());
    }
    window.destroy().map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_recordings(app: tauri::AppHandle) -> Result<Vec<RecordingFile>, String> {
    tauri::async_runtime::spawn_blocking(move || list_files(&app.state::<AppPaths>()))
        .await
        .map_err(|e| e.to_string())?
}

fn list_files(paths: &AppPaths) -> Result<Vec<RecordingFile>, String> {
    let folder = configured_folder(paths)?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let entries = fs::read_dir(folder)
        .map_err(|error| format!("保存先フォルダを読み込めませんでした: {error}"))?;
    let mut recordings = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let extension = path.extension().and_then(|value| value.to_str());
        if !entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
            || !matches!(extension, Some("webm") | Some("mp3"))
        {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        recordings.push(RecordingFile {
            name: entry.file_name().to_string_lossy().into_owned(),
            owned: recordings::has_receipt(&paths.root, &path),
            size: metadata.len(),
            modified_at,
        });
    }

    recordings.sort_by_key(|file| std::cmp::Reverse(file.modified_at));
    Ok(recordings)
}

#[tauri::command]
async fn delete_recording(
    app: tauri::AppHandle,
    file_name: String,
    expected_folder: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = app.state::<AppPaths>();
        let folder = configured_folder(&paths)?;
        if folder != Path::new(&expected_folder) {
            return Err(
                "The selected recording folder changed. Refresh the list before deleting.".into(),
            );
        }
        recordings::delete_owned(&paths.root, &folder, &file_name)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn prepare_runtime() -> Result<(AppPaths, fs::File, RecordingStore), String> {
    let paths = AppPaths::detect()?;
    let lock = paths.prepare()?;
    let recordings = RecordingStore::default();
    recordings.restore(&paths.root)?;
    Ok((paths, lock, recordings))
}

pub fn run() {
    let (paths, _lock, recordings) = match prepare_runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title(DISPLAY_NAME)
                .set_description(error)
                .show();
            return;
        }
    };
    let webview_data = paths.webview_data();

    let result = tauri::Builder::default()
        .manage(paths)
        .manage(recordings)
        .manage(PlaybackStore::default())
        .register_asynchronous_uri_scheme_protocol("recording", |context, request, responder| {
            if context.webview_label() != "main" {
                responder.respond(
                    tauri::http::Response::builder()
                        .status(403)
                        .body(Vec::<u8>::new())
                        .unwrap(),
                );
                return;
            }
            let app = context.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(app.state::<PlaybackStore>().respond(&request));
            });
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<RecordingStore>().has_pending() {
                    api.prevent_close();
                    let _ = window.emit("confirm-close", ());
                }
            }
        })
        .setup(move |app| {
            let mut window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title(DISPLAY_NAME)
                    .inner_size(900.0, 780.0)
                    .min_inner_size(380.0, 480.0)
                    .resizable(true)
                    .center()
                    .data_directory(webview_data.clone())
                    .on_navigation(|url| {
                        matches!(
                            (url.scheme(), url.host_str()),
                            ("http", Some("tauri.localhost")) | ("tauri", Some("localhost"))
                        ) && url.port().is_none()
                            && matches!(url.path(), "/" | "/index.html")
                    })
                    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);

            if let Some(icon) = app.default_window_icon() {
                window = window.icon(icon.clone())?;
            }

            window.build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            recover_recording,
            set_default_format,
            choose_save_folder,
            begin_recording,
            append_recording,
            seal_recording,
            save_recording,
            discard_recording,
            list_recordings,
            open_recording,
            close_recording,
            delete_recording,
            close_app,
            export_legal
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(DISPLAY_NAME)
            .set_description(format!("Could not start {DISPLAY_NAME}. Check that Microsoft Edge WebView2 Runtime is installed and up to date.\n\n{error}"))
            .show();
    }
}

#[cfg(test)]
mod upgrade_tests {
    use super::*;

    #[test]
    fn prepare_migrates_legacy_portable_settings_without_overwriting_current_data() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("data");
        fs::create_dir(&legacy).unwrap();
        let recordings = root.path().join("archive");
        fs::create_dir(&recordings).unwrap();
        let prior_recording = recordings.join("prior.mp3");
        fs::write(&prior_recording, b"legacy audio").unwrap();
        let old_settings = serde_json::json!({"saveFolder":recordings,"defaultFormat":"mp3"});
        let old_bytes = serde_json::to_vec(&old_settings).unwrap();
        fs::write(legacy.join("settings.json"), &old_bytes).unwrap();
        let paths = AppPaths {
            root: root.path().join(PORTABLE_DATA_DIRECTORY),
            portable: true,
            settings_lock: Mutex::new(()),
        };
        drop(paths.prepare().unwrap());
        assert_eq!(fs::read(paths.settings_file()).unwrap(), old_bytes);
        let current = br#"{"saveFolder":"new-folder","defaultFormat":"webm"}"#;
        fs::write(paths.settings_file(), current).unwrap();
        drop(paths.prepare().unwrap());
        assert_eq!(fs::read(paths.settings_file()).unwrap(), current);
        assert_eq!(fs::read(legacy.join("settings.json")).unwrap(), old_bytes);
        assert_eq!(fs::read(prior_recording).unwrap(), b"legacy audio");
    }
}
