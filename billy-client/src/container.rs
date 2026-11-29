use crate::PreparationError;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(crate) enum Container {
    Wav,
    Mp3 { frames: u64, tagged: bool },
}

pub(crate) fn inspect_container(file: &mut File) -> Result<Container, PreparationError> {
    let size = file.metadata()?.len();
    let header: [u8; 12] = read_array(file)?;
    if &header[..4] == b"RIFF" && &header[8..] == b"WAVE" {
        let end = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as u64 + 8;
        inspect_wav(file, size, end)?;
        Ok(Container::Wav)
    } else {
        file.rewind()?;
        inspect_mp3(file, size, &header)
    }
}

fn read_array<const N: usize>(file: &mut File) -> Result<[u8; N], PreparationError> {
    let mut bytes = [0; N];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn inspect_wav(file: &mut File, size: u64, end: u64) -> Result<(), PreparationError> {
    if end > size || end < 12 {
        return Err(PreparationError::Invalid("truncated RIFF container"));
    }
    // Validate before probing: malformed zero rates/alignment can panic in
    // container/decoder time-base arithmetic rather than return an error.
    let mut position = 12;
    let mut alignment = None;
    let mut found_data = false;
    while position < end {
        let chunk = WavChunk::read(file, position, end)?;
        match &chunk.kind {
            b"fmt " => alignment = Some(validate_wav_format(file, chunk.length)?),
            b"data" => {
                if alignment.is_none_or(|a| chunk.length == 0 || !chunk.length.is_multiple_of(a))
                    || found_data
                {
                    return Err(PreparationError::Invalid(
                        "invalid WAV data length or ordering",
                    ));
                }
                found_data = true;
            }
            _ => {}
        }
        position += 8 + chunk.length + chunk.length % 2;
    }
    if position != end || alignment.is_none() || !found_data {
        return Err(PreparationError::Invalid("incomplete WAV container"));
    }
    Ok(())
}

struct WavChunk {
    kind: [u8; 4],
    length: u64,
}

impl WavChunk {
    fn read(file: &mut File, position: u64, end: u64) -> Result<Self, PreparationError> {
        if end - position < 8 {
            return Err(PreparationError::Invalid("truncated WAV chunk header"));
        }
        file.seek(SeekFrom::Start(position))?;
        let kind = read_array(file)?;
        let length = u32::from_le_bytes(read_array(file)?) as u64;
        if position + 8 + length > end {
            return Err(PreparationError::Invalid("truncated WAV chunk"));
        }
        Ok(Self { kind, length })
    }
}

fn validate_wav_format(file: &mut File, length: u64) -> Result<u64, PreparationError> {
    if length < 16 {
        return Err(PreparationError::Invalid("short WAV format"));
    }
    let format = u16::from_le_bytes(read_array(file)?);
    let channels = u16::from_le_bytes(read_array(file)?);
    let rate = u32::from_le_bytes(read_array(file)?);
    let bytes_per_second = u32::from_le_bytes(read_array(file)?);
    let alignment = u16::from_le_bytes(read_array(file)?);
    let bits_per_sample = u16::from_le_bytes(read_array(file)?);
    if format != 1
        || !matches!(channels, 1 | 2)
        || !(8000..=192000).contains(&rate)
        || !matches!(bits_per_sample, 8 | 16 | 24 | 32)
        || alignment != channels * (bits_per_sample / 8)
        || bytes_per_second != rate * alignment as u32
    {
        return Err(PreparationError::Invalid(
            "unsupported or malformed PCM WAV format",
        ));
    }
    Ok(alignment as u64)
}

fn inspect_mp3(
    file: &mut File,
    size: u64,
    header: &[u8; 12],
) -> Result<Container, PreparationError> {
    let mut position = mp3_audio_offset(header)?;
    let mut frames = 0;
    let mut tagged = false;
    while position < size {
        file.seek(SeekFrom::Start(position))?;
        let header = read_array(file)?;
        if size - position == 128 && &header[..3] == b"TAG" {
            break;
        }
        let frame = Mp3FrameHeader::parse(header)?;
        if frame.length < 4 || position + frame.length > size {
            return Err(PreparationError::Invalid("truncated MP3 frame"));
        }
        if frames == 0 {
            let mut payload = vec![0; frame.length as usize - 4];
            file.read_exact(&mut payload)?;
            tagged = inspect_gapless_metadata(&payload, &frame)?;
        }
        frames += frame.samples;
        position += frame.length;
    }
    if frames == 0 {
        return Err(PreparationError::Invalid("empty MP3"));
    }
    Ok(Container::Mp3 { frames, tagged })
}

fn mp3_audio_offset(header: &[u8; 12]) -> Result<u64, PreparationError> {
    if &header[..3] != b"ID3" {
        return Ok(0);
    }
    if header[6..10].iter().any(|b| b & 0x80 != 0) {
        return Err(PreparationError::Invalid("invalid ID3 length"));
    }
    let tag_length = header[6..10].iter().fold(0u64, |n, b| (n << 7) | *b as u64);
    let footer_length = if header[3] == 4 && header[5] & 0x10 != 0 {
        10
    } else {
        0
    };
    Ok(10 + tag_length + footer_length)
}

struct Mp3FrameHeader {
    length: u64,
    samples: u64,
    side_info_bytes: usize,
    crc_bytes: usize,
}

impl Mp3FrameHeader {
    fn parse(header: [u8; 4]) -> Result<Self, PreparationError> {
        let bits = u32::from_be_bytes(header);
        let version = (bits >> 19) & 3;
        let bitrate_index = ((bits >> 12) & 15) as usize;
        let sample_rate_index = ((bits >> 10) & 3) as usize;
        if bits >> 21 != 0x7ff
            || version == 1
            || (bits >> 17) & 3 != 1
            || bitrate_index == 0
            || bitrate_index == 15
            || sample_rate_index == 3
        {
            return Err(PreparationError::Invalid(
                "malformed or unsupported MP3 frame",
            ));
        }
        let is_mpeg1 = version == 3;
        let bitrate = if is_mpeg1 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ][bitrate_index]
        } else {
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bitrate_index]
        } as u64
            * 1000;
        let sample_rate = [44100u64, 48000, 32000][sample_rate_index]
            / match version {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let padding = ((bits >> 9) & 1) as u64;
        let length = (if is_mpeg1 { 144 } else { 72 }) * bitrate / sample_rate + padding;
        let mono = bits >> 6 & 3 == 3;
        let side_info_bytes = match (is_mpeg1, mono) {
            (true, true) => 17,
            (true, false) => 32,
            (false, true) => 9,
            (false, false) => 17,
        };
        Ok(Self {
            length,
            samples: if is_mpeg1 { 1152 } else { 576 },
            side_info_bytes,
            crc_bytes: if bits >> 16 & 1 == 0 { 2 } else { 0 },
        })
    }
}

