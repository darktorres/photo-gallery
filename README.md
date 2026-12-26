# Photo Gallery

<p align="center"><img src="crates/desktop-shared/resources/app-icon.png" alt="The app icon: mascot 03, a crab in a red Rust bucket" width="160"></p>

A desktop photo gallery for very large libraries, built around near-duplicate detection: many crops and edits of the
same picture, and the same pin saved at different sizes. Non-destructive by design: nothing is deleted automatically.

- **Rust** for the core: scanning, the SQLite catalog, decoding and thumbnails, duplicate detection.
- **Qt and QML** for the window, through cxx-qt (the Qt version is the Justfile's `qt_version`).
- **Windows first.** The app is built and tested on Windows; CI also builds and tests the whole workspace on Linux (`just check-linux`, in the `pg-dev` container).

The project page: <https://darktorres.github.io/photo-gallery/> (its source is `site/`).

## Building

The compiler is pinned in `rust-toolchain.toml`, so `rustup` installs the right one on first use. The Qt kit, the FFmpeg
build and ExifTool are described in `crates/README.md` ("Build"). This machine's paths go in `.env` (copy `.env.example`):
`just doctor` says what is missing, and `just setup` fetches the pinned FFmpeg. The commands are in the `Justfile`, which
needs [just](https://just.systems):

```text
just            # lists the commands
just lint       # formatting, clippy, dependency checks, Python and Markdown, QML
just test       # the Rust tests
just qmltest    # the QML tests
just deploy     # the release build, with Qt's DLLs and QML modules next to gallery.exe
```

## Documentation

- `docs/ROADMAP.md`: what is built next, in which order, and the owner's rules. It wins over every plan.
- `docs/plans/`: one file for each piece of open work. `PLAN.md` has the goals and constraints, `OPEN_ITEMS.md` the small work that belongs to no plan.
- `docs/reference/REFACTOR_DESIGN.md`: how the code was restructured, and why.
- `crates/README.md`: the crates, their layers, and the build in detail.
- `docs/eval/`: the model and verifier measurements: `MODELS.md` (models and accelerators), `VERIFIER.md` (PDQ, the verifier and grouping), and `TEST_SET.md` (hardware, test set and labels).
- `docs/reference/`: facts that stay true, e.g. `IO.md` (HDD read order, buffers, long paths), `START_PROFILE.md` (where the start goes, thread by thread) and `THUMBNAILS.md` (thumbnail resize, encode and priority measurements) and `JPEG_DECODERS.md` (which JPEG decoder the app uses, and why) and `REVERSE_SEARCH.md` (Yandex reverse image search: what it returns and how the port reads it).
- `docs/webclient/WEB_CLIENT.md`: what the design of the server and the web client starts from.
