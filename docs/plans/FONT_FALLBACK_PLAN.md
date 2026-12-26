# Font fallback: what Qt does at the first missing letter

> Record: content as of commit `26a39a84`, 2026-12-25.

When a text needs a character that its font lacks, Qt on Windows loads every installed font family to build its list of substitutes: once in each run, about 370 ms on the window's thread. The app's own signs name fonts that have them (`Theme.symbolFamily`, `Theme.emojiFamily`), so the start no longer pays it. Texts the app doesn't write still do: a folder's name in another script, an emoji typed into the filter. This plan fixes it in Qt.

## Status

| Part | What | State |
|---|---|---|
| 0 | A trial build that measures the gain | Not begun |
| 1 | The long part of the list is built only when it is needed. The same fonts are chosen | Not begun |
| 2 | Windows' own choice for each character (`IDWriteFontFallback`). Other fonts are chosen | Not begun |
| — | Offering both to Qt, and carrying them until then | Waits for the decisions |

**The owner decides:**

1. Whether the change is offered to Qt, and under whose account: its author signs Qt's Contribution Agreement.
2. Whether part 2 is done now or after part 1 is accepted.
3. Whether development uses a Qt of our own, as the release does, or the ready-made one, which keeps the 370 ms there. The plan assumes our own.
4. Whether the change is kept as a fork of `qtbase` or as a patch over Qt's archive.

## Where the time goes

Qt 6.12, `src/gui/text`, 191 families installed (2026-11-26):

- `QFontEngineMulti` asks for the whole list at the first character that the font lacks (`ensureFallbackFamiliesQueried`, `qfontengine.cpp`).
- The list begins with a short part that names a few families: for the script, for the style, for the user's language, then Segoe UI Emoji and Symbol (`QWindowsDirectWriteFontDatabase::fallbacksForFamily`). Then come all others, and each is opened to learn which scripts it has (`QPlatformFontDatabase::fallbacksForFamily`), about 2 ms each.
- Every sign the window needed was in the short part. The other 185 families were opened only to be ranked.
- The same list is also built for a font given as a list of families (`loadEngine`), and when a family isn't installed or an emoji needs a colour font (`findFont`).
- All of it holds the lock of the font database, so building it on another thread makes the window wait as well.

**To try it without the app,** in `qml.exe`: `Text { text: "Views ▾" }` opens 191 families, `"Views ▼"` opens 1. The logs `qt.text.font.cmap` and `qt.qpa.fonts` show it.

**What the app can't do itself:** make the list in advance (the lock), name a list of families (built at once), use the older GDI fonts (other looks, and the list is still built), add families of its own in front (the list is still built).

Known to Qt: [QTBUG-85919](https://bugreports.qt.io/browse/QTBUG-85919) (open), [QTBUG-74729](https://bugreports.qt.io/browse/QTBUG-74729), [QTBUG-71737](https://bugreports.qt.io/browse/QTBUG-71737); for part 2 [QTBUG-110935](https://bugreports.qt.io/browse/QTBUG-110935) (open).

## Part 0. The trial

- `qtbase` alone is built, shared, for the pinned version and with the features of the ready-made kit, and its `Qt6Gui.dll` replaces the one in a copy of the kit. That serves for measuring only.
- Measured in a real window, since without one Qt uses other fonts: the two lines above, the app with a sign its font lacks, and a text in a script that no short part has.
- **It holds if** a missing character costs a few milliseconds, and each character of a set of texts (the app's signs and emoji, Latin, Chinese, Japanese, Korean, Arabic, Devanagari, Thai) gets the font that Qt chooses today.

## Part 1. The long part only when needed

- `QPlatformFontDatabase` gets a second question, for the short part alone. Its default answer is empty, which leaves other systems as they are.
- `QFontEngineMulti` asks for the short part first, and adds the rest only when no family in it has the character. Families are only added at the end, so the numbers of those in use stay right.
- `findFont` and `loadEngine` do the same. `QFont::ContextFontMerging` keeps the whole list.
- **Tests in Qt:** a character of the short part opens no other family; one that isn't there builds the rest once; the same font for each character as before; a benchmark for the first line with a missing sign.

## Part 2. Windows' choice

Qt's list is its own: today ▾ comes from MS UI Gothic, a Japanese font, where Windows takes Segoe UI Symbol.

- `QPlatformFontDatabase` gets a question for one character, which DirectWrite answers with `IDWriteFontFallback::MapCharacters`, by the user's language, the family and its weight. No family is opened for it.
- `QFontEngineMulti` asks it first, then the short part, then the rest. Answers are kept.
- This changes what is seen, so every difference in the set of texts is listed and looked at. A font that a program adds must not take the place of the system's choice.

## Carrying it

- **Release:** `tools/build_static_qt.py` takes `qtbase` from the fork or applies the patch, and records the commit.
- **Development and CI on Windows** use a shared build of the same source, made once for each pin and checked by its SHA-256, as FFmpeg is. Linux keeps the ready-made kit.
- `tools/fork-updates.py` also compares the fork with Qt's newest release, and tells when Qt has taken the change. Then the fork goes.
- The long static build isn't run to check a step that a shorter one can check.

## Afterwards

- The info line and the message at the bottom may become one text again, where they were split only to keep an emoji apart.
- The checks: the tests, and the screenshots against those of the ready-made kit. A difference is a font of part 2's list.