fn inspect_gapless_metadata(
    payload: &[u8],
    frame: &Mp3FrameHeader,
) -> Result<bool, PreparationError> {
    let mut tagged = payload.get(32..36) == Some(b"VBRI".as_slice());
    for offset in [
        frame.side_info_bytes,
        frame.side_info_bytes + frame.crc_bytes,
    ] {
        if payload
            .get(offset..offset + 4)
            .is_some_and(|tag| tag == b"Xing" || tag == b"Info")
        {
            validate_xing_metadata(&payload[offset..], frame.samples)?;
            tagged = true;
        }
    }
    Ok(tagged)
}

fn validate_xing_metadata(tag: &[u8], frame_duration: u64) -> Result<(), PreparationError> {
    let invalid = || PreparationError::Invalid("malformed Xing gapless metadata");
    let flags = u32::from_be_bytes(
        tag.get(4..8)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?,
    );
    if flags & !15 != 0 {
        return Err(invalid());
    }
    let mut position = 8;
    let frames = if flags & 1 != 0 {
        let frames = u32::from_be_bytes(
            tag.get(position..position + 4)
                .ok_or_else(invalid)?
                .try_into()
                .map_err(|_| invalid())?,
        );
        position += 4;
        Some(frames as u64 * frame_duration)
    } else {
        None
    };
    if flags & 2 != 0 {
        position += 4;
    }
    if flags & 4 != 0 {
        position += 100;
    }
    if flags & 8 != 0 {
        position += 4;
    }
    if position > tag.len() {
        return Err(invalid());
    }
    let trim_frames = gapless_trim_frames(tag.get(position..position + 24));
    if frames.is_some_and(|n| n <= trim_frames) {
        return Err(invalid());
    }
    Ok(())
}

fn gapless_trim_frames(encoder_tag: Option<&[u8]>) -> u64 {
    let Some(tag) = encoder_tag else {
        return 0;
    };
    if ![&b"LAME"[..], &b"Lavf"[..], &b"Lavc"[..]].contains(&&tag[..4]) {
        return 0;
    }
    let trim = u32::from_be_bytes([0, tag[21], tag[22], tag[23]]);
    (529 + (trim >> 12)) as u64 + (trim & 4095).saturating_sub(529) as u64
}
