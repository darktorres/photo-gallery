//! Paths and names as the system has them. A unit is a UTF-16 unit on Windows and a byte elsewhere, and nothing here
//! converts lossily: a name the system holds (an unpaired surrogate on NTFS, any bytes on Unix) reaches the system,
//! and the library, unchanged.
//!
//! A [`NativePath`] is what a direct Win32 call is given (the scanner's `CreateFileW`). On Windows it is NUL-terminated,
//! and a plain absolute path (`D:\…` or `\\server\share\…`, with no `/` and no `.` or `..` part) is given in the
//! verbatim form (`\\?\`, `\\?\UNC\`), whatever its length. The verbatim form is the one rule: Win32 takes it as it
//! is, where the plain form is normalized first, which drops a part's trailing dot, and the trailing dots and spaces
//! of the path's end (NTFS holds such a name, as in a folder `Acme Inc.` copied from Linux or macOS, and the plain
//! form then names `Acme Inc`, another folder or none). A stored path reaches std, FFmpeg and ExifTool through
//! `names::disk_path`, its verbatim form: the one way production code turns a catalog's path into one it opens
//! The volume calls (`GetVolumePathNameW`, `GetDriveTypeW`) take the plain form
//! (`NativePath::set_plain`, the crate's own) as they always did.
//!
//! ExifTool reads and writes a verbatim path, through its stay-open argument file and its command line alike (checked
//! with ExifTool 13.60, the Windows install, in a folder `Fotos ä.` beside `Fotos ä`; again with 13.64, the CI pin, on
//! 2026-11-25). Two readers normalize every name they are given, the
//! verbatim one too: Qt's file engine (`GetFullPathNameW`, in `QFSFileEnginePrivate::longFileName`), so the video
//! player is given the file open (`file::player_handle`); and the shell's parse, so a folder dialog starts at the
//! nearest folder whose names survive it ([`check_folder_names`], `picker::start_folder`).

use std::borrow::Cow;
#[cfg(windows)]
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use pg_model::rules::PathRules;

/// The path rules of this platform, the ones its catalogs are made under: [`PathRules::Windows`] on Windows,
/// [`PathRules::Posix`] elsewhere. The model holds both rule sets as data; which one this machine's paths follow is
/// a fact of the platform, so it is stated here.
pub const PATH_RULES: PathRules = if cfg!(windows) { PathRules::Windows } else { PathRules::Posix };

/// One unit of a native name or path: a UTF-16 unit on Windows, a byte elsewhere.
#[cfg(windows)]
pub type Unit = u16;
/// One unit of a native name or path: a UTF-16 unit on Windows, a byte elsewhere.
#[cfg(unix)]
pub type Unit = u8;

/// The separator, as a unit.
#[cfg(windows)]
pub const SEP: Unit = 0x5C; // '\'
/// The separator, as a unit.
#[cfg(unix)]
pub const SEP: Unit = b'/';

/// A path as a system call takes it: its units joined, with a NUL on Windows (and the verbatim form when it is a plain
/// absolute path). Its allocation is kept from one path to the next, so a pass builds its paths in one buffer.
#[derive(Default, Debug)]
pub struct NativePath(Vec<Unit>);

impl NativePath {
    /// `parts` concatenated into this path (the first starts it), replacing what it held: on Windows in the verbatim
    /// form when the whole path is a plain absolute one ([`verbatim`]'s rule).
    pub fn set(&mut self, parts: &[&[Unit]]) {
        self.0.clear();
        set_units(&mut self.0, parts, true);
    }

    /// `parts` concatenated in the plain form, never the verbatim one: for the volume calls, which are given the path as
    /// it was typed. A verbatim drive or UNC path is taken back to its plain form (`GetVolumePathNameW` answers
    /// `\\?\D:\` for `\\?\D:\photos`, not `D:\`). Windows only: its callers (the volume calls in dir.rs) are Windows
    /// code, so elsewhere it is dead.
    #[cfg(windows)]
    pub(crate) fn set_plain(&mut self, parts: &[&[Unit]]) {
        let joined: Vec<Unit> = parts.concat();
        self.0 = plain_of(&joined).into_owned();
        self.0.push(0);
    }

