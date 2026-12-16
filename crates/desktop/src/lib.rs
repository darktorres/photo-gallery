//! The desktop app: the window, Qt Quick over CXX-Qt. `gallery` (crates/gallery) opens it. The window's own QML module
//! (`pg.gallery.app`: Main and the test hooks) and its shell are here; the other QML modules and the rest of the window
//! are in the area crates it links: `pg-desktop-shared`, `pg-desktop-media`, `pg-desktop-gallery`, `pg-desktop-search`
//! and `pg-desktop-library`, over `pg-desktop-core`.

// The cxx-qt and cxx bridges of the app's module (src/bridges/): cxx-qt-build takes one directory per QML module. Its
// generated code writes `unsafe` and `pub` on every item, and the state structs are `pub` because that code names them
// (E0446); none of it is reachable from the crate root.
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of each bridge")]
#[expect(
    unreachable_pub,
    reason = "cxx and cxx-qt write `pub` on the items they generate, and the state structs they name are `pub` (E0446)"
)]
mod bridges;
mod shell;
mod startup;
mod test_hooks;

use std::ffi::OsString;
use std::io::Write;
use std::sync::mpsc;
use std::time::Duration;

use cxx_qt::casting::Upcast;
#[cfg(debug_assertions)]
use cxx_qt_lib::QStringList;
use cxx_qt_lib::{QQmlApplicationEngine, QQmlEngine, QString, QUrl};
use pg_desktop_media::{bridges::gpu_device_bridge, gpu_device};
use pg_desktop_search::{bridges::providers_bridge, providers};
use pg_desktop_shared::{bridges::app_icon, command_line, gui_app, instance, screenshot, trace};
use pg_log::pipeline::Attach;

/// Ends the log's run when `run` returns, on any path. It is declared first in `run`, so it is dropped last: after the
/// window, the engine and `app::shutdown`, so the session's end is the last record written.
struct LogRun;

impl Drop for LogRun {
    fn drop(&mut self) {
        // A log with no file yet gets one more try, and not for long: without it the warnings go to the fallback file.
        if let Some(attached) = attach_log_meanwhile() {
            let _ = attached.recv_timeout(LOG_WAIT);
        }
        pg_log::pipeline::shutdown();
    }
}

/// How long the end of a run waits for a log that has no file yet.
const LOG_WAIT: Duration = Duration::from_secs(2);

/// Attaches the log to the data folder, if the folder exists now (`attach` says no until it does: a first run makes it as
/// the app opens). Idempotent. Not on the GUI thread, as the folder's drive can be slow to answer: the opening calls it once
/// the app is open (or is not), and [`attach_log_meanwhile`] at the start and the end.
fn attach_log() {
    if let Some(home) = pg_desktop_core::log_place::home() {
        // A folder that is still missing is tried again by the next call; nothing is logged about it.
        let _ = pg_log::pipeline::attach(home);
    }
}

/// [`attach_log`] on a thread of its own: the receiver hears when it is over. `None` when the data folder isn't known, or no
/// thread can be started. What is logged meanwhile waits in memory.
fn attach_log_meanwhile() -> Option<mpsc::Receiver<()>> {
    pg_desktop_core::log_place::home()?;
    let (done, attached) = mpsc::channel();
    let started = std::thread::Builder::new().name("log-attach".into()).spawn(move || {
        attach_log();
        let _ = done.send(());
    });
    started.ok().map(|_| attached)
}

// The bridges the window's own code names come in here, by their path under `bridges`. The files that name a bridge
// import it there themselves, so nothing below the root names the root.
#[cfg(debug_assertions)]
use bridges::live_reload;

/// The QML modules the debug build's live reload reads from disk instead of the compiled copy: each one's URI and the
/// folder of its QML, relative to this crate. The app's own is first, and its Main is read from there. The URIs are the
/// ones the crates' build scripts declare (the `init_qml_module!` calls below take them as literals, so they repeat them).
#[cfg(debug_assertions)]
const APP_MODULE: (&str, &str) = ("pg.gallery.app", "qml");

