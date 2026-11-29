#[derive(Debug, PartialEq, Eq)]
pub enum Body {
    Complete(usize),
    TooLarge,
}

pub fn read_bounded<E>(
    mut read: impl FnMut(&mut [u8]) -> Result<usize, E>,
    target: &mut [u8],
) -> Result<Body, E> {
    let mut used = 0;
    while used < target.len() {
        let count = read(&mut target[used..])?;
        if count == 0 {
            return Ok(Body::Complete(used));
        }
        used += count;
    }
    let mut extra = [0];
    if read(&mut extra)? == 0 {
        Ok(Body::Complete(used))
    } else {
        Ok(Body::TooLarge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Read};

    #[test]
    fn assembles_fragmented_bodies_including_an_exactly_full_buffer() {
        for body in [b"abc".as_slice(), b"abcdef".as_slice()] {
            let mut source = body;
            let mut target = [0; 6];
            let result = read_bounded(
                |buf| {
                    let limit = buf.len().min(2);
                    source.read(&mut buf[..limit])
                },
                &mut target,
            )
            .unwrap();
            assert_eq!(result, Body::Complete(body.len()));
            assert_eq!(&target[..body.len()], body);
        }
    }

    #[test]
    fn rejects_a_body_larger_than_the_buffer() {
        let mut source = b"abcdefg".as_slice();
        assert_eq!(
            read_bounded(|buf| source.read(buf), &mut [0; 6]).unwrap(),
            Body::TooLarge
        );
    }

    #[test]
    fn preserves_read_errors_after_a_partial_body() {
        let mut calls = 0;
        let error = read_bounded(
            |buf| {
                calls += 1;
                if calls == 1 {
                    buf[0] = b'a';
                    Ok(1)
                } else {
                    Err(io::Error::from(io::ErrorKind::ConnectionReset))
                }
            },
            &mut [0; 6],
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
    }
}
