//! Reads the encoder's output. It's FLV because that says how long each
//! picture is before the picture: with bare H.264 the end of one only shows
//! once the next begins.

use std::io::{self, Read};

const START_CODE: [u8; 4] = [0, 0, 0, 1];
const VIDEO: u8 = 9;

/// One picture, as Annex B.
pub struct Picture {
    pub keyframe: bool,
    pub data: Vec<u8>,
}

pub struct Reader<R> {
    from: R,
    /// The parameter sets, which FLV has once and viewers need with every
    /// keyframe.
    parameters: Vec<u8>,
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the encoder's output is malformed")
}

/// Takes `N` bytes off the front.
fn take<const N: usize>(data: &mut &[u8]) -> io::Result<[u8; N]> {
    let (taken, rest) = data.split_first_chunk::<N>().ok_or_else(malformed)?;
    *data = rest;
    Ok(*taken)
}

fn take_unit<'a>(data: &mut &'a [u8], length: usize) -> io::Result<&'a [u8]> {
    let (taken, rest) = data.split_at_checked(length).ok_or_else(malformed)?;
    *data = rest;
    Ok(taken)
}

/// The SPS and PPS of an `AVCDecoderConfigurationRecord`.
fn parameters(mut record: &[u8]) -> io::Result<Vec<u8>> {
    let [.., lengths, sequence_sets] = take::<6>(&mut record)?;
    if lengths & 3 != 3 {
        return Err(malformed()); // Lengths of other than 4 bytes.
    }
    let mut sets = Vec::new();
    let mut read = |count: u8, record: &mut &[u8]| {
        for _ in 0..count {
            let length = u16::from_be_bytes(take(record)?);
            sets.extend(START_CODE);
            sets.extend(take_unit(record, usize::from(length))?);
        }
        io::Result::Ok(())
    };
    read(sequence_sets & 31, &mut record)?;
    let [picture_sets] = take(&mut record)?;
    read(picture_sets, &mut record)?;
    Ok(sets)
}

impl<R: Read> Reader<R> {
    pub fn new(mut from: R) -> io::Result<Self> {
        // The header, and the length of the tag before the first: none.
        let mut header = [0; 13];
        from.read_exact(&mut header)?;
        if !header.starts_with(b"FLV") {
            return Err(malformed());
        }
        Ok(Self { from, parameters: Vec::new() })
    }

    /// The next picture, once all of it is here.
    pub fn next(&mut self) -> io::Result<Picture> {
        loop {
            let mut tag = [0; 11];
            self.from.read_exact(&mut tag)?;
            let length = u32::from_be_bytes([0, tag[1], tag[2], tag[3]]) as usize;
            // Its own length comes again after it.
            let mut body = vec![0; length + 4];
            self.from.read_exact(&mut body)?;
            body.truncate(length);
            if tag[0] != VIDEO {
                continue;
            }
            let mut data = body.as_slice();
            let [kind, packet, ..] = take::<5>(&mut data)?;
            match packet {
                0 => self.parameters = parameters(data)?,
                1 => {
                    let keyframe = kind >> 4 == 1;
                    let mut picture = Vec::with_capacity(data.len() + self.parameters.len());
                    if keyframe {
                        picture.extend(&self.parameters);
                    }
                    while !data.is_empty() {
                        let length = u32::from_be_bytes(take(&mut data)?) as usize;
                        picture.extend(START_CODE);
                        picture.extend(take_unit(&mut data, length)?);
                    }
                    return Ok(Picture { keyframe, data: picture });
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(kind: u8, body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len()).unwrap().to_be_bytes();
        [&[kind], &length[1..], &[0; 7], body, &[0; 4]].concat()
    }

    #[test]
    fn a_keyframe_comes_with_its_parameters() {
        let record = [1, 77, 0, 40, 0xff, 0xe1, 0, 2, 0x67, 9, 1, 0, 1, 0x68];
        let file = [
            b"FLV\x01\x01\0\0\0\x09\0\0\0\0".to_vec(),
            tag(18, b"about it"),
            tag(9, &[&[0x17, 0, 0, 0, 0], record.as_slice()].concat()),
            tag(9, &[0x17, 1, 0, 0, 0, 0, 0, 0, 2, 0x65, 5]),
            tag(9, &[0x27, 1, 0, 0, 0, 0, 0, 0, 1, 0x41, 0, 0, 0, 1, 0x41]),
            tag(9, &[0x27, 1, 0, 0, 0, 0, 0, 0, 9, 0x41]),
        ]
        .concat();
        let mut reader = Reader::new(file.as_slice()).unwrap();
        let first = reader.next().unwrap();
        assert!(first.keyframe);
        assert_eq!(first.data, [0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 5]);
        let second = reader.next().unwrap();
        assert!(!second.keyframe);
        assert_eq!(second.data, [0, 0, 0, 1, 0x41, 0, 0, 0, 1, 0x41]);
        assert!(reader.next().is_err(), "longer than its tag");
        assert!(reader.next().is_err(), "the end");
        assert!(Reader::new(b"RIFF and so on".as_slice()).is_err());
    }
}