    /// The units the call is given: NUL-terminated on Windows.
    pub fn units(&self) -> &[Unit] {
        &self.0
    }
}

/// `path` set to an OS string as the system holds it: its units, exact (where a `&str` is the UTF-8 form of them).
pub fn set_os_str(path: &mut NativePath, text: &std::ffi::OsStr) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<u16> = text.encode_wide().collect();
        path.set(&[&units]);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.set(&[text.as_bytes()]);
    }
}

/// `path` for std's own calls, so they reach the file it names exactly: on Windows, the verbatim form of a plain
/// absolute path (`D:\…` to `\\?\D:\…`, `\\server\share\…` to `\\?\UNC\server\share\…`) with no `/` and no `.` or
/// `..` part; any other path (relative, on a drive without its root, already verbatim, a device path) as it is.
/// Elsewhere, the path as it is.
pub fn verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        to_verbatim(&mut units);
        PathBuf::from(std::ffi::OsString::from_wide(&units))
    }
    #[cfg(unix)]
    {
        path.to_path_buf()
    }
}

/// The device path of a drive (`C:` → `\\.\C:`), the path a raw volume read opens. This module writes the prefix, so a
/// caller that opens a volume asks for its path here.
pub fn device_of_drive(drive: &str) -> PathBuf {
    PathBuf::from(format!(r"\\.\{drive}"))
}

/// Whether `text` is a volume's GUID path, `\\?\Volume{...}` (the verbatim form of a volume root), which this module
/// writes and reads.
pub fn is_volume_guid(text: &str) -> bool {
    text.starts_with(r"\\?\Volume{")
}

/// The braced GUID of a volume's GUID path, `\\?\Volume{GUID}\` (the trailing backslash is required): the `{GUID}` text
/// between them. `None` for any other text.
pub fn volume_guid_of(path: &str) -> Option<&str> {
    path.strip_prefix(r"\\?\Volume")?.strip_suffix('\\')
}

/// A folder of a path whose name Win32 may change in the plain form of the path: it ends in a dot or a space, which
/// the normalization drops (a dot always, a space at the path's end), so the plain path names another folder (or
/// none). The shell normalizes every path it parses, the verbatim one too (it refuses that form), so a folder dialog
/// can't start in such a folder (`picker::start_folder`). A space counts wherever it is, as a path that ends at the
/// folder has it dropped too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlteredFolder {
    /// The path refused.
    pub path: PathBuf,
    /// The folder's name, as the system holds it.
    pub folder: std::ffi::OsString,
}

impl std::fmt::Display for AlteredFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: its folder {:?} ends in a dot or a space, which Windows drops from a path it normalizes",
            self.path.display(),
            self.folder.to_string_lossy()
        )
    }
}

impl std::error::Error for AlteredFolder {}

/// Whether every folder of `path` (each part before its last) reaches the folder it names in the plain form: an
/// [`AlteredFolder`] for the first that ends in a dot or a space (the parts `.` and `..` are not names, and pass).
#[cfg(windows)]
pub fn check_folder_names(path: &Path) -> Result<(), AlteredFolder> {
    let Some(parent) = path.parent() else { return Ok(()) };
    for part in parent.components() {
        if let std::path::Component::Normal(name) = part
            && altered(name)
        {
            return Err(AlteredFolder { path: path.to_path_buf(), folder: name.to_os_string() });
        }
    }
    Ok(())
}

/// Always `Ok` off Windows, where no path is normalized.
#[cfg(unix)]
pub fn check_folder_names(_path: &Path) -> Result<(), AlteredFolder> {
    Ok(())
}

/// A name the Win32 normalization may change: one that ends in a dot or a space.
#[cfg(windows)]
fn altered(name: &OsStr) -> bool {
    name.as_encoded_bytes().last().is_some_and(|&b| b == b'.' || b == b' ')
}

