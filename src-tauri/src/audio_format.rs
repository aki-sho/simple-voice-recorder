use std::io::{self, BufReader, Read, Seek, SeekFrom};

pub fn validate(file: &mut (impl Read + Seek), length: u64, format: &str) -> Result<(), String> {
    if complete_prefix(file, length, format, false)? != length {
        return Err("The saved bytes do not contain a complete MP3 or WebM audio stream. The temporary recording is still available.".into());
    }
    Ok(())
}

pub fn complete_prefix(
    file: &mut (impl Read + Seek),
    length: u64,
    format: &str,
    interrupted: bool,
) -> Result<u64, String> {
    file.rewind().map_err(|e| e.to_string())?;
    let mut input = BufReader::new(file);
    let prefix = match format {
        "mp3" => mp3(&mut input, length, interrupted),
        "webm" => webm(&mut input, length, interrupted),
        _ => Ok(0),
    }
    .map_err(|e| e.to_string())?;
    if prefix == 0 {
        return Err("The saved bytes do not contain a complete MP3 or WebM audio stream. The temporary recording is still available.".into());
    }
    Ok(prefix)
}

fn mp3(input: &mut (impl Read + Seek), length: u64, interrupted: bool) -> io::Result<u64> {
    // The bundled encoder emits MPEG-1 or MPEG-2 Layer III frames without tags.
    const MPEG1: [u64; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const MPEG2: [u64; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    let mut position = 0;
    while length - position >= 4 {
        let mut bytes = [0; 4];
        input.read_exact(&mut bytes)?;
        let header = u32::from_be_bytes(bytes);
        let version = (header >> 19) & 3;
        let sample_index = ((header >> 10) & 3) as usize;
        if header >> 21 != 0x7ff || (header >> 17) & 3 != 1 || version == 1 || sample_index == 3 {
            return Ok(0);
        }
        let bit_index = ((header >> 12) & 15) as usize;
        let sample_rate = [44100, 48000, 32000][sample_index] >> (3 - version).min(2);
        let (scale, bit_rate) = if version == 3 {
            (144000, MPEG1[bit_index])
        } else {
            (72000, MPEG2[bit_index])
        };
        let frame = scale * bit_rate / sample_rate + u64::from((header >> 9) & 1);
        if frame < 4 {
            return Ok(0);
        }
        if frame > length - position {
            break;
        }
        input.seek_relative((frame - 4) as i64)?;
        position += frame;
    }
    Ok(if interrupted || position == length {
        position
    } else {
        0
    })
}

fn vint(input: &mut impl Read, keep_marker: bool, max_width: usize) -> io::Result<(u64, bool)> {
    let mut first = [0; 1];
    input.read_exact(&mut first)?;
    let width = first[0].leading_zeros() as usize + 1;
    if width > max_width {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let marker = 0x80 >> (width - 1);
    let mut value = u64::from(if keep_marker {
        first[0]
    } else {
        first[0] ^ marker
    });
    let mut trailing = [0; 7];
    input.read_exact(&mut trailing[..width - 1])?;
    for byte in &trailing[..width - 1] {
        value = (value << 8) | u64::from(*byte);
    }
    Ok((value, !keep_marker && value == (1 << (7 * width)) - 1))
}

fn webm(input: &mut (impl Read + Seek), length: u64, interrupted: bool) -> io::Result<u64> {
    const HEADER: u64 = 0x1a45dfa3;
    const SEGMENT: u64 = 0x18538067;
    const CLUSTER: u64 = 0x1f43b675;
    const TRACKS: u64 = 0x1654ae6b;
    let (header, _) = vint(input, true, 4)?;
    let (header_size, unknown) = vint(input, false, 8)?;
    let header_end = input.stream_position()? + header_size;
    if header != HEADER || unknown || header_end >= length || header_size > 1024 {
        return Ok(0);
    }
    let mut is_webm = false;
    while input.stream_position()? < header_end {
        let (id, _) = vint(input, true, 4)?;
        let (size, unknown) = vint(input, false, 8)?;
        let end = input.stream_position()? + size;
        if unknown || end > header_end {
            return Ok(0);
        }
        if id == 0x4282 && size == 4 {
            let mut doc_type = [0; 4];
            input.read_exact(&mut doc_type)?;
            is_webm = &doc_type == b"webm";
        }
        input.seek(SeekFrom::Start(end))?;
    }
    let (segment, _) = vint(input, true, 4)?;
    let (segment_size, unknown) = vint(input, false, 8)?;
    if !is_webm
        || segment != SEGMENT
        || (!unknown && input.stream_position()? + segment_size != length)
    {
        return Ok(0);
    }
    // Only an open-ended Segment can be shortened without rewriting its header.
    let recover_tail = interrupted && unknown;
    let mut complete_end = 0;
    let mut tracks = false;
    let mut audio_blocks = false;
    let mut cluster_end = None;
    let mut cluster_unknown = false;
    while input.stream_position()? < length {
        let position = input.stream_position()?;
        if cluster_end == Some(position) {
            cluster_end = None;
        }
        let header = read_element_header(input, length);
        let (id, size, unknown) = match header {
            Ok(element) => element,
            Err(err) if recover_tail && err.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(err),
        };
        let end = input.stream_position()? + size;
        if cluster_end.is_some_and(|limit| end > limit) {
            return Ok(0);
        }
        if !unknown && end > length {
            if recover_tail {
                break;
            }
            return Ok(0);
        }
        if [
            CLUSTER, TRACKS, 0x1549a966, 0x1c53bb6b, 0x114d9b74, 0x1254c367,
        ]
        .contains(&id)
        {
            if cluster_end.is_some() {
                return Ok(0);
            }
            cluster_unknown = false;
        }
        match id {
            CLUSTER if unknown => cluster_unknown = true,
            CLUSTER => cluster_end = Some(end),
            _ if unknown => return Ok(0),
            TRACKS if size > 0 => tracks = true,
            0xa3 | 0xa0 if (cluster_unknown || cluster_end.is_some()) && size > 4 => {
                audio_blocks = true
            }
            _ => {}
        }
        if id != CLUSTER {
            input.seek(SeekFrom::Start(end))?;
        }
        let position = input.stream_position()?;
        if tracks && audio_blocks && cluster_end.is_none_or(|limit| position == limit) {
            complete_end = position;
        }
    }
    if !recover_tail && complete_end != length {
        return Ok(0);
    }
    Ok(complete_end)
}

fn read_element_header(input: &mut (impl Read + Seek), end: u64) -> io::Result<(u64, u64, bool)> {
    let available = end.saturating_sub(input.stream_position()?);
    let bounded = &mut input.take(available);
    let (id, _) = vint(bounded, true, 4)?;
    let (size, unknown) = vint(bounded, false, 8)?;
    Ok((id, size, unknown))
}

#[cfg(test)]
pub fn webm_fixture() -> Vec<u8> {
    // Minimal EBML container with a WebM DocType, tracks and one complete block.
    vec![
        0x1a, 0x45, 0xdf, 0xa3, 0x87, 0x42, 0x82, 0x84, b'w', b'e', b'b', b'm', 0x18, 0x53, 0x80,
        0x67, 0xff, 0x16, 0x54, 0xae, 0x6b, 0x81, 0x00, 0x1f, 0x43, 0xb6, 0x75, 0x87, 0xa3, 0x85,
        0x81, 0, 0, 0, 1,
    ]
}
