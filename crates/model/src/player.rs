//! Why an animation's playback stopped short, as a typed reason. The player's thread names it, and the window words it
//! (`pg_wording::player_error`): the player never holds English text of its own.

use alloc::string::String;

/// The reason an animation could not be played as far as it goes. What was shown before it stays on the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerError {
    /// The file's bytes could not be read or given. `text` is the cause, as text.
    Unreadable {
        /// The cause, as text.
        text: String,
    },
    /// The animation's frames could not be decoded at all. `text` is the cause, as text.
    Undecodable {
        /// The cause, as text.
        text: String,
    },
    /// A frame could not be decoded: the frames before it still loop. `text` is the cause, as text.
    FrameUndecodable {
        /// The cause, as text.
        text: String,
    },
    /// The player's thread could not start. `text` is the cause, as text.
    ThreadNotStarted {
        /// The cause, as text.
        text: String,
    },
    /// The player's thread stopped on a panic, so the animation is no longer played.
    Crashed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_carries_its_cause_and_a_crash_has_none() {
        let read = PlayerError::Unreadable { text: "denied".into() };
        assert_eq!(read.clone(), read);
        assert_ne!(read, PlayerError::Crashed);
    }
}
