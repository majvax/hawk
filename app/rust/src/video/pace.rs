//! Keeping the delay from building up where drawing waits for the screen.
//!
//! Pictures pile up while the decoder starts, or when the network delivers
//! a second's worth at once. With as many pictures a second as the screen
//! draws, drawing them all would keep that pile, and its delay, for good.
//! Decoding is much quicker than that, so catching up is a matter of not
//! drawing for a moment.

use std::time::Duration;

/// How much later than usual is late.
const LATE: Duration = Duration::from_millis(40);

/// This many late pictures in a row aren't a hiccup that passes by itself.
const LATE_PICTURES: u32 = 6;

/// Caught up once this close to usual.
const CLOSE: Duration = Duration::from_millis(10);

/// Or once this many in a row weren't any sooner: this is what's usual now.
const NO_SOONER: u32 = 8;

pub struct Pace {
    /// While catching up, the shortest delay since it began.
    catching_up: Option<Duration>,
    /// The shortest delay lately: what the decoder itself needs.
    usual: Duration,
    /// Pictures in a row that were late, or no sooner.
    in_a_row: u32,
}

impl Default for Pace {
    /// Catching up with what came while the decoder started.
    fn default() -> Self {
        Self { catching_up: Some(Duration::MAX), usual: Duration::ZERO, in_a_row: 0 }
    }
}

impl Pace {
    /// Whether to draw a picture that's out of the decoder this long after
    /// it arrived.
    pub fn should_draw(&mut self, delay: Duration) -> bool {
        if let Some(shortest) = self.catching_up {
            self.in_a_row = if delay < shortest { 0 } else { self.in_a_row + 1 };
            let shortest = shortest.min(delay);
            self.catching_up = Some(shortest);
            if delay <= self.usual + CLOSE || self.in_a_row == NO_SOONER {
                log::info!("caught up: pictures take {shortest:?}");
                *self = Self { catching_up: None, usual: shortest, in_a_row: 0 };
            }
        } else {
            self.usual = self.usual.min(delay);
            self.in_a_row = if delay > self.usual + LATE { self.in_a_row + 1 } else { 0 };
            if self.in_a_row == LATE_PICTURES {
                log::info!("late: pictures take {delay:?}, not {:?}", self.usual);
                (self.catching_up, self.in_a_row) = (Some(delay), 0);
            }
        }
        self.catching_up.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A screen and a stream of 60 a second, a decoder that needs 2 ms, and
    /// a pile of pictures. Gives back each picture's delay and whether it's
    /// drawn.
    fn play(pace: &mut Pace, pile: u32, pictures: u32) -> Vec<(Duration, bool)> {
        let mut behind = MS * 16 * pile;
        (0..pictures)
            .map(|_| {
                let delay = behind + MS * 2;
                let drawn = pace.should_draw(delay);
                if !drawn {
                    behind = behind.saturating_sub(MS * 14);
                }
                (delay, drawn)
            })
            .collect()
    }

    #[test]
    fn works_off_what_piled_up_at_the_start() {
        let played = play(&mut Pace::default(), 15, 60);
        assert!(played[30..].iter().all(|(delay, drawn)| *drawn && *delay <= MS * 2 + CLOSE), "{played:?}");
    }

    #[test]
    fn and_again_after_a_hiccup() {
        let mut pace = Pace::default();
        play(&mut pace, 0, 60);
        let played = play(&mut pace, 10, 60);
        assert!(played[30..].iter().all(|(delay, drawn)| *drawn && *delay <= MS * 2 + CLOSE), "{played:?}");
    }

    #[test]
    fn a_decoder_that_always_takes_long_still_draws() {
        let mut pace = Pace::default();
        let drawn = (0..600).filter(|_| pace.should_draw(MS * 120)).count();
        assert!(drawn > 590, "{drawn}");
    }

    #[test]
    fn one_late_picture_is_drawn() {
        let mut pace = Pace::default();
        play(&mut pace, 0, 60);
        assert!(pace.should_draw(MS * 90) && pace.should_draw(MS * 2));
    }
}