/// The area crates' QML modules, as `APP_MODULE` gives them. `pg.gallery.media` has no QML of its own, so it is not here.
#[cfg(debug_assertions)]
const AREA_MODULES: [(&str, &str); 4] = [
    ("pg.gallery", "../desktop-shared/qml"),
    ("pg.gallery.view", "../desktop-gallery/qml"),
    ("pg.gallery.search", "../desktop-search/qml"),
    ("pg.gallery.library", "../desktop-library/qml"),
];

/// Every live-reload module, the app's first.
#[cfg(debug_assertions)]
fn live_reload_modules() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(APP_MODULE).chain(AREA_MODULES)
}

/// A module's qrc folder, ending in '/': where the engine names the module's QML files (its URI as a path, under `qml/`).
#[cfg(debug_assertions)]
fn qrc_folder(uri: &str) -> String {
    format!("qrc:/qt/qml/{}/qml/", uri.replace('.', "/"))
}

/// A folder of QML on disk, from this crate's folder: the `folder` of `live_reload_modules`.
#[cfg(debug_assertions)]
fn source_folder(folder: &str) -> String {
    format!("{}/{folder}", env!("CARGO_MANIFEST_DIR"))
}

/// Debug builds: every module's QML is read from its folder on disk, through the module's own qrc folder. Call before the
/// first load.
#[cfg(debug_assertions)]
fn map_live_reload_folders(mut engine: core::pin::Pin<&mut QQmlApplicationEngine>) {
    for (uri, folder) in live_reload_modules() {
        live_reload::ffi::map_qml_folder(
            engine.as_mut(),
            &QUrl::from(qrc_folder(uri).as_str()),
            &QString::from(source_folder(folder).as_str()),
        );
    }
}

/// The folders on disk the live reload watches: each module's, the app's first.
#[cfg(debug_assertions)]
fn live_reload_dirs() -> QStringList {
    live_reload_modules().map(|(_, folder)| QString::from(source_folder(folder).as_str())).collect()
}

/// The live reload's mapping, checked for the test target `tests/live_reload.rs`: maps every module's folder as `run` does,
/// then asks the engine which file it reads for each QML file of each module. Returns one message for each file read from
/// anywhere but its module's folder, and for each module with no QML files; empty when the mapping is right. The engine is a
/// `QObject`, so this needs a Qt application on the calling thread.
#[cfg(debug_assertions)]
pub fn check_live_reload_mapping() -> Vec<String> {
    let mut failures = Vec::new();
    let mut owned = QQmlApplicationEngine::new();
    let Some(mut pinned) = owned.as_mut() else {
        return vec!["the QML engine could not be made".to_owned()];
    };
    map_live_reload_folders(pinned.as_mut());
    let engine: &QQmlApplicationEngine = pinned.as_ref().get_ref();
    for (uri, folder) in live_reload_modules() {
        let dir = std::path::PathBuf::from(source_folder(folder));
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                failures.push(format!("{uri}: {}: {e}", dir.display()));
                continue;
            }
        };
        let mut checked = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".qml") {
                continue;
            }
            let url = QUrl::from(format!("{}{name}", qrc_folder(uri)).as_str());
            let read = String::from(&live_reload::ffi::intercepted_qml_file(engine, &url));
            if std::path::Path::new(&read).canonicalize().ok() != dir.join(&name).canonicalize().ok() {
                failures.push(format!("{uri}: {name} is read from {read:?}, not from its folder"));
            }
            checked += 1;
        }
        if checked == 0 {
            failures.push(format!("{uri}: no QML files in {}", dir.display()));
        }
    }
    failures
}

