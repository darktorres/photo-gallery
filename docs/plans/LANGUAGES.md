# The app in more than one language

> Record: content as of commit `26a39a84`, 2026-12-25.

What is missing until the app can be shown in a second language, Brazilian Portuguese (pt-BR). English stays the source: a text without a translation shows in English, never as a code. The order is in the [roadmap](../ROADMAP.md): phase 5 in stage 2, the rest under Later.

## Status

| Phase | What | State |
|---|---|---|
| 1 | The rest of the texts out of the code | Partly built |
| 2 | Choosing the language, with English behind it | Not begun |
| 3 | The check of a translation | Not begun |
| 4 | pt-BR, and changing the language while the app runs | Not begun |
| 5 | The app's own errors as codes, not as English text | Partly built. Stage 2 |
| 6 | Languages written from right to left | Only when one is wanted |
| 8 | The web client | With its design |

**The owner:** reviews pt-BR and its word list, and accepts the smallest width of the window once it is measured.

## What there is

- **Fluent** holds the words, in `crates/wording/locales/en/text.ftl` (339 entries) and `ui.ftl` (315). Rust reaches them by `pg_wording`, QML by `words.text`, `words.phrase` and `words.count`. Tests hold the entries equal to what the code uses.
- **The language is fixed:** `words.rs` says `"en"`. `--locale=pseudo` shows accented, longer texts for tests.
- **Notifications** are stored as a code with values and are worded when shown, so they follow the language by themselves.
- **Numbers** have one format, with an English comma (`group_digits`). **Dates** are `YYYY-MM-DD`.
- Fluent's own `NUMBER()` in the version used doesn't change separators, and `DATETIME()` doesn't exist. The comment in `words.rs` that names both is wrong.

## Decided

- **What is never translated:** codes and names of settings, paths, file names, names of saved views, the log, the name "Photo Gallery", and the fixed parts of file names that the app makes.
- **What Windows, ExifTool or FFmpeg says** stays as it came, as a detail inside a translated sentence. The app never changes ExifTool's language, since it reads its answers. Rows stored earlier keep their text.
- **Dates** stay `YYYY-MM-DD` in every language, since the filter reads only that.
- **The language** is kept for each computer, in the preferences, not in the catalog.
- **No service for translators.** The files are changed by pull requests, and the check runs with the tests. Pontoon is looked at again if there is ever a community of translators.
- **The website** gets a page for each language once the second one ships.
- Windows' folder dialog keeps Windows' language.

**The rule for a new text:** it is an entry, in the same change, with its values as arguments. No sentence is joined from pieces in Rust or QML. A sign may stand in the code only if it is the same in every language.

## Phase 1. The rest of the texts

- The reasons for which an option of the command line is refused (`crates/desktop-shared/src/command_line.rs`), and a saved view that isn't there (`controller.rs`).
- Errors about the data folder, before the preferences can be read (`crates/platform/src/dirs.rs`). They use Windows' language.
- The words for a drive that is away and for writes that wait, and the separators and signs in QML ([OPEN_ITEMS](OPEN_ITEMS.md)).
- Every label with a fixed width cuts its text with "…" (`elide`), and the test on QML's texts (`crates/desktop-shared/src/qml_text.rs`) asks for it. The pictures in the longer test language are compared too, no longer only made.
- **The narrowest window:** the width at which nothing is cut, in English and in the test language, rounded up to 8 pixels. Today it is 760 by 480, not measured.

## Phase 2. Choosing the language

- **The order:** `--locale=<tag>`; the language in the preferences (`language`, empty for "as the system"); Windows' list of display languages (`GetUserPreferredUILanguages`, not the regional format); English. In the list, the first exact match counts, else the first with the same main language. Only an unknown tag on the command line is an error, and it is shown.
- **One table** names the languages and their files, all built into the program.
- **For each text:** if the chosen language has no entry, or it fails to format, the English one is shown, and that is logged once.
- **Numbers:** a small table by hand, with the separator of thousands and of decimals for each language. Every number that is shown goes through it as text. The number itself only chooses the plural form.
- **Paths** are wrapped in invisible marks for the direction of writing, in one function for all texts, as notifications already do.
- **Tests:** each step of the order; a missing and a broken entry; numbers in each language; preferences without the new field; today's pictures don't change.

## Phase 3. The check of a translation

A test goes through every language in the table:

1. Each file can be read. An error in it is a failure.
2. Entries that English has and the language lacks are listed as untranslated. One that English lacks is a failure.
3. The variables of an entry are those the code gives, and all of them are used.
4. Each choice covers the values the code sends. For plurals, the rules are asked for all numbers from 0 to 1,000, and each form that comes up must be there, since a missing one falls back without a word.
5. Every entry formats with sample values.

A language with one mistake of each kind, kept in the test, shows that the check works. A list of the app's terms, `GLOSSARY.md` beside the files, is for people.

## Phase 4. pt-BR, and the change while running

- The two files and the word list, with the owner's review.
- **A row in the settings:** "As the system", then each language by its own name. It changes at once.
- For that: a counter that each thread compares, to build its words anew; a property on `Words` that every binding reads, since a call from QML is else made only once; and texts kept in Rust (the line about the selection, the message at the bottom, rows of the inbox) are made again.
- Reference pictures for each language (`tools/compare_shots.py` knows one set today).
- **Done when** a changed language gives the same pictures as a start in that language.

## Phase 5. The app's own errors

Each gets a code and values, and the client words it. What another program said stands beside it as recorded.

| Where | Today |
|---|---|
| `pg_app::Error` (`Original`, `Undecodable`, `Failed`), `ReadError::Unopened` | English text |
| The `error` fields of the notifications, `Carried::Nothing.reason`, `CatalogRebuilt.why`, `CacheStartedOver.detail`, `CacheDisabled.error` (`crates/model/src/notice.rs`) | English text, some of it the app's own |
| `Unlaned::Unknown.error`, `CatalogRefusal::Drift.why`, `PathRules.detail` | English text |
| The columns `error` of `analysis`, `file_failures`, `file_writes` and `folder_failures` | Text without a code. RM12 needs one |
| The damage of a database file (`crates/dbfile/src/judge.rs`) | English text |
| Refusals of a crop (`crates/edit/src/crop.rs`), a damaged BMP or GIF (`crates/codec/src/rewrite`) | English text |
| FFmpeg's wrapper: no decoder, out of memory, no picture size (`crates/video`) | English text beside FFmpeg's own |
| ExifTool's wrapper: not started, no answer, not written (`crates/exiftool`) | English text beside ExifTool's own |
| The folder dialog (`crates/platform/src/picker.rs`) | English text |
| The search by picture, a busy scan (`ScanError::Busy`), refused folders | Codes already |

- The common errors of the system (not found, no access, in use, disk full, no answer) get words of the app's own, with Windows' text as the detail. Windows' text is in Windows' language, not the app's.
- The comments in `notice.rs` and `refusal.rs` that say nothing stored is English are made right.

## Phase 6. From right to left

Mirroring of the whole window, the few fixed positions made relative (`FolderTree.qml`, `GalleryGrid.qml`), the marks of phase 2 for every value, and a decision whether the arrow keys turn round. Fonts for such scripts, and for Chinese, Japanese, Korean and Indian ones, come from Windows. Each new language is looked at in pictures, and a font is shipped only if signs are missing.

## Phase 8. The web client

It uses the same files. Whether Fluent also runs there, and in which form, belongs to its design. The browser's list of languages takes the place of Windows', and the choice is kept in the browser.

## Libraries

`fluent-bundle` 0.16 and what it needs pass `cargo deny`. Plural rules are there for every language looked at (73).
