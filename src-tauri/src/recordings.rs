use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use tauri::http::{Method, Request, Response, StatusCode};
use tempfile::NamedTempFile;

pub const MAX_CHUNK_BYTES: usize = 256 * 1024;
pub const MAX_RECORDING_BYTES: u64 = 1024 * 1024 * 1024;
const PLAYBACK_CHUNK_BYTES: u64 = 1024 * 1024;

pub fn recording_path(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
        || name.contains([':', '\\', '/', '\0'])
        || name.ends_with([' ', '.'])
        || !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("webm" | "mp3")
        )
    {
        return Err("録音ファイル名が正しくありません。".into());
    }
    Ok(folder.join(path))
}

pub fn existing_recording(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = recording_path(folder, name)?;
    // Do not follow a file link to a different location selected by another process.
    let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("通常の録音ファイルを選択してください。".into());
    }
    let root = folder.canonicalize().map_err(|e| e.to_string())?;
    let resolved = path.canonicalize().map_err(|e| e.to_string())?;
    if resolved.parent() != Some(root.as_path()) {
        return Err("保存先フォルダの外にあるファイルは開けません。".into());
    }
    Ok(resolved)
}

#[derive(Default)]
pub struct RecordingStore(Mutex<Store>);

#[derive(Default)]
struct Store {
    next_id: u32,
    pending: Option<PendingRecording>,
    last_saved: Option<(u32, String)>,
}

struct PendingRecording {
    id: u32,
    format: String,
    file: NamedTempFile,
    length: u64,
    sealed: bool,
}

impl Store {
    fn pending(&mut self, id: u32) -> Result<&mut PendingRecording, String> {
        self.pending
            .as_mut()
            .filter(|p| p.id == id)
            .ok_or_else(|| "未保存の録音が見つかりません。".into())
    }
}

impl RecordingStore {
    pub fn begin(&self, root: &Path, format: &str) -> Result<u32, String> {
        if !matches!(format, "mp3" | "webm") {
            return Err("保存形式が正しくありません。".into());
        }
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        if store.pending.is_some() {
            return Err("未保存の録音を保存または破棄してください。".into());
        }
        let file = tempfile::Builder::new()
            .prefix("recording-")
            .tempfile_in(root)
            .map_err(|e| format!("録音の一時ファイルを作成できませんでした: {e}"))?;
        store.next_id = store
            .next_id
            .checked_add(1)
            .ok_or("録音回数の上限に達しました。アプリを再起動してください。")?;
        let id = store.next_id;
        store.pending = Some(PendingRecording {
            id,
            format: format.into(),
            file,
            length: 0,
            sealed: false,
        });
        Ok(id)
    }

    pub fn append(&self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        if data.is_empty() || data.len() > MAX_CHUNK_BYTES {
            return Err("録音データの転送サイズが正しくありません。".into());
        }
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        let pending = store.pending(id)?;
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or("録音サイズが大きすぎます。")?;
        // A retried request whose acknowledgement was lost must not append twice.
        if end <= pending.length {
            return Ok(());
        }
        if pending.sealed || offset != pending.length || end > MAX_RECORDING_BYTES {
            return Err("録音の順序またはサイズが正しくありません（上限1 GiB）。".into());
        }
        let file = pending.file.as_file_mut();
        // Overwrite any partial write left by a previous failed request.
        file.set_len(offset)
            .and_then(|_| file.seek(SeekFrom::Start(offset)))
            .and_then(|_| file.write_all(data))
            .map_err(|e| {
                format!("録音の一時保存に失敗しました。空き容量を確認して再保存してください: {e}")
            })?;
        pending.length = end;
        Ok(())
    }

