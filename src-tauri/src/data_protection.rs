use std::io;

pub const STORE_DATA: bool = cfg!(all(windows, feature = "store-data"));
const MAGIC: &[u8] = b"SVR-DPAPI\x01\0";

pub fn is_protected(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

pub fn encode(bytes: &[u8], purpose: &[u8], encrypted: bool) -> io::Result<Vec<u8>> {
    if !encrypted {
        return Ok(bytes.to_vec());
    }
    let mut envelope = MAGIC.to_vec();
    envelope.extend(protect(bytes, purpose)?);
    Ok(envelope)
}

pub fn decode<'a>(bytes: &'a [u8], purpose: &[u8]) -> io::Result<std::borrow::Cow<'a, [u8]>> {
    match bytes.strip_prefix(MAGIC) {
        Some(ciphertext) => unprotect(ciphertext, purpose).map(std::borrow::Cow::Owned),
        None => Ok(std::borrow::Cow::Borrowed(bytes)),
    }
}

pub fn protect(bytes: &[u8], purpose: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, purpose, true)
}

pub fn unprotect(bytes: &[u8], purpose: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, purpose, false)
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], purpose: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    use std::{ptr, slice};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };

    fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
        Ok(CRYPT_INTEGER_BLOB {
            cbData: bytes
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            pbData: bytes.as_ptr().cast_mut(),
        })
    }

    let input = blob(bytes)?;
    let entropy = blob(purpose)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI reads the two input blobs and allocates its output with LocalAlloc.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if output.pbData.is_null() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Copy the result before releasing the Windows allocation.
    unsafe {
        let result = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(windows))]
fn dpapi(_: &[u8], _: &[u8], _: bool) -> io::Result<Vec<u8>> {
    Err(io::ErrorKind::Unsupported.into())
}