#[cfg(windows)]
fn set_units(out: &mut Vec<Unit>, parts: &[&[Unit]], verbatim: bool) {
    for part in parts {
        out.extend_from_slice(part);
    }
    if verbatim {
        to_verbatim(out);
    }
    out.push(0);
}

#[cfg(unix)]
fn set_units(out: &mut Vec<Unit>, parts: &[&[Unit]], _verbatim: bool) {
    for part in parts {
        out.extend_from_slice(part);
    }
}

/// The verbatim prefix, `\\?\`, in ASCII. The helpers below take it in either unit (a `u8` path's bytes, a `u16` path's
/// UTF-16 units), so this module is the one place the prefix is written.
const VERBATIM: &[u8] = br"\\?\";
/// What a verbatim share has after the prefix: `\\?\UNC\server` is the verbatim form of `\\server`.
const UNC: &[u8] = br"UNC\";
#[cfg(windows)]
const DEVICE: &[Unit] = &[0x5C, 0x5C, 0x2E, 0x5C]; // \\.\

/// Whether `path` starts with the ASCII `prefix`, in its units.
fn starts_with_ascii<U>(path: &[U], prefix: &[u8]) -> bool
where
    U: Copy + PartialEq + From<u8>,
{
    path.len() >= prefix.len() && path.iter().zip(prefix).all(|(&unit, &b)| unit == U::from(b))
}

/// `path` after the ASCII `prefix`, when it starts with it; `None` otherwise.
fn strip_ascii<'a, U>(path: &'a [U], prefix: &[u8]) -> Option<&'a [U]>
where
    U: Copy + PartialEq + From<u8>,
{
    if starts_with_ascii(path, prefix) { path.get(prefix.len()..) } else { None }
}

/// The units of an ASCII string, in the unit type of the path it joins.
fn ascii<U: From<u8>>(text: &[u8]) -> Vec<U> {
    text.iter().map(|&b| U::from(b)).collect()
}

/// Whether `path` starts with a drive root, `X:\` (an ASCII letter, a colon, a separator).
fn drive_root<U>(path: &[U]) -> bool
where
    U: Copy + PartialEq + From<u8>,
    u8: TryFrom<U>,
{
    matches!(path, [letter, colon, sep, ..]
        if *colon == U::from(b':')
            && *sep == U::from(b'\\')
            && u8::try_from(*letter).is_ok_and(|b| b.is_ascii_alphabetic()))
}

/// A volume's name as `QueryDosDevice` takes it: its GUID path without the verbatim prefix and the trailing backslash
/// (`\\?\Volume{GUID}\` is `Volume{GUID}`). Text without the prefix is only trimmed of the backslash.
pub fn volume_name_of(text: &str) -> &str {
    text.trim_start_matches(r"\\?\").trim_end_matches('\\')
}

/// `path` without its verbatim prefix, where the plain form has one: `\\?\D:\…` is `D:\…`, and `\\?\UNC\server\…` is
/// `\\server\…`. Any other path is as it is: a volume's GUID path (`\\?\Volume{…}\`) has no plain form, so it keeps its
/// prefix. Generic over the unit, `u16` for the volume calls and the shell, `u8` for the catalog's paths.
pub fn plain_of<U>(path: &[U]) -> Cow<'_, [U]>
where
    U: Copy + PartialEq + From<u8>,
    u8: TryFrom<U>,
{
    let Some(rest) = strip_ascii(path, VERBATIM) else {
        return Cow::Borrowed(path);
    };
    if drive_root(rest) {
        return Cow::Borrowed(rest);
    }
    if let Some(share) = strip_ascii(rest, UNC) {
        let mut plain: Vec<U> = ascii(br"\\");
        plain.extend_from_slice(share);
        return Cow::Owned(plain);
    }
    Cow::Borrowed(path)
}

/// `path` in the verbatim form of a drive path: `D:\…` becomes `\\?\D:\…`. Any other path is as it is. The inverse of
/// [`plain_of`] for a drive.
pub fn verbatim_drive<U>(path: &[U]) -> Vec<U>
where
    U: Copy + PartialEq + From<u8>,
    u8: TryFrom<U>,
{
    if !drive_root(path) {
        return path.to_vec();
    }
    let mut out: Vec<U> = ascii(VERBATIM);
    out.extend_from_slice(path);
    out
}

/// A `/`, which the verbatim form does not take as a separator.
#[cfg(windows)]
const SLASH: Unit = 0x2F;
/// A `.`: a name's trailing dot, which the plain form drops.
#[cfg(windows)]
const DOT: Unit = 0x2E;
/// A `:`, after a drive letter.
#[cfg(windows)]
const COLON: Unit = 0x3A;

/// How a path is given in the verbatim form.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// As it is: not a plain absolute path.
    Plain,
    /// `D:\…`: `\\?\` goes in front.
    Drive,
    /// `\\server\share\…`: its leading `\\` becomes `\\?\UNC\`.
    Unc,
}

