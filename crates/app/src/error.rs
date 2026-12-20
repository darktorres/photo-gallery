//! The app's errors. A caller that branches gets a variant; the rest carry the text of what failed, causes included
//! (the image, file and cache layers report their own typed errors, whose text is taken here with its causes).

/// The app's errors: a variant for each case a caller branches on, and the text of anything else.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The catalog failed (see `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The file is not in the catalog.
    #[error("unknown file {}", .0.get())]
    UnknownFile(pg_model::ids::FileId),
    /// A write of the app's into the file was still in progress when the wait for it ended.
    #[error("file {} is being rewritten", .0.get())]
    Rewriting(pg_model::ids::FileId),
    /// The original can't be read (offline, gone): why.
    #[error("original unavailable: {0}")]
    Original(String),
    /// The original was read and doesn't decode (damaged, cut short, a format the decoder can't take): why.
    #[error("the original doesn't decode: {0}")]
    Undecodable(String),
    /// A folder not added to the library, because the scanner refuses it (`LibraryService::add_folder`): the folder, and
    /// why. The front end words it (the notice `FolderRefused`); this text names the reason by its code.
    #[error("{} can't be added: {reason}", pg_platform::native::PATH_RULES.display(folder))]
    FolderRefused {
        /// The folder that was refused.
        folder: pg_model::rules::Path,
        /// Why the scanner refuses it.
        reason: pg_model::refusal::RefusedReason,
    },
    /// A folder not added because its path can't be opened, or isn't one. The front end words it (the client's
    /// `Message::PathUnreadable` and `Message::NotAPath`).
    #[error(transparent)]
    FolderPath(pg_platform::names::NormalizeError),
    /// The catalog folder doesn't exist, and isn't made here (`Layout::ensure_catalog_dir`): most likely its drive isn't
    /// connected. The folder is named; nothing was made.
    #[error("{} not found - is the drive connected?", .0.display())]
    FolderMissing(std::path::PathBuf),
    /// Anything else a lower layer failed with.
    #[error("{0}")]
    Failed(String),
}

/// The app's result: its error by default.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The catalog file's path and why it was refused, when the catalog failed that way (`pg_catalog::Error::refusal`).
    pub fn catalog_refusal(&self) -> Option<(&str, &pg_model::refusal::CatalogRefusal)> {
        match self {
            Error::Catalog(e) => e.refusal(),
            _ => None,
        }
    }

    /// Whether the app did not open because its open was stopped (`PrepareWatch::stopped`): nothing failed, and the next
    /// open goes on from there.
    pub fn is_stop(&self) -> bool {
        matches!(self, Error::Catalog(e) if e.is_stop())
    }
}

/// Why a catalog read gave no result (`crate::reader`): the catalog's error, or one of the reader's own two cases.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The catalog's error: the read failed, or a newer one took its place (`Interrupted`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The read panicked (the panic hook logged it); the reader goes on serving the others.
    #[error("the catalog read failed (an internal error)")]
    Panicked,
    /// The reader's connection couldn't be opened: why.
    #[error("the catalog can't be opened: {0}")]
    Unopened(String),
}

impl From<ReadError> for Error {
    fn from(e: ReadError) -> Error {
        match e {
            ReadError::Catalog(e) => Error::Catalog(e),
            e => failed(e),
        }
    }
}

/// The error of a lower layer, as its text (`pg_model::error::chain`: the causes included).
pub(crate) fn failed(e: impl std::error::Error + 'static) -> Error {
    Error::Failed(pg_model::error::chain(&e))
}

/// The original can't be read (offline, gone): [`Error::Original`], with the lower layer's text (the causes included).
/// Its `Display` adds "original unavailable: ", so the text given here doesn't say it.
pub(crate) fn original(e: impl std::error::Error + 'static) -> Error {
    Error::Original(pg_model::error::chain(&e))
}

/// What a maker's failure is for the app: the original unavailable when it couldn't be read, else it doesn't decode.
pub(crate) fn made_error(e: pg_render::maker::MakeError) -> Error {
    match e {
        pg_render::maker::MakeError::Unreadable(e) => original(e),
        pg_render::maker::MakeError::Undecodable(e) => Error::Undecodable(pg_model::error::chain(&e)),
    }
}