/// Opens the app with the program's arguments (the program's name first). Returns when its window closes, with the
/// application's exit status (`QGuiApplication::exec`'s: 0, or 1 when a `--screenshot` run found no window to save, or the
/// window showed that the app could not open; 1 when the application couldn't be made), for the process to exit with.
///
/// The app opens on its own thread (`startup`) while Qt starts and the window loads. A quick start has it open by the time the
/// window is made, so the window comes up with its page; a slow one (the catalog is being changed) shows the window at once,
/// and what is being done in it. A second run on the same catalog shows the first one's window and returns.
#[must_use]
#[expect(unsafe_code, reason = "FFI: the Qt application and QML engine calls that open the window, through cxx-qt")]
pub fn run(args: &[OsString]) -> i32 {
    // What Qt reads from the environment later: the audio backend where PipeWire can't start (Qt would crash on it), and
    // the video devices off Windows (pg_platform::qt_env). Set here, first, before any thread of the app's own starts.
    // SAFETY: no other thread is running yet: this is the first thing `run` does.
    let no_pipewire = unsafe { pg_platform::qt_env::prepare() };
    // The log's subscriber comes next, before the stage trace and any record: it holds what is logged until the run file can
    // be made (`attach_log`). Its watchdog thread starts here, so it comes after the environment's writes, which need none.
    pg_log::pipeline::install(&format!("gallery {}", env!("CARGO_PKG_VERSION")), Attach::Now);
    let _run = LogRun;
    if no_pipewire {
        tracing::warn!("PipeWire can't start here, or doesn't answer: the sound goes through PulseAudio");
    }
    // The crate's and the QML module's C++ initializers. A static library keeps them only where they are called.
    cxx_qt::init_crate!(pg_desktop);
    cxx_qt::init_qml_module!("pg.gallery.app");
    // The area crates' modules, each with its own QML module: their bridges' C++ and their QML types.
    cxx_qt::init_crate!(pg_desktop_shared);
    cxx_qt::init_qml_module!("pg.gallery");
    cxx_qt::init_crate!(pg_desktop_media);
    cxx_qt::init_qml_module!("pg.gallery.media");
    cxx_qt::init_crate!(pg_desktop_gallery);
    cxx_qt::init_qml_module!("pg.gallery.view");
    cxx_qt::init_crate!(pg_desktop_search);
    cxx_qt::init_qml_module!("pg.gallery.search");
    cxx_qt::init_crate!(pg_desktop_library);
    cxx_qt::init_qml_module!("pg.gallery.library");
    trace::install();
    pg_trace::pg_stage_main();
    if let Err(e) = command_line::init(args) {
        return fatal(&pg_model::error::chain(&e));
    }
    // A screenshot run is a test run: an option it can't use fails it here, on the console, before any window is made.
    if command_line::path("screenshot").is_some() && !command_line::bad_options().is_empty() {
        return refuse_screenshot(command_line::bad_options());
    }
    // `--locale=pseudo` shows every line in the pseudo-locale (the screenshot matrix's pseudo-locale scenario).
    pg_wording::set_pseudo(command_line::hooks().pseudo);
    // Declared before the engine, so dropped after it: Qt Quick renders with the device and keeps no reference.
    let mut gpu: cxx::UniquePtr<gpu_device_bridge::ffi::GpuDevice>;
    // The data folders, from the environment: no folder to keep the data in is an error the window can show, since it
    // is shown before the log exists.
    let config = match startup::config() {
        Ok(config) => config,
        Err(e) => return fatal(&e),
    };
    pg_desktop_core::log_place::set_home(config.layout.home());
    pg_desktop_core::panic_log::install();
    // From here on nothing on this thread waits for a drive: the folders are looked at by the threads started below. The
    // run's file goes under the data folder, if the folder is there (a first run's is made as the app opens).
    drop(attach_log_meanwhile());
    // Meanwhile the app opens, Qt starts and the QML loads. Started once the panic hook is in (a panic on this thread
    // is logged, and a recovered one is not shown).
    let gpu_making = gpu_device::make_in_background();
    // Each option or value the window can't use is logged; it is ignored (the start is the same without it).
    for bad in command_line::bad_options() {
        tracing::warn!("{bad}");
    }
    // The writes the window makes off its thread (`worker`); without the thread they are made where they are asked for.
    if let Err(e) = pg_desktop_core::worker::start() {
        tracing::warn!("the window's writes stay on the Qt thread: {e:#}");
    }
    // The app opens from here on, beside Qt's own start. If another run has this catalog in a window, that one is asked to
    // show it first, once there is an application to ask with.
    startup::begin(config);

    // The controls style is Fusion, imported by name in the QML (`QtQuick.Controls.Fusion`): it follows the
    // window's dark palette. The default on Windows, the native style, draws light system buttons regardless.
    let mut app = gui_app::new(args);
    if startup::shown_elsewhere() {
        tracing::info!("the app is open on this catalog already: its window was shown");
        return 0;
    }
    app_icon::ffi::set_app_icon();
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        {
            let mut qml: core::pin::Pin<&mut QQmlEngine> = engine.as_mut().upcast_pin();
            for provider in pg_client::image::Provider::ALL {
                let image_provider = providers_bridge::ffi::new_image_provider(providers::kind_of(provider));
                // SAFETY: a new provider, which the engine takes ownership of.
                unsafe { qml.as_mut().add_image_provider(&QString::from(provider.key()), image_provider) };
            }
        }
        let main_qml = QUrl::from("qrc:/qt/qml/pg/gallery/app/qml/Main.qml");
        // Debug builds: every module's QML is read from its folder, and a load that fails keeps a window (live_reload.rs).
        #[cfg(debug_assertions)]
        let live_dirs: QStringList = live_reload_dirs();
        #[cfg(debug_assertions)]
        {
            map_live_reload_folders(engine.as_mut());
            live_reload::ffi::keep_window_on_load_failure(engine.as_mut());
        }
        pg_trace::pg_stage_qml_load();
        engine.as_mut().load(&main_qml);
        pg_trace::pg_stage_qml_loaded();
        // Only now: the device is made meanwhile. Qt Multimedia reads the decoding choice when the QML makes the
        // first player, which the load doesn't (the viewer's media Loader makes them with the first video).
        // It is waited for a moment, and no more: without it Qt makes its own.
        gpu = gpu_making.finish();
        gpu_device_bridge::ffi::choose_video_decoding(&gpu);
        #[cfg(debug_assertions)]
        // SAFETY: `gpu` is dropped after the engine.
        unsafe {
            live_reload::ffi::reload_on_change(engine.as_mut(), &main_qml, &live_dirs, gpu.pin_mut())
        };
        // SAFETY: as above.
        unsafe { gpu_device_bridge::ffi::show_windows(engine.as_mut(), gpu.pin_mut()) };
        screenshot::schedule(engine);
    }
    let status = screenshot::finish(app.as_mut().map_or(1, |app| app.exec()));
    // Nobody answers a second run from here on: it waits for this one to end.
    instance::close();
    startup::end();
    // The window's writes come first: the session and the preferences its close saves are written, then the background
    // work stops (the reader, then the library). Then the engine ends the image providers, and Qt joins their thread
    // pools as they end: the connections those threads hold close with them, before the app closes its own
    // (`app::shutdown`).
    pg_desktop_core::worker::stop();
    pg_desktop_core::app::stop();
    drop(engine);
    pg_desktop_core::app::shutdown();
    status
}

