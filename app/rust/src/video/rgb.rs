//! What a graphics card does to a decoded picture, for computers without one.

/// A picture as decoders give it: brightness, then at half the size the two
/// colours, with more around it than what's to be seen.
pub struct Nv12<'a> {
    pub bytes: &'a [u8],
    /// From one row to the next.
    pub stride: usize,
    /// Of brightness, before the colours start.
    pub rows: usize,
    /// Where what's to be seen starts; even.
    pub left: usize,
    pub top: usize,
}

/// Studio-range BT.709 to the full-range RGB of a screen, as
/// agent/windows/capture/picture.cpp has it the other way round. `out` is as
/// wide as the picture, without gaps. False if something doesn't fit.
pub fn to_bgra(picture: &Nv12, width: usize, out: &mut [u8]) -> bool {
    let &Nv12 { bytes, stride, rows, left, top } = picture;
    if width == 0 || !out.len().is_multiple_of(width * 4) || left % 2 != 0 || top % 2 != 0 {
        return false;
    }
    let height = out.len() / (width * 4);
    // Colours come in pairs, so an odd width needs one more.
    let across = width.next_multiple_of(2);
    if left + across > stride || top + height > rows || bytes.len() < stride * (rows + rows.div_ceil(2)) {
        return false;
    }
    for (index, row) in out.chunks_exact_mut(width * 4).enumerate() {
        let from = (top + index) * stride + left;
        let colours = (rows + (top + index) / 2) * stride + left;
        let (brightness, _) = bytes[from..from + across].as_chunks::<2>();
        let (colours, _) = bytes[colours..colours + across].as_chunks::<2>();
        for ((pixels, brightness), colour) in row.chunks_mut(8).zip(brightness).zip(colours) {
            let (blueness, redness) = (i32::from(colour[0]) - 128, i32::from(colour[1]) - 128);
            // 65536 is 1.
            let blue = 138_438 * blueness;
            let green = -13_975 * blueness - 34_925 * redness;
            let red = 117_489 * redness;
            for (pixel, brightness) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(brightness) {
                let light = 76_309 * (i32::from(*brightness) - 16) + (1 << 15);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let byte = |value: i32| (value >> 16).clamp(0, 255) as u8;
                *pixel = [byte(light + blue), byte(light + green), byte(light + red), 255];
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Brightness and the two colours, and what they are on a screen.
    const KNOWN: [([u8; 3], [u8; 3]); 6] = [
        ([16, 128, 128], [0, 0, 0]),
        ([235, 128, 128], [255, 255, 255]),
        ([126, 128, 128], [128, 128, 128]),
        ([63, 102, 240], [255, 0, 0]),
        ([173, 42, 26], [0, 255, 0]),
        ([32, 240, 118], [0, 0, 255]),
    ];

    #[test]
    fn colours_come_out_right() {
        for ([light, blueness, redness], [red, green, blue]) in KNOWN {
            let bytes = [[light; 4].as_slice(), &[blueness, redness]].concat();
            let mut out = [0; 16];
            assert!(to_bgra(&Nv12 { bytes: &bytes, stride: 2, rows: 2, left: 0, top: 0 }, 2, &mut out));
            for pixel in out.chunks(4) {
                let near = pixel.iter().zip([blue, green, red, 255]).all(|(seen, known)| seen.abs_diff(known) <= 2);
                assert!(near, "{pixel:?} isn't {:?}", [blue, green, red]);
            }
        }
    }

    /// Decoders round sizes up to 16, and may leave gaps after the rows.
    #[test]
    fn only_what_is_to_be_seen_is_taken() {
        let (stride, rows) = (8, 6);
        let mut bytes = vec![16; stride * rows];
        bytes.resize(stride * rows * 3 / 2, 128);
        // Three by three, from the third column and row, is white.
        for row in 2..5 {
            bytes[row * stride + 2..row * stride + 5].fill(235);
        }
        let mut out = [0; 3 * 3 * 4];
        assert!(to_bgra(&Nv12 { bytes: &bytes, stride, rows, left: 2, top: 2 }, 3, &mut out));
        assert_eq!(out, [255; 36]);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let bytes = [128; 6];
        let whole = || Nv12 { bytes: &bytes, stride: 2, rows: 2, left: 0, top: 0 };
        assert!(!to_bgra(&whole(), 0, &mut []));
        assert!(!to_bgra(&whole(), 4, &mut [0; 32]));
        assert!(!to_bgra(&whole(), 2, &mut [0; 24]));
        assert!(!to_bgra(&Nv12 { bytes: &bytes[..5], ..whole() }, 2, &mut [0; 16]));
        assert!(!to_bgra(&Nv12 { top: 2, ..whole() }, 2, &mut [0; 16]));
    }
}
