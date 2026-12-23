//! Platforms without a decoder yet: takes pictures and shows none, enough
//! to try everything else on.

use super::{Pictures, Progress};

pub fn decode(pictures: &Pictures, progress: &Progress) {
    for picture in pictures {
        progress.decoding(&picture);
        progress.shown(progress.decoded(picture.timestamp));
    }
}
