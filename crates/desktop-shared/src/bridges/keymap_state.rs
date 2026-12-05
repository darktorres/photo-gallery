//! The state of the `KeyMap` QObject: the bridge's backing struct. It holds nothing; the keys are the controller's.

/// The `KeyMap` object's state: nothing, since the keys are the controller's.
#[derive(Default)]
pub struct KeyMapRust;
