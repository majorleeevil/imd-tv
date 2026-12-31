//! When to say a channel can't be played.

/// `idle`: mpv has nothing open. `since_play` is in seconds.
pub fn cant_play(idle: bool, since_play: f32, had_picture: bool) -> bool {
    (idle && since_play >= 1.0) || (!had_picture && since_play >= 15.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_is_fine() {
        assert!(!cant_play(false, 60.0, true));
    }

    #[test]
    fn a_new_channel_gets_time_to_start() {
        assert!(!cant_play(true, 0.5, false));
        assert!(!cant_play(false, 14.9, false));
    }

    #[test]
    fn given_up_or_never_started() {
        assert!(cant_play(true, 1.0, false));
        assert!(cant_play(true, 60.0, true));
        assert!(cant_play(false, 15.0, false));
    }
}
