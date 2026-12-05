//! The state of the `Words` QObject: the bridge's backing struct. It holds nothing; the words are the client's.

/// The `Words` object's state: nothing, since the words are the client's.
#[derive(Default)]
pub struct WordsRust;