    pub fn seal(&self, id: u32) -> Result<(), String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        let pending = store.pending(id)?;
        if pending.length == 0 {
            return Err("録音データが空です。録音を破棄して録り直してください。".into());
        }
        pending
            .file
            .as_file()
            .set_len(pending.length)
            .and_then(|_| pending.file.as_file().sync_all())
            .map_err(|e| format!("録音の一時保存を確定できませんでした: {e}"))?;
        pending.sealed = true;
        Ok(())
    }

    pub fn save(&self, id: u32, folder: &Path, name: &str) -> Result<String, String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        if let Some((saved_id, saved_name)) = &store.last_saved {
            if *saved_id == id {
                return Ok(saved_name.clone());
            }
        }
        let pending = store.pending(id)?;
        let destination = recording_path(folder, name)?;
        if destination.extension().and_then(|s| s.to_str()) != Some(pending.format.as_str())
            || !pending.sealed
        {
            return Err("録音の保存準備が完了していません。".into());
        }
        // Stage on the destination volume so the final move never exposes a partial recording.
        let mut staged = tempfile::Builder::new()
            .prefix(".recording-")
            .tempfile_in(folder)
            .map_err(|e| format!("保存先に一時ファイルを作成できませんでした: {e}"))?;
        pending
            .file
            .as_file_mut()
            .rewind()
            .map_err(|e| e.to_string())?;
        let copied = io::copy(
            &mut pending.file.as_file_mut().take(pending.length),
            &mut staged,
        )
        .map_err(|e| format!("録音を保存できませんでした: {e}"))?;
        if copied != pending.length {
            return Err("録音の一時ファイルが途中で切れています。".into());
        }
        staged
            .as_file()
            .sync_all()
            .map_err(|e| format!("録音を保存できませんでした: {e}"))?;
        let stem = destination
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("録音名が正しくありません。")?;
        for suffix in 0..1000 {
            let saved_name = if suffix == 0 {
                name.to_string()
            } else {
                format!("{stem}_{suffix}.{}", pending.format)
            };
            match staged.persist_noclobber(folder.join(&saved_name)) {
                Ok(_) => {
                    store.pending = None;
                    store.last_saved = Some((id, saved_name.clone()));
                    return Ok(saved_name);
                }
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    staged = error.file
                }
                Err(error) => {
                    return Err(format!(
                        "録音を確定できませんでした。再保存できます: {}",
                        error.error
                    ))
                }
            }
        }
        Err("同名の録音が多すぎます。保存先を変更してください。".into())
    }

    pub fn discard(&self, id: u32) -> Result<(), String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        store.pending(id)?;
        store.pending = None;
        Ok(())
    }

    pub fn has_pending(&self) -> bool {
        self.0
            .try_lock()
            .map(|store| store.pending.is_some())
            .unwrap_or(true)
    }
}

#[derive(Default)]
pub struct PlaybackStore(Mutex<Playback>);

#[derive(Default)]
struct Playback {
    next_id: u32,
    current: Option<(u32, File, String)>,
}

impl PlaybackStore {
    pub fn open(&self, folder: &Path, name: &str) -> Result<u32, String> {
        let path = existing_recording(folder, name)?;
        let file = File::open(path).map_err(|e| format!("録音を開けませんでした: {e}"))?;
        let mime = if name.ends_with(".mp3") {
            "audio/mpeg"
        } else {
            "audio/webm"
        };
        let mut playback = self.0.lock().map_err(|e| e.to_string())?;
        playback.next_id = playback
            .next_id
            .checked_add(1)
            .ok_or("再生回数の上限に達しました。")?;
        let id = playback.next_id;
        playback.current = Some((id, file, mime.into()));
        Ok(id)
    }

    pub fn close(&self) {
        if let Ok(mut playback) = self.0.lock() {
            playback.current = None;
        }
    }