/// The form `path` (its units, no NUL) takes: verbatim only for a plain absolute path whose parts are all names. A
/// `/` (the verbatim form doesn't take it as a separator), a `.` or `..` part, or an empty part before the last (all
/// of which the plain form resolves, and the verbatim form would take literally) keep it plain.
#[cfg(windows)]
fn form_of(path: &[Unit]) -> Form {
    if path.contains(&SLASH) || starts_with_ascii(path, VERBATIM) || path.starts_with(DEVICE) {
        return Form::Plain;
    }
    let (form, rest) = if let Some(rest) = path.strip_prefix(&[SEP, SEP][..]) {
        if rest.is_empty() {
            return Form::Plain;
        }
        (Form::Unc, rest)
    } else if let [letter, COLON, SEP, rest @ ..] = path
        && u8::try_from(*letter).is_ok_and(|b| b.is_ascii_alphabetic())
    {
        (Form::Drive, rest)
    } else {
        return Form::Plain;
    };
    let mut parts = rest.split(|&u| u == SEP).peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        if (part.is_empty() && !last) || part == [DOT] || part == [DOT, DOT] {
            return Form::Plain;
        }
    }
    form
}

/// `path` (its units, no NUL) put in its verbatim form, in place, where [`form_of`] says it takes one.
#[cfg(windows)]
fn to_verbatim(path: &mut Vec<Unit>) {
    match form_of(path) {
        Form::Plain => {}
        Form::Drive => *path = verbatim_drive(path.as_slice()),
        // `\\server\share` is `\\?\UNC\server\share`: the verbatim prefix and `UNC\`, then the path after its `\\`.
        Form::Unc => {
            let mut out: Vec<Unit> = ascii(VERBATIM);
            out.extend(ascii::<Unit>(UNC));
            // The unit after the leading `\\` on: `form_of` takes a share only when a name follows it.
            out.extend_from_slice(path.get(2..).unwrap_or_default());
            *path = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn wide(s: &str) -> Vec<Unit> {
        s.encode_utf16().collect()
    }

    /// `s` as the system is given it: UTF-16 with its NUL.
    #[cfg(windows)]
    fn nul(s: &str) -> Vec<Unit> {
        wide(s).into_iter().chain([0]).collect()
    }

    #[cfg(windows)]
    #[test]
    fn absolute_paths_are_verbatim_whatever_their_length() {
        let mut path = NativePath::default();
        path.set(&[&wide(r"D:\a")[..], &[SEP][..], &wide("b.jpg")[..]]);
        assert_eq!(path.units(), nul(r"\\?\D:\a\b.jpg"));
        // The drive root keeps its separator.
        path.set(&[&wide("D:")[..], &[SEP][..]]);
        assert_eq!(path.units(), nul(r"\\?\D:\"));
        let dir = "x".repeat(250);
        path.set(&[&wide(&format!(r"D:\{dir}"))[..], &[SEP][..], &wide("b.jpg")[..]]);
        assert_eq!(path.units(), nul(&format!(r"\\?\D:\{dir}\b.jpg")));
        path.set(&[&wide(r"\\nas\photos")[..], &[SEP][..], &wide("b.jpg")[..]]);
        assert_eq!(path.units(), nul(r"\\?\UNC\nas\photos\b.jpg"));
        // Already verbatim, or a device path: as it is.
        let already = format!(r"\\?\D:\{dir}");
        path.set(&[&wide(&already)[..]]);
        assert_eq!(path.units(), nul(&already));
        let device = format!(r"\\.\D:\{dir}");
        path.set(&[&wide(&device)[..]]);
        assert_eq!(path.units(), nul(&device));
    }

    #[cfg(windows)]
    #[test]
    fn the_whole_path_decides_its_form() {
        // The first part alone is not a path the rule can judge: the joined units are.
        let mut path = NativePath::default();
        path.set(&[&wide("D:")[..], &wide(r"\a")[..], &[SEP][..], &wide("b.jpg")[..]]);
        assert_eq!(path.units(), nul(r"\\?\D:\a\b.jpg"));
        path.set(&[&wide(r"D:\a")[..], &wide("/b.jpg")[..]]);
        assert_eq!(path.units(), nul(r"D:\a/b.jpg"), "a slash anywhere keeps it plain");
    }

    // The volume calls get the plain form of a drive or UNC path, verbatim or not, and a volume's GUID path as it is.
    #[cfg(windows)]
    #[test]
    fn the_volume_calls_get_the_plain_form() {
        let mut path = NativePath::default();
        path.set_plain(&[&wide(r"\\?\D:\photos")[..]]);
        assert_eq!(path.units(), nul(r"D:\photos"));
        path.set_plain(&[&wide(r"D:\photos")[..]]);
        assert_eq!(path.units(), nul(r"D:\photos"));
        path.set_plain(&[&wide(r"\\?\UNC\nas\photos")[..]]);
        assert_eq!(path.units(), nul(r"\\nas\photos"));
        path.set_plain(&[&wide(r"\\?\Volume{4ea5b958-f73e-44e2-81cb-64a4c313cb29}\")[..]]);
        assert_eq!(path.units(), nul(r"\\?\Volume{4ea5b958-f73e-44e2-81cb-64a4c313cb29}\"));
    }

    #[cfg(windows)]
    #[test]
    fn other_paths_are_used_as_they_are() {
        let mut path = NativePath::default();
        let plain = [r"a\b.jpg", r"D:a\b.jpg", r"\a\b.jpg", r"D:\a/b.jpg", r"D:\a\..\b.jpg", r"D:\a\.\b.jpg"];
        for plain in plain.into_iter().chain([r"D:\a\\b"]) {
            path.set(&[&wide(plain)[..]]);
            assert_eq!(path.units(), nul(plain), "{plain}");
        }
        // The volume calls are given the path as it is.
        path.set_plain(&[&wide(r"D:\a")[..], &[SEP][..]]);
        assert_eq!(path.units(), nul(r"D:\a\"));
    }

    #[cfg(windows)]
    #[test]
    fn std_paths_take_the_same_rule() {
        assert_eq!(verbatim(Path::new(r"D:\Acme Inc.\a.jpg")), Path::new(r"\\?\D:\Acme Inc.\a.jpg"));
        assert_eq!(verbatim(Path::new(r"\\nas\photos\a.jpg")), Path::new(r"\\?\UNC\nas\photos\a.jpg"));
        assert_eq!(verbatim(Path::new(r"a\b.jpg")), Path::new(r"a\b.jpg"));
        assert_eq!(verbatim(Path::new("D:/a/b.jpg")), Path::new("D:/a/b.jpg"));
    }

    // A folder whose name ends in a dot is the folder it names in the verbatim form, and not its sibling without the
    // dot, which the plain form reaches.
    #[cfg(windows)]
    #[test]
    fn a_folder_with_a_trailing_dot_is_reached_verbatim() {
        let dir = std::path::absolute(crate::testing::run_folder("scratch_platform", "trailing-dot").unwrap()).unwrap();
        let dotted = dir.join("Acme Inc.");
        let sibling = dir.join("Acme Inc");
        std::fs::create_dir_all(verbatim(&dotted)).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(verbatim(&dotted.join("a.jpg")), b"dotted").unwrap();
        std::fs::write(sibling.join("a.jpg"), b"sibling").unwrap();
        assert_eq!(std::fs::read(verbatim(&dotted.join("a.jpg"))).unwrap(), b"dotted");
        assert_eq!(std::fs::read(dotted.join("a.jpg")).unwrap(), b"sibling", "the plain form drops the dot");
        let mut native = NativePath::default();
        set_os_str(&mut native, dotted.join("a.jpg").as_os_str());
        let file = crate::file::open_read(&native).unwrap();
        assert_eq!(std::io::read_to_string(file).unwrap(), "dotted");
        let _ = std::fs::remove_dir_all(verbatim(&dir));
    }

    #[test]
    fn a_folder_ending_in_a_dot_or_a_space_is_refused_on_windows() {
        let refused = check_folder_names(Path::new(r"D:\Acme Inc.\a.jpg"));
        let spaced = check_folder_names(Path::new(r"D:\a \b\c.jpg"));
        if cfg!(windows) {
            assert_eq!(refused.unwrap_err().folder, "Acme Inc.");
            assert_eq!(spaced.unwrap_err().folder, "a ");
        } else {
            assert!(refused.is_ok() && spaced.is_ok(), "no path is normalized off Windows");
        }
        // The file's own name, and the `.` and `..` parts, are not folders' names.
        assert!(check_folder_names(Path::new(r"D:\a\b.")).is_ok());
        assert!(check_folder_names(Path::new(r"D:\a\..\b.jpg")).is_ok());
        assert!(check_folder_names(Path::new(r"D:\a\b.jpg")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn units_are_the_bytes_as_they_are() {
        let mut path = NativePath::default();
        path.set(&[&b"/a/"[..], &[0xFF, b'b'][..]]);
        assert_eq!(path.units(), b"/a/\xFFb");
        assert_eq!(verbatim(Path::new("/a/b.")), Path::new("/a/b."));
    }

    /// The plain form and the drive's verbatim form, in bytes and in UTF-16 units: the one rule for both widths. A
    /// volume's GUID path keeps its prefix, since it has no plain form.
    #[test]
    fn the_verbatim_rule_is_the_same_in_bytes_and_units() {
        let bytes = |s: &str| s.as_bytes().to_vec();
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        for (given, plain) in [
            (r"\\?\D:\a", r"D:\a"),
            (r"\\?\UNC\nas\photos", r"\\nas\photos"),
            (
                r"\\?\Volume{4ea5b958-f73e-44e2-81cb-64a4c313cb29}\a",
                r"\\?\Volume{4ea5b958-f73e-44e2-81cb-64a4c313cb29}\a",
            ),
            (r"D:\a", r"D:\a"),
            (r"\\nas\photos", r"\\nas\photos"),
        ] {
            assert_eq!(plain_of(&bytes(given)).into_owned(), bytes(plain), "{given}");
            assert_eq!(plain_of(&units(given)).into_owned(), units(plain), "{given}");
        }
        assert_eq!(verbatim_drive(&bytes(r"D:\a")), bytes(r"\\?\D:\a"));
        assert_eq!(verbatim_drive(&units(r"D:\a")), units(r"\\?\D:\a"));
        // Not a drive root: as it is.
        assert_eq!(verbatim_drive(&bytes(r"a\b")), bytes(r"a\b"));
        assert_eq!(verbatim_drive(&bytes(r"D:a")), bytes(r"D:a"));
    }
}
