use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};
use tempfile::NamedTempFile;

pub const STAGING_PREFIX: &str = ".recording-";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileIdentity {
    volume: u64,
    id: [u8; 16],
}

pub fn stage(folder: &Path) -> io::Result<NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(STAGING_PREFIX);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Storage::FileSystem::{DELETE, FILE_SHARE_DELETE},
        };

        // Give only this handle access during the copy, so Windows can remove a
        // partial plaintext export even if the process is terminated.
        let staged = builder.make_in(folder, |path| {
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                .share_mode(FILE_SHARE_DELETE)
                .open(path)
        })?;
        delete_on_close(staged.as_file(), true)?;
        Ok(staged)
    }
    #[cfg(not(windows))]
    builder.tempfile_in(folder)
}

#[cfg(windows)]
pub fn identity(file: &File) -> io::Result<FileIdentity> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO,
    };
    let mut info = FILE_ID_INFO::default();
    // Both Win32 queries write into the correctly sized structure for the live handle.
    let handle = file.as_raw_handle();
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    } != 0
        && info.FileId.Identifier != [0; 16]
    {
        return Ok(FileIdentity {
            volume: info.VolumeSerialNumber,
            id: info.FileId.Identifier,
        });
    }
    let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut legacy) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(legacy.nFileIndexHigh) << 32) | u64::from(legacy.nFileIndexLow);
    if index == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut id = [0; 16];
    id[..8].copy_from_slice(&index.to_le_bytes());
    Ok(FileIdentity {
        volume: u64::from(legacy.dwVolumeSerialNumber),
        id,
    })
}

#[cfg(unix)]
pub fn identity(file: &File) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    let mut id = [0; 16];
    id[..8].copy_from_slice(&meta.ino().to_le_bytes());
    Ok(FileIdentity {
        volume: meta.dev(),
        id,
    })
}

pub fn open_candidate(path: &Path, for_cleanup: bool) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::{
            Foundation::GENERIC_READ,
            Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
        };
        // Deny writes and renames while checking the identity and finishing the save.
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        if for_cleanup {
            options.access_mode(GENERIC_READ | DELETE);
        }
    }
    #[cfg(not(windows))]
    let _ = for_cleanup;
    match options.open(path) {
        Ok(file) if file.metadata()?.file_type().is_file() => Ok(Some(file)),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
pub fn remove_staging(_path: &Path, file: File) -> io::Result<()> {
    // Remove the checked file by handle so a replacement at the same path is safe.
    delete_on_close(&file, true)?;
    drop(file);
    Ok(())
}

#[cfg(not(windows))]
pub fn remove_staging(path: &Path, file: File) -> io::Result<()> {
    drop(file);
    fs::remove_file(path)
}

#[cfg(windows)]
pub fn delete_on_close(file: &File, delete: bool) -> io::Result<()> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };

    let disposition = FILE_DISPOSITION_INFO { DeleteFile: delete };
    // The handle requests DELETE access and the buffer lives through this call.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn delete_on_close(_: &File, _: bool) -> io::Result<()> {
    Ok(())
}
