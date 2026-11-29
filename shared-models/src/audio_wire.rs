//! Dependency-free audio v1 codec. Offsets and totals count mono source frames.
pub const VERSION: u32 = 1;
pub const SAMPLE_RATE: u32 = 16_000;
pub const BLOCK_FRAMES: u32 = 4096;
pub const BLOCK_BYTES: usize = 8192;
pub const BEGIN_BYTES: usize = 16;
pub const HEADER_BYTES: usize = 8;
pub const MAX_MESSAGE: usize = HEADER_BYTES + BLOCK_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

pub fn encode_begin(total: u32) -> Result<[u8; BEGIN_BYTES], Invalid> {
    if total == 0 {
        return Err(Invalid);
    }
    let mut out = [0; BEGIN_BYTES];
    out[..4].copy_from_slice(&VERSION.to_le_bytes());
    out[4..8].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    out[8..10].copy_from_slice(&1u16.to_le_bytes());
    out[10..12].copy_from_slice(&16u16.to_le_bytes());
    out[12..].copy_from_slice(&total.to_le_bytes());
    Ok(out)
}

pub fn begin(body: &[u8]) -> Result<u32, Invalid> {
    if body.len() != BEGIN_BYTES {
        return Err(Invalid);
    }
    let total = u32::from_le_bytes(body[12..].try_into().unwrap());
    if encode_begin(total)?.as_slice() != body {
        return Err(Invalid);
    }
    Ok(total)
}

pub fn encode_header(id: u32, first: u32) -> [u8; HEADER_BYTES] {
    let mut out = [0; HEADER_BYTES];
    out[..4].copy_from_slice(&id.to_le_bytes());
    out[4..].copy_from_slice(&first.to_le_bytes());
    out
}

pub fn header(body: &[u8; HEADER_BYTES]) -> (u32, u32) {
    (
        u32::from_le_bytes(body[..4].try_into().unwrap()),
        u32::from_le_bytes(body[4..].try_into().unwrap()),
    )
}

pub fn message_len(prefix: [u8; 4]) -> Result<usize, Invalid> {
    let len = u32::from_le_bytes(prefix) as usize;
    if !(HEADER_BYTES + 2..=MAX_MESSAGE).contains(&len) || len % 2 != 0 {
        return Err(Invalid);
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn golden_bytes() {
        let begin_bytes = hex(include_str!("../../fixtures/audio-v1/begin.hex"));
        assert_eq!(encode_begin(5).unwrap().as_slice(), begin_bytes);
        assert_eq!(begin(&begin_bytes), Ok(5));
        let chunk = hex(include_str!("../../fixtures/audio-v1/chunk.hex"));
        assert_eq!(header(chunk[..8].try_into().unwrap()), (7, 0));
        assert_eq!(encode_header(7, 0).as_slice(), &chunk[..8]);
        assert_eq!(message_len((chunk.len() as u32).to_le_bytes()), Ok(18));
        assert_eq!(&chunk[8..], &[0, 128, 255, 255, 0, 0, 1, 0, 255, 127]);
    }
}
