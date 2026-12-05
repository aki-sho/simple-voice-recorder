use crate::{
    audio_format, data_protection, export_file, mp3,
    protected_recording::{encode_block, ProtectedRecording, MAX_PROTECTED_BLOCKS},
    settings::atomic_write,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use tauri::http::{Method, Request, Response, StatusCode};

pub const MAX_CHUNK_BYTES: usize = 256 * 1024;
pub const MAX_RECORDING_BYTES: u64 = 1024 * 1024 * 1024;
const PLAYBACK_CHUNK_BYTES: u64 = 1024 * 1024;
const CHECKPOINT_PURPOSE: &[u8] = b"Simple Voice Recorder: recording checkpoint v1";
const RECEIPT_PURPOSE: &[u8] = b"Simple Voice Recorder: recording receipt v1";

pub fn recording_path(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
        || name.contains([':', '\\', '/', '\0'])
        || name
            .chars()
            .any(|c| c.is_control() || "<>\"|?*".contains(c))
        || ["CON", "PRN", "AUX", "NUL", "COM", "LPT"]
            .iter()
            .any(|device| {
                let stem = name
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_ascii_uppercase();
                stem == *device
                    || (matches!(*device, "COM" | "LPT")
                        && stem.strip_prefix(device).is_some_and(|suffix| {
                            suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                                || matches!(suffix, "¹" | "²" | "³")
                        }))
            })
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
    last_saved: Option<(u32, SavedRecording)>,
    recovery_folder: Option<(u32, PathBuf)>,
}

struct PendingRecording {
    id: u32,
    format: String,
    path: PathBuf,
    recovery_problem: Option<String>,
    recovered: bool,
    trimmed_bytes: u64,
    data_hash: Sha256,
    length: u64,
    committed_bytes: Option<u64>,
    protected_blocks: usize,
    sealed: bool,
    native_mp3: Option<Mp3Capture>,
    export: Option<ExportIntent>,
    export_notice: Option<String>,
}

struct Mp3Capture {
    worker: Option<mp3::Worker>,
    input_bytes: u64,
    staged: Option<(u64, Vec<u8>)>,
}

impl Mp3Capture {
    fn encode(&mut self, pcm: Option<&[u8]>, end: u64) -> Result<(), String> {
        if self.staged.is_some() {
            return Ok(());
        }
        let Some(worker) = &self.worker else {
            return if pcm.is_none() {
                Ok(())
            } else {
                Err("mp3_encoder_interrupted".into())
            };
        };
        let encoded = worker.process(pcm);
        if pcm.is_none() || encoded.is_err() {
            self.worker = None;
        }
        let encoded = encoded.map_err(|error| format!("mp3_encoder_interrupted: {error}"))?;
        self.staged = Some((end, encoded));
        Ok(())
    }

    fn checkpoint(&mut self, pending: &mut PendingRecording, end: u64) -> Result<(), String> {
        if let Some((staged_end, bytes)) = &self.staged {
            if *staged_end != end {
                return Err("Retry the same MP3 input before sending more audio.".into());
            }
            if !bytes.is_empty() {
                write_chunk(pending, pending.length, bytes, write_checkpoint)?;
            }
            self.input_bytes = end;
            self.staged = None;
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
struct Checkpoint {
    length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    committed_bytes: Option<u64>,
    sealed: bool,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    trimmed_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    export: Option<ExportIntent>,
}

#[derive(Clone, Deserialize, Serialize)]
struct ExportIntent {
    folder: PathBuf,
    staging_name: String,
    destination_name: String,
    identity: export_file::FileIdentity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SavePhase {
    StagingReleased,
    OutputRenamed,
    RecoveryAudioRemoved,
}

impl PendingRecording {
    fn set_export(&mut self, export: Option<ExportIntent>) -> Result<(), String> {
        write_checkpoint(
            &self.path,
            &Checkpoint {
                length: self.length,
                committed_bytes: self.committed_bytes,
                sealed: self.sealed,
                sha256: Some(format!("{:x}", self.data_hash.clone().finalize())),
                trimmed_bytes: self.trimmed_bytes,
                export: export.clone(),
            },
        )?;
        self.export = export;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    id: u32,
    format: String,
    length: u64,
    interrupted: bool,
    trimmed_bytes: u64,
    problem: Option<String>,
    notice: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct SavedRecording {
    pub name: String,
    pub warning: Option<String>,
}

fn checkpoint_path(path: &Path) -> PathBuf {
    path.with_extension(format!(
        "{}.json",
        path.extension().unwrap_or_default().to_string_lossy()
    ))
}

fn write_checkpoint(path: &Path, checkpoint: &Checkpoint) -> Result<(), String> {
    let data = serde_json::to_vec(checkpoint).map_err(|e| e.to_string())?;
    let data = data_protection::encode(
        &data,
        CHECKPOINT_PURPOSE,
        data_protection::STORE_DATA || checkpoint.committed_bytes.is_some(),
    )
    .map_err(|e| format!("Could not protect the recording checkpoint: {e}"))?;
    atomic_write(&checkpoint_path(path), &data).map_err(|e| {
        format!("Could not checkpoint the recording. Check the available disk space: {e}")
    })
}

fn read_checkpoint(path: &Path) -> Result<Option<(Checkpoint, bool)>, String> {
    let metadata = match fs::read(checkpoint_path(path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let protected = data_protection::is_protected(&metadata);
    let metadata = data_protection::decode(&metadata, CHECKPOINT_PURPOSE)
        .map_err(|e| format!("Could not read the protected recording checkpoint: {e}"))?;
    let checkpoint = serde_json::from_slice(&metadata).map_err(|e| e.to_string())?;
    Ok(Some((checkpoint, protected)))
}

fn open_temporary(path: &Path, write: bool) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    OpenOptions::new().read(true).write(write).open(path)
}

fn remove_temporary(path: &Path) -> Result<(), String> {
    // Remove the audio first so a failed cleanup cannot hide an existing recording.
    remove_recording_file(path)?;
    remove_recording_file(&checkpoint_path(path))
}

fn remove_recording_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove temporary recording data: {e}")),
    }
}

fn receipt_path(root: &Path, file: &Path) -> PathBuf {
    let key = Sha256::digest(file.as_os_str().as_encoded_bytes());
    root.join("RecordingReceipts").join(format!("{key:x}"))
}

trait RecordingReader: Read + Seek {}
impl<T: Read + Seek> RecordingReader for T {}

fn open_audio(
    file: File,
    committed_bytes: Option<u64>,
    length: u64,
) -> io::Result<Box<dyn RecordingReader>> {
    match committed_bytes {
        Some(bytes) => Ok(Box::new(ProtectedRecording::open(file, bytes, length)?)),
        None => Ok(Box::new(file)),
    }
}

fn hash_prefix(file: &mut (impl Read + Seek), length: u64) -> io::Result<Sha256> {
    file.rewind()?;
    let mut hash = Sha256::new();
    if io::copy(&mut file.take(length), &mut hash)? != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(hash)
}

fn fingerprint(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    Ok(format!("{:x}", hash_prefix(&mut file, length)?.finalize()))
}

fn matches_recording(file: &mut File, pending: &PendingRecording) -> io::Result<bool> {
    Ok(file.metadata()?.len() == pending.length
        && hash_prefix(file, pending.length)?.finalize() == pending.data_hash.clone().finalize())
}

fn finish_export(
    pending: &PendingRecording,
    destination: &Path,
    on_phase: impl FnOnce(SavePhase),
) -> Result<(), String> {
    let root = pending
        .path
        .parent()
        .ok_or("Missing recording data directory")?;
    let receipt = receipt_path(root, destination);
    let hash = format!("{:x}", pending.data_hash.clone().finalize());
    let bytes = data_protection::encode(
        format!("{}:{hash}", pending.length).as_bytes(),
        RECEIPT_PURPOSE,
        data_protection::STORE_DATA,
    )
    .map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("RecordingReceipts"))
        .and_then(|_| atomic_write(&receipt, &bytes))
        .map_err(|e| {
            format!(
                "The output exists, but its ownership could not be registered. Retry saving: {e}"
            )
        })?;
    remove_recording_file(&pending.path)?;
    on_phase(SavePhase::RecoveryAudioRemoved);
    remove_recording_file(&checkpoint_path(&pending.path))
}

fn clean_finished_checkpoint(path: &Path, format: &str) -> Result<(), String> {
    // A process may have stopped between removing the original audio and its checkpoint.
    // Keep any orphaned checkpoint unless the destination and existing receipt prove completion.
    let Some((checkpoint, protected)) = read_checkpoint(path)? else {
        return Ok(());
    };
    if !checkpoint.sealed
        || (checkpoint.committed_bytes.is_some() && !protected)
        || !(1..=MAX_RECORDING_BYTES).contains(&checkpoint.length)
    {
        return Ok(());
    }
    let (Some(intent), Some(hash)) = (checkpoint.export, checkpoint.sha256) else {
        return Ok(());
    };
    let destination = recording_path(&intent.folder, &intent.destination_name)?;
    if !intent.folder.is_absolute()
        || destination.extension().and_then(|s| s.to_str()) != Some(format)
    {
        return Ok(());
    }
    let receipt = receipt_path(
        path.parent().ok_or("Missing recording data directory")?,
        &destination,
    );
    if read_receipt(&receipt).ok().as_deref()
        != Some(format!("{}:{hash}", checkpoint.length).as_str())
    {
        return Ok(());
    }
    if let Some(mut file) =
        export_file::open_candidate(&destination, false).map_err(|e| e.to_string())?
    {
        if export_file::identity(&file).map_err(|e| e.to_string())? == intent.identity
            && file.metadata().map_err(|e| e.to_string())?.len() == checkpoint.length
            && format!(
                "{:x}",
                hash_prefix(&mut file, checkpoint.length)
                    .map_err(|e| e.to_string())?
                    .finalize()
            ) == hash
        {
            remove_recording_file(&checkpoint_path(path))?;
        }
    }
    Ok(())
}

fn reconcile_export(
    pending: &mut PendingRecording,
    on_phase: impl FnOnce(SavePhase),
) -> Result<Option<SavedRecording>, String> {
    let Some(intent) = &pending.export else {
        return Ok(None);
    };
    let valid_stage_name = intent
        .staging_name
        .strip_prefix(export_file::STAGING_PREFIX)
        .is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    if !pending.sealed || !intent.folder.is_absolute() || !valid_stage_name {
        return Err(
            "The interrupted save record is invalid. The original audio was retained.".into(),
        );
    }
    let destination = recording_path(&intent.folder, &intent.destination_name)?;
    if destination.extension().and_then(|s| s.to_str()) != Some(pending.format.as_str()) {
        return Err("The interrupted save record has an invalid file format.".into());
    }
    let committed = export_file::open_candidate(&destination, false).map_err(|e| e.to_string())?;
    let committed = match committed {
        Some(file)
            if export_file::identity(&file).map_err(|e| e.to_string())? == intent.identity =>
        {
            Some(file)
        }
        _ => None,
    };
    let path = intent.folder.join(&intent.staging_name);
    if let Some(mut staged) = export_file::open_candidate(&path, true).map_err(|e| e.to_string())? {
        if export_file::identity(&staged).map_err(|e| e.to_string())? == intent.identity {
            if !matches_recording(&mut staged, pending).map_err(|e| e.to_string())? {
                return Err(
                    "The interrupted staging file changed. Both files were retained.".into(),
                );
            }
            export_file::remove_staging(&path, staged)
                .map_err(|e| format!("Could not remove the interrupted export: {e}"))?;
        }
    }
    if let Some(mut file) = committed {
        if !matches_recording(&mut file, pending).map_err(|e| e.to_string())? {
            return Err("The saved recording changed. The original audio was retained.".into());
        }
        // Hold the checked output open while recording ownership and deleting recovery data.
        finish_export(pending, &destination, on_phase)?;
        return Ok(Some(SavedRecording {
            name: intent.destination_name.clone(),
            warning: None,
        }));
    }
    pending.set_export(None)?;
    Ok(None)
}

pub fn has_receipt(root: &Path, file: &Path) -> bool {
    read_receipt(&receipt_path(root, file)).is_ok_and(|value| {
        value.split_once(':').is_some_and(|(size, _)| {
            size.parse::<u64>().ok() == fs::metadata(file).ok().map(|meta| meta.len())
        })
    })
}

fn read_receipt(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let text = data_protection::decode(&bytes, RECEIPT_PURPOSE)?;
    String::from_utf8(text.into_owned()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn delete_owned(root: &Path, folder: &Path, name: &str) -> Result<(), String> {
    let file = existing_recording(folder, name)?;
    let receipt = receipt_path(root, &file);
    let expected = read_receipt(&receipt).map_err(|_| {
        "This file was not recorded by this installation. Use File Explorer to delete it."
    })?;
    let size = fs::metadata(&file).map_err(|e| e.to_string())?.len();
    let hash = fingerprint(&file).map_err(|e| e.to_string())?;
    if expected != format!("{size}:{hash}") {
        return Err(
            "This recording was modified or replaced. Use File Explorer to delete it.".into(),
        );
    }
    fs::remove_file(file).map_err(|e| format!("Could not delete the recording: {e}"))?;
    fs::remove_file(receipt).map_err(|e| {
        format!("The recording was deleted, but its receipt could not be removed: {e}")
    })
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
    pub fn select_recovery_folder(&self, id: u32, folder: PathBuf) -> Result<(), String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        if !store.pending(id)?.recovered {
            return Err(
                "A temporary destination is only available for a recovered recording.".into(),
            );
        }
        store.recovery_folder = Some((id, folder));
        Ok(())
    }

    pub fn recovery_folder(&self, id: u32) -> Result<Option<PathBuf>, String> {
        let store = self.0.lock().map_err(|e| e.to_string())?;
        Ok(store
            .recovery_folder
            .as_ref()
            .filter(|(chosen_id, _)| *chosen_id == id)
            .map(|(_, folder)| folder.clone()))
    }

    pub fn restore(&self, root: &Path) -> Result<(), String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        for format in ["webm", "mp3"] {
            let path = root.join(format!("pending-recording.{format}"));
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if let Err(error) = clean_finished_checkpoint(&path, format) {
                        eprintln!("Could not clear the completed recording checkpoint: {error}");
                    }
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            }
            if store.pending.is_some() {
                return Err("Multiple temporary recordings were found. Keep both files and inspect the data folder.".into());
            }
            let mut length = 0;
            let mut committed_bytes = None;
            let mut sealed = false;
            let mut trimmed_bytes = 0;
            let mut data_hash = Sha256::new();
            let mut export = None;
            let result = (|| -> Result<(), String> {
                let file = open_temporary(&path, false).map_err(|e| e.to_string())?;
                let (checkpoint, protected) =
                    read_checkpoint(&path)?.ok_or("No recording checkpoint was found.")?;
                length = checkpoint.length;
                committed_bytes = checkpoint.committed_bytes;
                let file_length = file.metadata().map_err(|e| e.to_string())?.len();
                if length == 0
                    || length > MAX_RECORDING_BYTES
                    || file_length < committed_bytes.unwrap_or(length)
                    || (committed_bytes.is_some() && (!protected || checkpoint.sha256.is_none()))
                {
                    return Err("No complete checkpointed recording data is available.".into());
                }
                let mut file = open_audio(file, committed_bytes, length)
                    .map_err(|e| format!("Could not read the temporary recording: {e}"))?;
                data_hash = hash_prefix(&mut file, length).map_err(|e| e.to_string())?;
                if let Some(expected) = checkpoint.sha256 {
                    if expected != format!("{:x}", data_hash.clone().finalize()) {
                        return Err(
                            "The recording checksum does not match its last saved checkpoint."
                                .into(),
                        );
                    }
                }
                let valid =
                    audio_format::complete_prefix(&mut file, length, format, !checkpoint.sealed)?;
                if valid != length {
                    data_hash = hash_prefix(&mut file, valid).map_err(|e| e.to_string())?;
                }
                let logical_length = if committed_bytes.is_some() {
                    length
                } else {
                    file_length
                };
                trimmed_bytes = (logical_length - valid).max(checkpoint.trimmed_bytes);
                length = valid;
                sealed = checkpoint.sealed;
                export = checkpoint.export;
                Ok(())
            })();
            store.next_id = 1;
            let mut pending = PendingRecording {
                id: 1,
                format: format.into(),
                path,
                length,
                committed_bytes,
                protected_blocks: 0,
                native_mp3: None,
                sealed,
                recovered: true,
                trimmed_bytes,
                data_hash,
                recovery_problem: result.err(),
                export,
                export_notice: None,
            };
            if pending.recovery_problem.is_none() {
                match reconcile_export(&mut pending, |_| {}) {
                    Ok(Some(saved)) => {
                        store.last_saved = Some((pending.id, saved));
                        continue;
                    }
                    Ok(None) => {}
                    Err(error) => pending.export_notice = Some(error),
                }
            }
            store.pending = Some(pending);
        }
        Ok(())
    }

    pub fn recovery(&self) -> Result<Option<Recovery>, String> {
        let store = self.0.lock().map_err(|e| e.to_string())?;
        Ok(store.pending.as_ref().map(|pending| Recovery {
            id: pending.id,
            format: pending.format.clone(),
            length: pending.length,
            interrupted: !pending.sealed,
            trimmed_bytes: pending.trimmed_bytes,
            problem: pending.recovery_problem.clone(),
            notice: pending.export_notice.clone(),
        }))
    }

    #[cfg(test)]
    fn begin(&self, root: &Path, format: &str) -> Result<u32, String> {
        self.begin_with(root, format, false)
    }

    pub fn begin_capture(&self, root: &Path, format: &str) -> Result<u32, String> {
        self.begin_with(root, format, format == "mp3")
    }

    fn begin_with(&self, root: &Path, format: &str, use_native_mp3: bool) -> Result<u32, String> {
        if !matches!(format, "mp3" | "webm") {
            return Err("保存形式が正しくありません。".into());
        }
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        if store.pending.is_some() {
            return Err("未保存の録音を保存または破棄してください。".into());
        }
        let native_mp3 = if use_native_mp3 {
            Some(Mp3Capture {
                worker: Some(mp3::Worker::start()?),
                input_bytes: 0,
                staged: None,
            })
        } else {
            None
        };
        let id = store
            .next_id
            .checked_add(1)
            .ok_or("録音回数の上限に達しました。アプリを再起動してください。")?;
        let path = root.join(format!("pending-recording.{format}"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("録音の一時ファイルを作成できませんでした: {e}"))?;
        drop(file);
        let initial = Checkpoint {
            length: 0,
            committed_bytes: data_protection::STORE_DATA.then_some(0),
            sealed: false,
            sha256: None,
            trimmed_bytes: 0,
            export: None,
        };
        if let Err(error) = write_checkpoint(&path, &initial) {
            remove_temporary(&path)?;
            return Err(error);
        }
        store.next_id = id;
        store.recovery_folder = None;
        store.pending = Some(PendingRecording {
            id,
            format: format.into(),
            path,
            length: 0,
            committed_bytes: initial.committed_bytes,
            protected_blocks: 0,
            native_mp3,
            export: None,
            export_notice: None,
            sealed: false,
            recovery_problem: None,
            recovered: false,
            trimmed_bytes: 0,
            data_hash: Sha256::new(),
        });
        Ok(id)
    }

    pub fn append(&self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        if data.is_empty() || data.len() > MAX_CHUNK_BYTES {
            return Err("録音データの転送サイズが正しくありません。".into());
        }
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        let pending = store.pending(id)?;
        if let Some(mut capture) = pending.native_mp3.take() {
            let result = (|| {
                let end = offset
                    .checked_add(data.len() as u64)
                    .ok_or("Invalid MP3 input length.")?;
                if end <= capture.input_bytes {
                    return Ok(());
                }
                if pending.sealed
                    || offset != capture.input_bytes
                    || !data.len().is_multiple_of(2)
                    || end > MAX_RECORDING_BYTES * 6
                {
                    return Err("Invalid MP3 input position or length.".into());
                }
                capture.encode(Some(data), end)?;
                capture.checkpoint(pending, end)
            })();
            pending.native_mp3 = Some(capture);
            return result;
        }
        write_chunk(pending, offset, data, write_checkpoint)
    }

    #[cfg(test)]
    fn append_with_checkpoint(
        &self,
        id: u32,
        offset: u64,
        data: &[u8],
        checkpoint: impl FnOnce(&Path, &Checkpoint) -> Result<(), String>,
    ) -> Result<(), String> {
        if data.is_empty() || data.len() > MAX_CHUNK_BYTES {
            return Err("録音データの転送サイズが正しくありません。".into());
        }
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        let pending = store.pending(id)?;
        write_chunk(pending, offset, data, checkpoint)
    }
}

fn write_chunk(
    pending: &mut PendingRecording,
    offset: u64,
    data: &[u8],
    checkpoint: impl FnOnce(&Path, &Checkpoint) -> Result<(), String>,
) -> Result<(), String> {
    let end = offset
        .checked_add(data.len() as u64)
        .ok_or("録音サイズが大きすぎます。")?;
    if pending.recovered || pending.recovery_problem.is_some() {
        return Err("Save or discard the recovered recording before starting a new one.".into());
    }
    // A retried request whose acknowledgement was lost must not append twice.
    if end <= pending.length {
        return Ok(());
    }
    if pending.sealed || offset != pending.length || end > MAX_RECORDING_BYTES {
        return Err("録音の順序またはサイズが正しくありません（上限1 GiB）。".into());
    }
    let mut file = open_temporary(&pending.path, true).map_err(|e| e.to_string())?;
    let block;
    let bytes = if pending.committed_bytes.is_some() {
        if pending.protected_blocks >= MAX_PROTECTED_BLOCKS {
            return Err(
                "録音データの分割数が上限に達しました。録音を停止して保存してください。".into(),
            );
        }
        block = encode_block(offset, data)
            .map_err(|e| format!("Could not protect recording data: {e}"))?;
        block.as_slice()
    } else {
        data
    };
    let disk_offset = pending.committed_bytes.unwrap_or(offset);
    let committed_bytes = pending
        .committed_bytes
        .map(|_| disk_offset + bytes.len() as u64);
    // Overwrite any partial write left by a previous failed request.
    file.set_len(disk_offset)
        .and_then(|_| file.seek(SeekFrom::Start(disk_offset)))
        .and_then(|_| file.write_all(bytes))
        .and_then(|_| file.sync_data())
        .map_err(|e| {
            format!("録音の一時保存に失敗しました。空き容量を確認して再保存してください: {e}")
        })?;
    let mut hash = pending.data_hash.clone();
    hash.update(data);
    checkpoint(
        &pending.path,
        &Checkpoint {
            length: end,
            committed_bytes,
            sealed: false,
            sha256: Some(format!("{:x}", hash.clone().finalize())),
            trimmed_bytes: 0,
            export: None,
        },
    )?;
    pending.data_hash = hash;
    pending.length = end;
    pending.committed_bytes = committed_bytes;
    pending.protected_blocks += usize::from(committed_bytes.is_some());
    Ok(())
}

impl RecordingStore {
    pub fn seal(&self, id: u32) -> Result<(), String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        let pending = store.pending(id)?;
        if let Some(mut capture) = pending.native_mp3.take() {
            let end = capture.input_bytes;
            let result = capture
                .encode(None, end)
                .and_then(|_| capture.checkpoint(pending, end));
            pending.native_mp3 = Some(capture);
            result?;
        }
        if pending.length == 0 {
            return Err("録音データが空です。録音を破棄して録り直してください。".into());
        }
        if let Some(problem) = &pending.recovery_problem {
            return Err(problem.clone());
        }
        if pending.sealed {
            return Ok(());
        }
        let file = open_temporary(&pending.path, false).map_err(|e| e.to_string())?;
        let mut file =
            open_audio(file, pending.committed_bytes, pending.length).map_err(|e| e.to_string())?;
        audio_format::validate(&mut file, pending.length, &pending.format)?;
        // Preserve the original tail until the destination has been committed.
        write_checkpoint(
            &pending.path,
            &Checkpoint {
                length: pending.length,
                committed_bytes: pending.committed_bytes,
                sealed: true,
                sha256: Some(format!("{:x}", pending.data_hash.clone().finalize())),
                trimmed_bytes: pending.trimmed_bytes,
                export: None,
            },
        )?;
        pending.sealed = true;
        Ok(())
    }

    pub fn save(&self, id: u32, folder: &Path, name: &str) -> Result<SavedRecording, String> {
        self.save_with_copy(id, folder, name, |source, destination| {
            io::copy(source, destination)
        })
    }

    fn save_with_copy(
        &self,
        id: u32,
        folder: &Path,
        name: &str,
        copy: impl FnOnce(&mut dyn Read, &mut File) -> io::Result<u64>,
    ) -> Result<SavedRecording, String> {
        self.save_with_phases(id, folder, name, copy, |_| {})
    }

    fn save_with_phases(
        &self,
        id: u32,
        folder: &Path,
        name: &str,
        copy: impl FnOnce(&mut dyn Read, &mut File) -> io::Result<u64>,
        mut on_phase: impl FnMut(SavePhase),
    ) -> Result<SavedRecording, String> {
        let mut store = self.0.lock().map_err(|e| e.to_string())?;
        if let Some((saved_id, saved_name)) = &store.last_saved {
            if *saved_id == id {
                return Ok(saved_name.clone());
            }
        }
        let pending = store.pending(id)?;
        if let Some(problem) = &pending.recovery_problem {
            return Err(problem.clone());
        }
        if let Some(saved) = reconcile_export(pending, &mut on_phase)? {
            store.pending = None;
            store.last_saved = Some((id, saved.clone()));
            return Ok(saved);
        }
        let folder = folder.canonicalize().map_err(|e| e.to_string())?;
        let destination = recording_path(&folder, name)?;
        if destination.extension().and_then(|s| s.to_str()) != Some(pending.format.as_str())
            || !pending.sealed
        {
            return Err("録音の保存準備が完了していません。".into());
        }
        // Stage on the destination volume so the final move never exposes a partial recording.
        let mut staged = export_file::stage(&folder)
            .map_err(|e| format!("保存先に一時ファイルを作成できませんでした: {e}"))?;
        let file = open_temporary(&pending.path, false).map_err(|e| e.to_string())?;
        let file =
            open_audio(file, pending.committed_bytes, pending.length).map_err(|e| e.to_string())?;
        let copied = copy(&mut file.take(pending.length), staged.as_file_mut())
            .map_err(|e| format!("録音を保存できませんでした: {e}"))?;
        if copied != pending.length {
            return Err("録音の一時ファイルが途中で切れています。".into());
        }
        staged
            .as_file()
            .sync_all()
            .map_err(|e| format!("録音を保存できませんでした: {e}"))?;
        if !matches_recording(staged.as_file_mut(), pending).map_err(|e| e.to_string())? {
            return Err("The recording failed its checksum check. The original temporary file was retained.".into());
        }
        let identity = export_file::identity(staged.as_file())
            .map_err(|e| format!("The save destination did not supply a file identity: {e}"))?;
        let staging_name = staged
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Invalid staging file name")?
            .to_string();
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
            // Commit the recovery record before exposing the staging file or renaming it.
            pending.set_export(Some(ExportIntent {
                folder: folder.clone(),
                staging_name: staging_name.clone(),
                destination_name: saved_name.clone(),
                identity: identity.clone(),
            }))?;
            export_file::delete_on_close(staged.as_file(), false)
                .map_err(|e| format!("録音を確定できませんでした。再保存できます: {e}"))?;
            on_phase(SavePhase::StagingReleased);
            match staged.persist_noclobber(folder.join(&saved_name)) {
                Ok(file) => {
                    drop(file);
                    on_phase(SavePhase::OutputRenamed);
                    let saved = reconcile_export(pending, &mut on_phase)?
                        .ok_or("The output was moved before it could be verified. The original audio was retained.")?;
                    store.pending = None;
                    store.last_saved = Some((id, saved.clone()));
                    return Ok(saved);
                }
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    staged = error.file;
                    export_file::delete_on_close(staged.as_file(), true)
                        .map_err(|e| e.to_string())?;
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
        let pending = store.pending(id)?;
        if reconcile_export(pending, |_| {})?.is_none() {
            remove_temporary(&pending.path)?;
        }
        store.pending = None;
        store.recovery_folder = None;
        Ok(())
    }

    pub fn busy(&self) -> bool {
        self.0.try_lock().is_err()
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
        if request.method() != Method::HEAD
            && (file
                .seek(SeekFrom::Start(start))
                .and_then(|_| file.take(count).read_to_end(&mut bytes))
                .is_err()
                || bytes.len() as u64 != count)
        {
            return error(StatusCode::INTERNAL_SERVER_ERROR);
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
    #[cfg(windows)]
    use std::io::BufRead;

    #[cfg(windows)]
    fn tone(start: usize, count: usize) -> Vec<u8> {
        (start..start + count)
            .flat_map(|i| {
                let value =
                    (8000.0 * (std::f64::consts::TAU * i as f64 * 440.0 / 48000.0).sin()) as i16;
                value.to_le_bytes()
            })
            .collect()
    }

    #[cfg(windows)]
    fn check_native_frames(encoded: &[u8]) {
        assert_eq!(encoded.len() % 384, 0);
        assert!(!encoded.is_empty());
        for frame in encoded.chunks_exact(384) {
            // MPEG-1 Layer III, 128 kbps, 48 kHz, mono and no padded byte.
            assert_eq!(&frame[..2], &[0xff, 0xfb]);
            assert_eq!(frame[2] & 0xfe, 0x94);
            assert_eq!(frame[3] >> 6, 3);
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_mp3_stream_preserves_quality_and_survives_save_retry() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let store = RecordingStore::default();
        let id = store.begin_capture(path, "mp3").unwrap();
        let seconds = std::env::var("SVR_MP3_TEST_SECONDS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(3);
        let started = std::time::Instant::now();
        let samples = seconds * 48000;
        for start in (0..samples).step_by(12000) {
            let pcm = tone(start, (samples - start).min(12000));
            if start == 24000 {
                let recording = path.join("pending-recording.mp3");
                let parked = path.join("parked");
                fs::rename(&recording, &parked).unwrap();
                assert!(store.append(id, (start * 2) as u64, &pcm).is_err());
                fs::rename(&parked, &recording).unwrap();
            }
            store.append(id, (start * 2) as u64, &pcm).unwrap();
            store.append(id, (start * 2) as u64, &pcm).unwrap();
        }
        store.seal(id).unwrap();
        assert!(store.save(id, &path.join("missing"), "tone.mp3").is_err());
        assert!(store
            .save_with_copy(id, path, "tone.mp3", |source, destination| {
                io::copy(&mut source.take(384), destination)?;
                Err(io::ErrorKind::StorageFull.into())
            })
            .is_err());
        let saved = store.save(id, path, "tone.mp3").unwrap();
        let encoded = fs::read(path.join(saved.name)).unwrap();
        check_native_frames(&encoded);
        let duration = (encoded.len() / 384) as f64 * 0.024;
        assert!(
            (duration - seconds as f64).abs() < 0.12,
            "duration {duration}"
        );
        println!(
            "native MP3 input {seconds}s, output {duration:.3}s, {} bytes, elapsed {:.3}s",
            encoded.len(),
            started.elapsed().as_secs_f64()
        );
        if let Some(output) = std::env::var_os("SVR_MP3_TEST_OUTPUT") {
            fs::write(output, encoded).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_mp3_short_clip_can_be_drained() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let store = RecordingStore::default();
        let id = store.begin_capture(path, "mp3").unwrap();
        store.append(id, 0, &tone(0, 480)).unwrap();
        store.seal(id).unwrap();
        store.save(id, path, "short.mp3").unwrap();
        check_native_frames(&fs::read(path.join("short.mp3")).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn native_mp3_writer_child() {
        let Some(path) = std::env::var_os("SVR_MP3_TEST_CRASH_DIRECTORY").map(PathBuf::from) else {
            return;
        };
        let store = RecordingStore::default();
        let id = store.begin_capture(&path, "mp3").unwrap();
        for start in (0..144000).step_by(12000) {
            store
                .append(id, (start * 2) as u64, &tone(start, 12000))
                .unwrap();
        }
        fs::write(path.join("ready"), []).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(25));
    }

    #[cfg(windows)]
    #[test]
    fn native_mp3_recovers_the_committed_audio_after_kill() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "recordings::tests::native_mp3_writer_child"])
            .env("SVR_MP3_TEST_CRASH_DIRECTORY", path)
            .spawn()
            .unwrap();
        let ready = path.join("ready");
        for _ in 0..250 {
            if ready.is_file() || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let killed = child.kill();
        let exit = child.wait().unwrap();
        assert!(ready.is_file() && killed.is_ok() && !exit.success());
        let store = RecordingStore::default();
        store.restore(path).unwrap();
        let recovery = store.recovery().unwrap().unwrap();
        assert!(recovery.interrupted && recovery.problem.is_none());
        store.seal(recovery.id).unwrap();
        store.save(recovery.id, path, "recovered.mp3").unwrap();
        let recovered = fs::read(path.join("recovered.mp3")).unwrap();
        check_native_frames(&recovered);
        assert!(recovered.len() >= 44_000 && recovered.len() <= 48_000);
    }

    #[cfg(windows)]
    #[test]
    fn native_mp3_pcm_file() {
        let Some(directory) = std::env::var_os("SVR_MP3_TEST_PCM_DIRECTORY") else {
            return;
        };
        let directory = PathBuf::from(directory);
        let file = File::open(directory.join("input.pcm")).unwrap();
        let mut input = std::io::BufReader::with_capacity(24000, file);
        let store = RecordingStore::default();
        let id = store.begin_capture(&directory, "mp3").unwrap();
        let mut offset = 0;
        loop {
            let bytes = input.fill_buf().unwrap();
            if bytes.is_empty() {
                break;
            }
            let length = bytes.len();
            store.append(id, offset, bytes).unwrap();
            offset += length as u64;
            input.consume(length);
        }
        store.seal(id).unwrap();
        assert_eq!(
            store.save(id, &directory, "output.mp3").unwrap().name,
            "output.mp3"
        );
    }

    #[test]
    fn failed_save_can_be_retried_without_losing_bytes_or_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "webm").unwrap();
        let fixture = audio_format::webm_fixture();
        store.append(id, 0, &fixture[..10]).unwrap();
        store.append(id, 0, &fixture[..10]).unwrap(); // Lost acknowledgement.
        store.append(id, 10, &fixture[10..]).unwrap();
        store.seal(id).unwrap();
        assert!(store
            .save(id, &root.path().join("missing"), "test.webm")
            .is_err());
        assert!(store.has_pending());
        fs::write(root.path().join("test.webm"), b"original").unwrap();
        let name = store.save(id, root.path(), "test.webm").unwrap().name;
        assert_eq!(name, "test_1.webm");
        assert_eq!(
            fs::read(root.path().join("test.webm")).unwrap(),
            b"original"
        );
        assert_eq!(fs::read(root.path().join(&name)).unwrap(), fixture);
        assert_eq!(store.save(id, root.path(), "test.webm").unwrap().name, name);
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
    fn reopens_checkpoint_after_process_state_is_lost() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "webm").unwrap();
        let fixture = audio_format::webm_fixture();
        store.append(id, 0, &fixture).unwrap();
        drop(store);
        let restarted = RecordingStore::default();
        restarted.restore(root.path()).unwrap();
        let pending = restarted.recovery().unwrap().unwrap();
        assert!(pending.interrupted && pending.problem.is_none());
        restarted.seal(pending.id).unwrap();
        let name = restarted
            .save(pending.id, root.path(), "recovered.webm")
            .unwrap()
            .name;
        assert_eq!(fs::read(root.path().join(name)).unwrap(), fixture);
        assert!(!root.path().join("pending-recording.webm").exists());
    }

    #[test]
    fn truncated_or_mislabeled_data_is_preserved_and_cannot_be_published() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "webm").unwrap();
        let fixture = audio_format::webm_fixture();
        store.append(id, 0, &fixture[..fixture.len() - 1]).unwrap();
        assert!(store.seal(id).is_err());
        drop(store);
        let restarted = RecordingStore::default();
        restarted.restore(root.path()).unwrap();
        assert!(restarted.recovery().unwrap().unwrap().problem.is_some());
        assert!(root.path().join("pending-recording.webm").exists());
    }

    fn fixture(format: &str) -> Vec<u8> {
        if format == "mp3" {
            // MPEG-1 Layer III at 128 kbps, 48 kHz. The test needs frame boundaries.
            let mut frame = vec![0; 384];
            frame[..4].copy_from_slice(&[0xff, 0xfb, 0x94, 0xc4]);
            return frame;
        }
        let mut webm = audio_format::webm_fixture();
        webm[27] = 0xff; // Open-ended Cluster, as written by a live encoder.
        webm
    }

    #[test]
    fn checkpoint_writer_child() {
        let Some(root) = std::env::var_os("SVR_TEST_RECORDING_CHILD") else {
            return;
        };
        let root = PathBuf::from(root);
        let format = fs::read_to_string(root.join("format")).unwrap();
        let store = RecordingStore::default();
        let id = store.begin(&root, &format).unwrap();
        let complete = fs::read(root.join("test-source.bin")).unwrap();
        let mut offset = 0;
        for chunk in complete.chunks(MAX_CHUNK_BYTES) {
            store.append(id, offset, chunk).unwrap();
            offset += chunk.len() as u64;
        }
        let partial: &[u8] = if format == "webm" {
            &[0xa3, 0x85, 0x81]
        } else {
            &complete[..14]
        };
        store.append(id, complete.len() as u64, partial).unwrap();
        fs::write(root.join("ready"), []).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(25));
    }

    #[test]
    fn killed_writer_recovers_a_complete_prefix_in_both_formats() {
        for format in ["webm", "mp3"] {
            let root = tempfile::tempdir().unwrap();
            let data = root.path();
            let expected = match std::env::var_os("SVR_TEST_MEDIA_FIXTURES") {
                Some(directory) => {
                    fs::read(PathBuf::from(directory).join(format!("capture.{format}"))).unwrap()
                }
                None => fixture(format),
            };
            fs::write(data.join("format"), format).unwrap();
            fs::write(data.join("test-source.bin"), &expected).unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "recordings::tests::checkpoint_writer_child"])
                .env("SVR_TEST_RECORDING_CHILD", data)
                .spawn()
                .unwrap();
            for _ in 0..250 {
                if data.join("ready").is_file() || child.try_wait().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let killed = child.kill();
            let exit = child.wait().unwrap();
            assert!(
                data.join("ready").is_file(),
                "child failed to checkpoint {format}"
            );
            assert!(killed.is_ok() && !exit.success());
            let pending_path = data.join(format!("pending-recording.{format}"));
            let original = fs::read(&pending_path).unwrap();
            let store = RecordingStore::default();
            store.restore(data).unwrap();
            let recovered = store.recovery().unwrap().unwrap();
            assert!(recovered.interrupted && recovered.problem.is_none());
            assert!(recovered.trimmed_bytes > 0);
            assert_eq!(recovered.length, expected.len() as u64);
            store.seal(recovered.id).unwrap();
            assert_eq!(fs::read(&pending_path).unwrap(), original);
            let name = format!("restored.{format}");
            let removed = data.join("removed-destination");
            fs::create_dir(&removed).unwrap();
            fs::remove_dir(&removed).unwrap();
            assert!(store.save(recovered.id, &removed, &name).is_err());
            assert_eq!(fs::read(&pending_path).unwrap(), original);
            store.save(recovered.id, data, &name).unwrap();
            assert_eq!(fs::read(data.join(&name)).unwrap(), expected);
            assert!(!pending_path.exists() && !checkpoint_path(&pending_path).exists());
            assert!(!fs::read_dir(data).unwrap().any(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".recording-")
            }));
        }
    }

    #[test]
    fn disk_full_before_checkpoint_preserves_previous_bytes_for_retry() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let store = RecordingStore::default();
        let frame = fixture("mp3");
        let id = store.begin(root, "mp3").unwrap();
        store.append(id, 0, &frame).unwrap();
        let offset = frame.len() as u64;
        let result = store.append_with_checkpoint(id, offset, &frame, |_, _| {
            Err(io::Error::from(io::ErrorKind::StorageFull).to_string())
        });
        assert!(result.is_err());
        let restarted = RecordingStore::default();
        restarted.restore(root).unwrap();
        let recovered = restarted.recovery().unwrap().unwrap();
        assert_eq!(recovered.length, offset);
        assert_eq!(
            recovered.trimmed_bytes,
            if data_protection::STORE_DATA {
                0
            } else {
                offset
            }
        );
        store.append(id, offset, &frame).unwrap();
        store.seal(id).unwrap();
        store.save(id, root, "retried.mp3").unwrap();
        assert_eq!(fs::read(root.join("retried.mp3")).unwrap(), frame.repeat(2));
    }

    #[test]
    fn disk_full_during_export_keeps_checkpoint_and_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = RecordingStore::default();
        let original = fixture("mp3");
        let id = store.begin(root, "mp3").unwrap();
        store.append(id, 0, &original).unwrap();
        store.seal(id).unwrap();
        fs::write(root.join("export.mp3"), b"existing").unwrap();
        let failure = store.save_with_copy(id, root, "export.mp3", |source, destination| {
            io::copy(&mut source.take(32), destination)?;
            destination.sync_all()?;
            Err(io::ErrorKind::StorageFull.into())
        });
        assert!(failure.is_err() && store.has_pending());
        assert_eq!(fs::read(root.join("export.mp3")).unwrap(), b"existing");
        assert!(!root.join("export_1.mp3").exists());
        assert!(!fs::read_dir(root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".recording-")));
        let restarted = RecordingStore::default();
        restarted.restore(root).unwrap();
        let id = restarted.recovery().unwrap().unwrap().id;
        let saved = restarted.save(id, root, "export.mp3").unwrap();
        assert_eq!(saved.name, "export_1.mp3");
        assert_eq!(fs::read(root.join(saved.name)).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn export_writer_child() {
        let Some(root) = std::env::var_os("SVR_TEST_EXPORT_CHILD") else {
            return;
        };
        let root = PathBuf::from(root);
        let store = RecordingStore::default();
        store.restore(&root).unwrap();
        let recovery = store.recovery().unwrap().unwrap();
        assert!(store
            .save_with_copy(
                recovery.id,
                &root,
                &format!("export.{}", recovery.format),
                |source, destination| {
                    io::copy(&mut source.take(16), destination)?;
                    destination.sync_all()?;
                    fs::write(root.join("export-ready"), [])?;
                    std::thread::sleep(std::time::Duration::from_secs(25));
                    Err(io::ErrorKind::Interrupted.into())
                }
            )
            .is_err());
    }

    #[cfg(windows)]
    #[test]
    fn killed_export_writer_leaves_only_the_recoverable_original() {
        for format in ["mp3", "webm"] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let store = RecordingStore::default();
            let original = fixture(format);
            let id = store.begin(root, format).unwrap();
            store.append(id, 0, &original).unwrap();
            store.seal(id).unwrap();
            let destination = format!("export.{format}");
            fs::write(root.join(".recording-unrelated"), b"unrelated").unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "recordings::tests::export_writer_child"])
                .env("SVR_TEST_EXPORT_CHILD", root)
                .spawn()
                .unwrap();
            let ready = root.join("export-ready");
            for _ in 0..250 {
                if ready.is_file() || child.try_wait().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let killed = child.kill();
            let exit = child.wait().unwrap();
            assert!(ready.is_file() && killed.is_ok() && !exit.success());
            assert!(!root.join(&destination).exists());
            assert_eq!(
                fs::read(root.join(".recording-unrelated")).unwrap(),
                b"unrelated"
            );
            assert_eq!(
                fs::read_dir(root)
                    .unwrap()
                    .filter(|entry| entry
                        .as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".recording-"))
                    .count(),
                1
            );
            let restarted = RecordingStore::default();
            restarted.restore(root).unwrap();
            let recovery = restarted.recovery().unwrap().unwrap();
            restarted.save(recovery.id, root, &destination).unwrap();
            assert_eq!(fs::read(root.join(destination)).unwrap(), original);
        }
    }

    #[cfg(windows)]
    #[test]
    fn finalizing_export_child() {
        let Some(root) = std::env::var_os("SVR_TEST_FINALIZING_CHILD").map(PathBuf::from) else {
            return;
        };
        let target = std::env::var("SVR_TEST_FINALIZING_PHASE").unwrap();
        let format = fs::read_to_string(root.join("format")).unwrap();
        let store = RecordingStore::default();
        store.restore(&root).unwrap();
        let recording = store.recovery().unwrap().unwrap();
        store
            .save_with_phases(
                recording.id,
                &root,
                &format!("export.{format}"),
                |source, file| io::copy(source, file),
                |phase| {
                    if (target == "released" && phase == SavePhase::StagingReleased)
                        || (target == "renamed" && phase == SavePhase::OutputRenamed)
                        || (target == "audio-removed" && phase == SavePhase::RecoveryAudioRemoved)
                    {
                        fs::write(root.join("finalizing-ready"), []).unwrap();
                        std::thread::sleep(std::time::Duration::from_secs(25));
                    }
                },
            )
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_finalization_cleans_staging_and_recognizes_a_committed_file() {
        for format in ["mp3", "webm"] {
            for phase in ["released", "renamed", "audio-removed"] {
                let directory = tempfile::tempdir().unwrap();
                let root = directory.path();
                let store = RecordingStore::default();
                let original = fixture(format);
                let id = store.begin(root, format).unwrap();
                store.append(id, 0, &original).unwrap();
                store.seal(id).unwrap();
                drop(store);
                fs::write(root.join("format"), format).unwrap();
                fs::write(root.join(".recording-unrelated"), b"other staging file").unwrap();
                let claimed_name = format!("export.{format}");
                let expected_name = format!("export_1.{format}");
                if phase != "released" {
                    fs::write(root.join(&claimed_name), b"user's file").unwrap();
                }
                let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "recordings::tests::finalizing_export_child"])
                    .env("SVR_TEST_FINALIZING_CHILD", root)
                    .env("SVR_TEST_FINALIZING_PHASE", phase)
                    .spawn()
                    .unwrap();
                let ready = root.join("finalizing-ready");
                for _ in 0..250 {
                    if ready.is_file() || child.try_wait().unwrap().is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let killed = child.kill();
                let exit = child.wait().unwrap();
                assert!(
                    ready.is_file() && killed.is_ok() && !exit.success(),
                    "{format}/{phase}"
                );
                let original_path = root.join(format!("pending-recording.{format}"));
                assert_eq!(original_path.exists(), phase != "audio-removed");
                assert!(checkpoint_path(&original_path).exists());
                if phase == "released" {
                    assert!(!root.join(&claimed_name).exists());
                    // A byte-identical external file is not evidence that a rename committed.
                    fs::write(root.join(&claimed_name), &original).unwrap();
                } else {
                    assert_eq!(fs::read(root.join(&expected_name)).unwrap(), original);
                    assert_eq!(
                        has_receipt(root, &root.canonicalize().unwrap().join(&expected_name)),
                        phase == "audio-removed"
                    );
                }
                let restarted = RecordingStore::default();
                restarted.restore(root).unwrap();
                if phase == "released" {
                    let recovery = restarted.recovery().unwrap().unwrap();
                    assert!(recovery.problem.is_none() && recovery.notice.is_none());
                    assert_eq!(
                        restarted
                            .save(recovery.id, root, &claimed_name)
                            .unwrap()
                            .name,
                        expected_name
                    );
                    assert_eq!(fs::read(root.join(&claimed_name)).unwrap(), original);
                } else {
                    assert!(restarted.recovery().unwrap().is_none());
                    let retried = restarted.save(1, root, &format!("duplicate.{format}"));
                    if phase == "renamed" {
                        assert_eq!(retried.unwrap().name, expected_name);
                    } else {
                        assert!(retried.is_err());
                    }
                    assert!(!root.join(format!("duplicate.{format}")).exists());
                    assert_eq!(fs::read(root.join(&claimed_name)).unwrap(), b"user's file");
                }
                assert_eq!(fs::read(root.join(&expected_name)).unwrap(), original);
                assert!(has_receipt(
                    root,
                    &root.canonicalize().unwrap().join(expected_name)
                ));
                assert!(!original_path.exists() && !checkpoint_path(&original_path).exists());
                let stages: Vec<_> = fs::read_dir(root)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .filter(|name| {
                        name.to_string_lossy()
                            .starts_with(export_file::STAGING_PREFIX)
                    })
                    .collect();
                assert_eq!(stages, [".recording-unrelated"]);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn recovery_destination_does_not_change_unreadable_settings() {
        let app_data = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        let path = app_data.path().join("settings.json");
        let original = b"SVR-DPAPI\x01\0unreadable data";
        fs::write(&path, original).unwrap();
        assert!(crate::settings::read(app_data.path())
            .err()
            .unwrap()
            .contains("decrypt"));
        let store = RecordingStore::default();
        let id = store.begin(app_data.path(), "mp3").unwrap();
        store.append(id, 0, &fixture("mp3")).unwrap();
        store.seal(id).unwrap();
        assert!(store
            .select_recovery_folder(id, output.path().to_path_buf())
            .is_err());
        drop(store);
        let restarted = RecordingStore::default();
        restarted.restore(app_data.path()).unwrap();
        let id = restarted.recovery().unwrap().unwrap().id;
        restarted
            .select_recovery_folder(id, output.path().to_path_buf())
            .unwrap();
        let folder = restarted.recovery_folder(id).unwrap().unwrap();
        restarted.save(id, &folder, "restored.mp3").unwrap();
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(
            fs::read(folder.join("restored.mp3")).unwrap(),
            fixture("mp3")
        );
    }

    #[test]
    fn old_checkpoint_and_existing_settings_work_after_upgrade() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let recording = fixture("mp3");
        let path = root.join("pending-recording.mp3");
        fs::write(&path, &recording).unwrap();
        fs::write(
            checkpoint_path(&path),
            format!(r#"{{"length":{},"sealed":true}}"#, recording.len()),
        )
        .unwrap();
        fs::write(
            root.join("settings.json"),
            br#"{"saveFolder":"archive","defaultFormat":"mp3"}"#,
        )
        .unwrap();
        let (settings, recovery) = crate::settings::read(root).unwrap();
        assert!(recovery.is_none());
        assert_eq!(settings.save_folder.as_deref(), Some("archive"));
        assert_eq!(settings.default_format.as_deref(), Some("mp3"));
        let store = RecordingStore::default();
        store.restore(root).unwrap();
        let pending = store.recovery().unwrap().unwrap();
        assert!(pending.problem.is_none() && !pending.interrupted);
        store.save(pending.id, root, "upgraded.mp3").unwrap();
        assert_eq!(fs::read(root.join("upgraded.mp3")).unwrap(), recording);
    }

    #[test]
    fn detects_same_size_corruption_and_does_not_delete_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let store = RecordingStore::default();
        let id = store.begin(dir, "mp3").unwrap();
        let frame = fixture("mp3");
        store.append(id, 0, &frame).unwrap();
        store.seal(id).unwrap();
        let temporary = dir.join("pending-recording.mp3");
        let mut damaged = fs::read(&temporary).unwrap();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        if data_protection::STORE_DATA {
            assert_ne!(damaged.len(), frame.len());
            assert!(!damaged.windows(frame.len()).any(|chunk| chunk == frame));
            assert!(data_protection::is_protected(
                &fs::read(checkpoint_path(&temporary)).unwrap()
            ));
        }
        fs::write(&temporary, &damaged).unwrap();
        fs::write(dir.join(".recording-external"), b"external bytes").unwrap();
        assert!(store.save(id, dir, "unsafe.mp3").is_err());
        assert!(!dir.join("unsafe.mp3").exists());
        let restarted = RecordingStore::default();
        restarted.restore(dir).unwrap();
        let recovered = restarted.recovery().unwrap().unwrap();
        let problem = recovered.problem.unwrap();
        assert!(data_protection::STORE_DATA || problem.contains("checksum"));
        assert_eq!(fs::read(&temporary).unwrap(), damaged);
        restarted.discard(recovered.id).unwrap();
        assert_eq!(
            fs::read(dir.join(".recording-external")).unwrap(),
            b"external bytes"
        );
    }

    #[test]
    fn deletion_requires_ownership_and_matching_content() {
        let root = tempfile::tempdir().unwrap();
        let store = RecordingStore::default();
        let id = store.begin(root.path(), "webm").unwrap();
        let fixture = audio_format::webm_fixture();
        store.append(id, 0, &fixture).unwrap();
        store.seal(id).unwrap();
        store.save(id, root.path(), "owned.webm").unwrap();
        fs::write(root.path().join("external.webm"), &fixture).unwrap();
        assert!(delete_owned(root.path(), root.path(), "external.webm").is_err());
        delete_owned(root.path(), root.path(), "owned.webm").unwrap();
        assert!(!root.path().join("owned.webm").exists());
        assert!(root.path().join("external.webm").exists());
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