    pub fn respond(&self, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
        let error = |status| Response::builder().status(status).body(Vec::new()).unwrap();
        if request.method() != Method::GET && request.method() != Method::HEAD {
            return error(StatusCode::METHOD_NOT_ALLOWED);
        }
        let Ok(id) = request.uri().path().trim_start_matches('/').parse::<u32>() else {
            return error(StatusCode::NOT_FOUND);
        };
        let Ok(mut playback) = self.0.lock() else {
            return error(StatusCode::INTERNAL_SERVER_ERROR);
        };
        let Some((current_id, file, mime)) = playback.current.as_mut() else {
            return error(StatusCode::NOT_FOUND);
        };
        if *current_id != id {
            return error(StatusCode::NOT_FOUND);
        }
        let Ok(length) = file.metadata().map(|m| m.len()) else {
            return error(StatusCode::INTERNAL_SERVER_ERROR);
        };
        let range = request.headers().get("range").and_then(|v| v.to_str().ok());
        let Some((start, end)) = playback_range(range, length) else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header("Content-Range", format!("bytes */{length}"))
                .body(Vec::new())
                .unwrap();
        };
        let count = end - start + 1;
        let mut bytes = Vec::new();
        if request.method() != Method::HEAD {
            if file
                .seek(SeekFrom::Start(start))
                .and_then(|_| file.take(count).read_to_end(&mut bytes))
                .is_err()
            {
                return error(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
        Response::builder()
            .status(if request.method() == Method::HEAD {
                StatusCode::OK
            } else {
                StatusCode::PARTIAL_CONTENT
            })
            .header("Content-Type", mime.as_str())
            .header("Accept-Ranges", "bytes")
            .header("Content-Range", format!("bytes {start}-{end}/{length}"))
            .header(
                "Content-Length",
                if request.method() == Method::HEAD {
                    length
                } else {
                    count
                },
            )
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(bytes)
            .unwrap()
    }
}

fn playback_range(header: Option<&str>, length: u64) -> Option<(u64, u64)> {
    if length == 0 {
        return None;
    }
    let (start, end) = if let Some(header) = header {
        let (start, end) = header.strip_prefix("bytes=")?.split_once('-')?;
        if start.is_empty() {
            let suffix = end.parse::<u64>().ok()?;
            if suffix == 0 {
                return None;
            }
            (length.saturating_sub(suffix), length - 1)
        } else {
            (
                start.parse::<u64>().ok()?,
                if end.is_empty() {
                    length - 1
                } else {
                    end.parse::<u64>().ok()?.min(length - 1)
                },
            )
        }
    } else {
        (0, length - 1)
    };
    if start >= length || end < start {
        return None;
    }
    Some((
        start,
        end.min(start.saturating_add(PLAYBACK_CHUNK_BYTES - 1)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_save_can_be_retried_without_losing_bytes_or_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "webm").unwrap();
        store.append(id, 0, b"first").unwrap();
        store.append(id, 0, b"first").unwrap(); // Lost acknowledgement.
        store.append(id, 5, b"second").unwrap();
        store.seal(id).unwrap();
        assert!(store
            .save(id, &root.path().join("missing"), "test.webm")
            .is_err());
        assert!(store.has_pending());
        fs::write(root.path().join("test.webm"), b"original").unwrap();
        let name = store.save(id, root.path(), "test.webm").unwrap();
        assert_eq!(name, "test_1.webm");
        assert_eq!(
            fs::read(root.path().join("test.webm")).unwrap(),
            b"original"
        );
        assert_eq!(fs::read(root.path().join(&name)).unwrap(), b"firstsecond");
        assert_eq!(store.save(id, root.path(), "test.webm").unwrap(), name);
        assert!(!store.has_pending());
    }

    #[test]
    fn rejects_parallel_sessions_bad_offsets_oversized_chunks_and_path_escapes() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "mp3").unwrap();
        assert!(store.begin(root.path(), "mp3").is_err());
        assert!(store.append(id, 1, b"x").is_err());
        assert!(store.append(id, 0, &vec![0; MAX_CHUNK_BYTES + 1]).is_err());
        for name in ["../a.mp3", "C:\\a.mp3", "a:stream.mp3", "a/b.mp3", "a.mp3."] {
            assert!(recording_path(root.path(), name).is_err(), "{name}");
        }
        store.discard(id).unwrap();
        assert!(store.begin(root.path(), "webm").is_ok());
    }

    #[test]
    fn recording_size_limit_does_not_erase_existing_data() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "mp3").unwrap();
        store.0.lock().unwrap().pending(id).unwrap().length = MAX_RECORDING_BYTES;
        assert!(store.append(id, MAX_RECORDING_BYTES, b"x").is_err());
        assert!(store.has_pending());
    }

    #[test]
    fn playback_reads_bounded_ranges_and_rejects_invalid_or_stale_requests() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.mp3");
        let file = File::create(&path).unwrap();
        file.set_len(3 * PLAYBACK_CHUNK_BYTES).unwrap();
        let store = PlaybackStore::default();
        let id = store.open(root.path(), "test.mp3").unwrap();
        let request = Request::builder()
            .uri(format!("http://recording.localhost/{id}"))
            .header("Range", "bytes=1048576-")
            .body(Vec::new())
            .unwrap();
        let response = store.respond(&request);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body().len(), PLAYBACK_CHUNK_BYTES as usize);
        assert_eq!(
            response.headers()["content-range"],
            "bytes 1048576-2097151/3145728"
        );
        assert_eq!(playback_range(Some("bytes=-10"), 100), Some((90, 99)));
        assert_eq!(playback_range(Some("bytes=100-"), 100), None);
        assert_eq!(playback_range(Some("bytes=0-1,3-4"), 100), None);
        let full = Request::builder()
            .uri(format!("http://recording.localhost/{id}"))
            .body(Vec::new())
            .unwrap();
        assert_eq!(
            store.respond(&full).body().len(),
            PLAYBACK_CHUNK_BYTES as usize
        );
        store.close();
        assert_eq!(store.respond(&request).status(), StatusCode::NOT_FOUND);
    }
}