/// A `--screenshot` run that was given an option it can't use: each is named on stderr, and the run ends with status 2.
/// Not `fatal`: a test run has a console, and a message box would wait for a person who isn't there.
fn refuse_screenshot(bad: &[command_line::BadOption]) -> i32 {
    refusal(bad, &mut std::io::stderr())
}

/// The refusal's lines, one per bad option, written to `out`, and the status it ends with (2). Apart from the write,
/// pure: the test reads what it wrote.
fn refusal(bad: &[command_line::BadOption], out: &mut impl Write) -> i32 {
    for bad in bad {
        // A console that can't take the line is no reason to run the window: the status says the run was refused anyway.
        let _ = writeln!(out, "screenshot: refused: {bad}");
    }
    2
}

/// What the window says of a catalog file that was refused: worded by its kind, and the file is left as it was. `None` for
/// any other failure to open the catalog, which keeps its own text.
fn catalog_refusal_message(e: &pg_app::Error) -> Option<pg_wording::Message> {
    use pg_model::refusal::CatalogRefusal;
    use pg_wording::Message;
    if let pg_app::Error::FolderMissing(folder) = e {
        return Some(Message::CatalogFolderMissing { path: folder.display().to_string() });
    }
    let (path, refusal) = e.catalog_refusal()?;
    let path = path.to_string();
    Some(match refusal {
        CatalogRefusal::NewerSchema { found, current, written_by } => Message::CatalogNewerSchema {
            path,
            found: found.to_string(),
            current: current.to_string(),
            built_by: written_by
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format!(" by build {b}"))
                .unwrap_or_default(),
        },
        CatalogRefusal::Drift { found, why } => {
            Message::CatalogDrift { path, found: found.to_string(), detail: why.clone() }
        }
        CatalogRefusal::PredatesKeyVersion => Message::CatalogPredatesKeyVersion { path },
        CatalogRefusal::VolumesUnknown => Message::CatalogVolumesUnknown { path },
        CatalogRefusal::PathRules { detail, wanted } => {
            Message::CatalogPathRules { path, detail: detail.clone(), wanted: wanted.to_string() }
        }
        CatalogRefusal::OlderSchema { found, current } => {
            Message::CatalogOlderSchema { path, found: found.to_string(), current: current.to_string() }
        }
        CatalogRefusal::NewerMark { mark, found, current, written_by } => Message::CatalogNewerMark {
            path,
            mark: mark.to_string(),
            found: found.to_string(),
            current: current.to_string(),
            built_by: written_by
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format!(" by build {b}"))
                .unwrap_or_default(),
        },
        CatalogRefusal::InUse => Message::CatalogInUse { path },
        CatalogRefusal::PathTooLong => Message::CatalogPathTooLong { path },
        CatalogRefusal::ReadOnly => Message::CatalogReadOnly { path },
    })
}

