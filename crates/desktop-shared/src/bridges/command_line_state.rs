//! The state of the `CommandLine` QObject: the bridge's backing struct. It holds nothing; the command line is read where it is parsed.

/// The `CommandLine` object's state: nothing, since the command line is read where it is parsed.
#[derive(Default)]
pub struct CommandLineRust;
