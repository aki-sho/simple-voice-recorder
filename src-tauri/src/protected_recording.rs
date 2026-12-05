use crate::{
    data_protection,
    recordings::{MAX_CHUNK_BYTES, MAX_RECORDING_BYTES},
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};

const PURPOSE: &[u8] = b"Simple Voice Recorder: audio block v1";
pub const MAX_PROTECTED_BLOCKS: usize = 1_048_576;
const MAX_CIPHER_BYTES: usize = MAX_CHUNK_BYTES + 4096;
const OFFSET_BYTES: usize = size_of::<u64>();

pub fn encode_block(offset: u64, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(OFFSET_BYTES + bytes.len());
    payload.extend(offset.to_le_bytes());
    payload.extend(bytes);
    let ciphertext = data_protection::protect(&payload, PURPOSE)?;
    if ciphertext.len() > MAX_CIPHER_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut block = Vec::with_capacity(8 + ciphertext.len());
    block.extend((bytes.len() as u32).to_le_bytes());
    block.extend((ciphertext.len() as u32).to_le_bytes());
    block.extend(ciphertext);
    Ok(block)
}

struct Block {
    offset: u64,
    cipher_start: u64,
    cipher_length: usize,
    length: usize,
}

pub struct ProtectedRecording {
    file: File,
    blocks: Vec<Block>,
    length: u64,
    position: u64,
    cached_block: Option<usize>,
    payload: Vec<u8>,
}

impl ProtectedRecording {
    pub fn open(mut file: File, committed_bytes: u64, length: u64) -> io::Result<Self> {
        if file.metadata()?.len() < committed_bytes {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut blocks = Vec::new();
        let mut offset = 0;
        let mut end = 0;
        while end < committed_bytes {
            let mut header = [0; 8];
            file.read_exact(&mut header)?;
            let plain = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
            let cipher = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
            let cipher_start = end + 8;
            end = cipher_start + cipher as u64;
            if !(1..=MAX_CHUNK_BYTES).contains(&plain)
                || !(1..=MAX_CIPHER_BYTES).contains(&cipher)
                || offset + plain as u64 > MAX_RECORDING_BYTES
                || end > committed_bytes
                || blocks.len() >= MAX_PROTECTED_BLOCKS
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            blocks.push(Block {
                offset,
                cipher_start,
                cipher_length: cipher,
                length: plain,
            });
            offset += plain as u64;
            file.seek(SeekFrom::Start(end))?;
        }
        if length > offset {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Self {
            file,
            blocks,
            length,
            position: 0,
            cached_block: None,
            payload: Vec::new(),
        })
    }
}

impl Read for ProtectedRecording {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() || self.position >= self.length {
            return Ok(0);
        }
        let index = self
            .blocks
            .partition_point(|block| block.offset <= self.position)
            - 1;
        let block = &self.blocks[index];
        if self.cached_block != Some(index) {
            self.file.seek(SeekFrom::Start(block.cipher_start))?;
            let mut ciphertext = vec![0; block.cipher_length];
            self.file.read_exact(&mut ciphertext)?;
            let payload = data_protection::unprotect(&ciphertext, PURPOSE)?;
            if payload.len() != OFFSET_BYTES + block.length
                || payload[..OFFSET_BYTES] != block.offset.to_le_bytes()
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.payload = payload;
            self.cached_block = Some(index);
        }
        let start = (self.position - block.offset) as usize + OFFSET_BYTES;
        let count = output
            .len()
            .min(self.payload.len() - start)
            .min((self.length - self.position) as usize);
        output[..count].copy_from_slice(&self.payload[start..start + count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for ProtectedRecording {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.position = match position {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}