/// A GUI program has nowhere to print: log the error, show it, then quit. The log comes first, so the record is there
/// even when the box is missed. Before the log has its file (a bad command line, no data folder) the record waits in the
/// log's buffer and goes to the fallback file at exit; the box is then the only record it has here.
/// The status the caller returns: `run` returns it, so the destructors run (the log's end, which gives it its file if it can
/// have one), and the heap profile is written, where `process::exit` would have skipped them.
fn fatal(message: &str) -> i32 {
    // Logged and printed: `error_box` is a no-op off Windows, so the message would otherwise be lost there.
    tracing::error!("{message}");
    // A console that can't take the line is no reason to skip the error box below.
    let _ = writeln!(std::io::stderr(), "{message}");
    pg_desktop_core::alert::error_box(message);
    1
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use command_line::BadOption;

    /// A refused screenshot run names each bad option on its own line, and ends with status 2, the code a test run
    /// reads as refused (not the window's 0 or 1).
    #[test]
    fn a_refused_screenshot_run_names_each_bad_option_and_exits_2() {
        let bad = [
            BadOption { option: "--bogus".into(), reason: "is not an option the window reads".into() },
            BadOption { option: "--size=tall".into(), reason: "not a size".into() },
        ];
        let mut out = Vec::new();
        assert_eq!(refusal(&bad, &mut out), 2);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "screenshot: refused: --bogus: is not an option the window reads; ignored\n\
             screenshot: refused: --size=tall: not a size; ignored\n"
        );
    }

    /// With no bad options there is nothing to name, so nothing is written.
    #[test]
    fn a_refusal_of_nothing_writes_nothing() {
        let mut out = Vec::new();
        refusal(&[], &mut out);
        assert!(out.is_empty());
    }
}
