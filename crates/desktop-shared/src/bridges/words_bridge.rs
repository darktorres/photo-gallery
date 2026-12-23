//! The cxx-qt bridge of [`crate::words`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::words_state::WordsRust;

/// The `Words` QObject: the words QML shows that Rust makes.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// The Qt string the words, and the ids they are looked up by, are passed as.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type Words = super::WordsRust;
    }

    unsafe extern "RustQt" {
        /// The symbol of a rating (0 to 5; out of range is clamped).
        #[qinvokable]
        #[cxx_name = "ratingSymbol"]
        fn rating_symbol(self: &Words, rating: i32) -> QString;

        /// The symbol of a verdict (0 none, 1 reject, 2 maybe, 3 pick); a code outside that shows nothing.
        #[qinvokable]
        #[cxx_name = "verdictSymbol"]
        fn verdict_symbol(self: &Words, verdict: i32) -> QString;

        /// The symbol of the fix mark (the "needs work" flag).
        #[qinvokable]
        #[cxx_name = "fixSymbol"]
        fn fix_symbol(self: &Words) -> QString;

        /// A time in whole seconds: m:ss, or h:mm:ss from an hour.
        #[qinvokable]
        #[cxx_name = "timecode"]
        fn timecode(self: &Words, seconds: i32) -> QString;

        /// A count with its thousands grouped (1,234,567): the one formatter every count on screen goes through. A
        /// negative count shows as 0.
        #[qinvokable]
        #[cxx_name = "count"]
        fn count(self: &Words, n: i32) -> QString;

        /// The words of the literal `id` (an entry of `ui.ftl`, which starts with `ui-`).
        #[qinvokable]
        #[cxx_name = "text"]
        fn text(self: &Words, id: &QString) -> QString;

        /// The words of the literal `id`, which chooses its plural form by `count` and shows `value` and `second`
        /// (the entry names them `$text` and `$other`; a number is passed as text).
        #[qinvokable]
        #[cxx_name = "phrase"]
        fn phrase(self: &Words, id: &QString, count: f64, value: &QString, second: &QString) -> QString;
    }
}
