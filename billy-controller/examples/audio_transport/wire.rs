use super::core::Error;
#[cfg(test)]
use super::core::SAMPLE_RATE;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../shared-models/src/audio_wire.rs"]
mod codec;
#[cfg(test)]
pub use codec::MAX_MESSAGE;
pub use codec::{BEGIN_BYTES, HEADER_BYTES};
#[cfg(not(test))]
use shared_models::audio_wire as codec;

pub fn begin(body: &[u8]) -> Result<u32, Error> {
    codec::begin(body).map_err(|_| Error::Invalid)
}

pub fn header(body: &[u8; HEADER_BYTES]) -> (u32, u32) {
    codec::header(body)
}

pub fn message_len(prefix: [u8; 4]) -> Result<usize, Error> {
    codec::message_len(prefix).map_err(|_| Error::Invalid)
}

pub fn read_exact<E>(
    mut read: impl FnMut(&mut [u8]) -> Result<usize, E>,
    mut target: &mut [u8],
) -> Result<(), Error> {
    while !target.is_empty() {
        let n = read(target).map_err(|_| Error::Truncated)?;
        if n == 0 || n > target.len() {
            return Err(Error::Truncated);
        }
        target = &mut target[n..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_begin_format_total_and_lengths() {
        let mut body = [0; BEGIN_BYTES];
        body[..4].copy_from_slice(&1u32.to_le_bytes());
        body[4..8].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
        body[8..10].copy_from_slice(&1u16.to_le_bytes());
        body[10..12].copy_from_slice(&16u16.to_le_bytes());
        body[12..].copy_from_slice(&5u32.to_le_bytes());
        assert_eq!(begin(&body), Ok(5));
        assert_eq!(begin(&body[..15]), Err(Error::Invalid));
        for index in [0, 4, 8, 10, 12] {
            let mut invalid = body;
            invalid[index] = 0;
            assert_eq!(begin(&invalid), Err(Error::Invalid));
        }
        for len in [0, 8, 9, MAX_MESSAGE + 2, usize::MAX] {
            assert_eq!(message_len((len as u32).to_le_bytes()), Err(Error::Invalid));
        }
        assert_eq!(
            message_len((MAX_MESSAGE as u32).to_le_bytes()),
            Ok(MAX_MESSAGE)
        );
    }

    #[test]
    fn handles_split_headers_payloads_eof_and_read_errors() {
        let mut source = &b"abcdefgh"[..];
        let mut out = [0; 8];
        read_exact(
            |target| {
                let n = target.len().min(1);
                target[..n].copy_from_slice(&source[..n]);
                source = &source[n..];
                Ok::<_, ()>(n)
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(&out, b"abcdefgh");
        assert_eq!(
            read_exact(|_| Ok::<_, ()>(0), &mut out),
            Err(Error::Truncated)
        );
        assert_eq!(read_exact(|_| Err(()), &mut out), Err(Error::Truncated));
    }
}
