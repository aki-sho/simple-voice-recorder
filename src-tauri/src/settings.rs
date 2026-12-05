use crate::data_protection;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
};

const PURPOSE: &[u8] = b"Simple Voice Recorder: settings v1";

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub save_folder: Option<String>,
    pub default_format: Option<String>,
}

pub fn lock_instance(root: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("instance.lock"))?;
    lock.try_lock().map_err(io::Error::from)?;
    Ok(lock)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path)?;
    Ok(())
}

fn decode(bytes: &[u8]) -> Result<Settings, String> {
    let settings: Settings = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if !matches!(
        settings.default_format.as_deref(),
        None | Some("mp3" | "webm")
    ) {
        return Err("Unknown recording format".into());
    }
    Ok(settings)
}

fn read_format(bytes: &[u8]) -> Result<Result<Settings, String>, String> {
    let plain = data_protection::decode(bytes, PURPOSE).map_err(|e| {
        format!(
            "Could not decrypt settings with this Windows account. The existing file was kept: {e}"
        )
    })?;
    Ok(decode(&plain))
}

fn protect_settings(bytes: &[u8], encrypted: bool) -> Result<Vec<u8>, String> {
    if data_protection::is_protected(bytes) {
        return Ok(bytes.to_vec());
    }
    data_protection::encode(bytes, PURPOSE, encrypted)
        .map_err(|e| format!("Could not protect settings: {e}"))
}

fn upgrade_backup(path: &Path) -> Result<(), String> {
    match fs::read(path) {
        Ok(bytes) if !data_protection::is_protected(&bytes) => {
            atomic_write(path, &protect_settings(&bytes, true)?).map_err(|e| e.to_string())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn read(root: &Path) -> Result<(Settings, Option<String>), String> {
    let path = root.join("settings.json");
    let backup = root.join("settings.backup.json");
    let mut decryption_error = None;
    let damaged = match fs::read(&path) {
        Ok(bytes) => match read_format(&bytes) {
            Ok(Ok(settings)) => {
                if data_protection::STORE_DATA && !data_protection::is_protected(&bytes) {
                    upgrade_backup(&backup)?;
                    atomic_write(&path, &protect_settings(&bytes, true)?)
                        .map_err(|e| e.to_string())?;
                }
                return Ok((settings, None));
            }
            Ok(Err(_)) => Some(bytes),
            Err(error) => {
                decryption_error = Some(error);
                Some(bytes)
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read settings.json: {error}")),
    };
    let candidate = match fs::read(&backup) {
        Ok(bytes) if decryption_error.is_none() || data_protection::is_protected(&bytes) => {
            read_format(&bytes)?.ok().map(|settings| (settings, bytes))
        }
        Ok(_) => None,
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read settings backup: {error}")),
    };
    if let Some(error) = decryption_error.filter(|_| candidate.is_none()) {
        return Err(error);
    }
    let had_damage = damaged.is_some();
    if let Some(bytes) = damaged {
        let mut archived = tempfile::Builder::new()
            .prefix("settings.corrupt-")
            .suffix(".json")
            .tempfile_in(root)
            .map_err(|e| e.to_string())?;
        archived
            .write_all(&protect_settings(&bytes, data_protection::STORE_DATA)?)
            .map_err(|e| e.to_string())?;
        archived.as_file().sync_all().map_err(|e| e.to_string())?;
        archived.keep().map_err(|e| e.to_string())?;
    }
    if let Some((settings, bytes)) = candidate {
        if data_protection::STORE_DATA {
            upgrade_backup(&backup)?;
        }
        atomic_write(
            &path,
            &protect_settings(&bytes, data_protection::STORE_DATA)?,
        )
        .map_err(|e| e.to_string())?;
        return Ok((settings, Some("backup".into())));
    }
    let settings = Settings::default();
    if had_damage {
        if data_protection::STORE_DATA {
            upgrade_backup(&backup)?;
        }
        write(root, &settings)?;
    }
    Ok((settings, had_damage.then(|| "defaults".into())))
}

pub fn write(root: &Path, settings: &Settings) -> Result<(), String> {
    let path = root.join("settings.json");
    let text = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    let mut encrypted = data_protection::STORE_DATA;
    match fs::read(&path) {
        Ok(previous) => {
            encrypted |= data_protection::is_protected(&previous);
            if read_format(&previous)?.is_ok() {
                atomic_write(
                    &root.join("settings.backup.json"),
                    &protect_settings(&previous, encrypted)?,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    atomic_write(&path, &protect_settings(&text, encrypted)?)
        .map_err(|e| format!("Could not commit settings.json: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_last_good_settings_and_archives_damage() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let mut settings = Settings {
            default_format: Some("mp3".into()),
            save_folder: Some("original".into()),
        };
        write(path, &settings).unwrap();
        settings.save_folder = Some("new".into());
        write(path, &settings).unwrap();
        fs::write(path.join("settings.json"), b"broken").unwrap();
        let (restored, notice) = read(path).unwrap();
        assert_eq!(notice.as_deref(), Some("backup"));
        assert_eq!(restored.save_folder.as_deref(), Some("original"));
        assert_eq!(restored.default_format.as_deref(), Some("mp3"));
        assert!(fs::read_dir(path).unwrap().any(|e| {
            let file = e.unwrap();
            file.file_name()
                .to_string_lossy()
                .starts_with("settings.corrupt-")
                && data_protection::decode(&fs::read(file.path()).unwrap(), PURPOSE)
                    .unwrap()
                    .as_ref()
                    == b"broken"
        }));
    }

    #[test]
    fn defaults_and_instance_lock_protect_existing_data() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let lock = lock_instance(path).unwrap();
        assert!(lock_instance(path).is_err());
        fs::write(path.join("settings.json"), b"{").unwrap();
        assert_eq!(read(path).unwrap().1.as_deref(), Some("defaults"));
        assert!(read(path).unwrap().1.is_none());
        drop(lock);
        assert!(lock_instance(path).is_ok());
    }

    #[cfg(all(windows, feature = "store-data"))]
    #[test]
    fn store_migrates_settings_then_preserves_unreadable_envelopes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let backup = root.path().join("settings.backup.json");
        let old = br#"{"saveFolder":"private-path","defaultFormat":"mp3"}"#;
        fs::write(&path, old).unwrap();
        fs::write(&backup, old).unwrap();
        assert_eq!(
            read(root.path()).unwrap().0.save_folder.as_deref(),
            Some("private-path")
        );
        for file in [&path, &backup] {
            let encrypted = fs::read(file).unwrap();
            assert!(data_protection::is_protected(&encrypted));
            assert!(!encrypted
                .windows(b"private-path".len())
                .any(|bytes| bytes == b"private-path"));
        }
        let mut damaged = fs::read(&path).unwrap();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        fs::write(&path, &damaged).unwrap();
        assert_eq!(read(root.path()).unwrap().1.as_deref(), Some("backup"));
        fs::write(&path, &damaged).unwrap();
        fs::write(&backup, &damaged).unwrap();
        assert!(read(root.path()).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
        assert_eq!(fs::read(&backup).unwrap(), damaged);
    }
}
