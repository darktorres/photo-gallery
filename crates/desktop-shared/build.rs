//! The shared window's build script: it compiles the shared QML (the `pg.gallery` module) and the cxx-qt bridges of the
//! shared plumbing into the Qt module, and names the mascot resources so a change to them reruns the build.

use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

/// A failure is an error (cargo prints it and the build stops).
fn main() -> Result<(), String> {
    // The mascots: resources/mascots/01.png to NN.png, in name order, and their count is the shared count (`MASCOT_COUNT`,
    // from `PG_MASCOT_COUNT` below). The path line is for local builds: with the content key (CI sets
    // PG_DESKTOP_SHARED_CONTENT_KEY, see below), the build reruns on the key, and the folder's mtime does not count.
    if !has_content_key() {
        println!("cargo:rerun-if-changed=resources/mascots");
    }
    // The mark of a file whose drive isn't connected (VolumeOfflineMark.qml): its own resource, not one of the mascots.
    let mut resources = vec![String::from("resources/app-icon.png"), String::from("resources/volume-offline.svg")];
    let entries = std::fs::read_dir("resources/mascots").map_err(|e| format!("reading resources/mascots: {e}"))?;
    let mut names = Vec::new();
    for entry in entries {
        let name = entry.map_err(|e| format!("reading resources/mascots: {e}"))?.file_name();
        names.push(name.to_string_lossy().into_owned());
    }
    let count = mascot_count(&names)?;
    println!("cargo:rustc-env=PG_MASCOT_COUNT={count}");
    let mut mascots: Vec<String> = names.iter().map(|name| format!("resources/mascots/{name}")).collect();
    mascots.sort();
    // The line icons (resources/icons, drawn in one colour by ColorImage): every file of the folder, in name order.
    let icon_entries = std::fs::read_dir("resources/icons").map_err(|e| format!("reading resources/icons: {e}"))?;
    let mut icons: Vec<String> = Vec::new();
    for entry in icon_entries {
        let name = entry.map_err(|e| format!("reading resources/icons: {e}"))?.file_name();
        icons.push(format!("resources/icons/{}", name.to_string_lossy()));
    }
    icons.sort();
    resources.extend(mascots);
    resources.extend(icons);

    // The `pg_static_qt` cfg (set below for the static build) is declared for every build, so the shared build is checked the
    // same way.
    println!("cargo:rustc-check-cfg=cfg(pg_static_qt)");
    // The static build's variables change what this script emits, so cargo reruns it when they change.
    for var in ["PG_QT_STATIC", "PG_QT_DIR", "PG_FFMPEG_STATIC"] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    // The QML is compiled to C++ (qmlcachegen) against this module's types: qt-build-utils is built from a fork with local changes (pinned in the root Cargo.toml), so qmlcachegen sees the module as Qt's CMake build lays it out
    let mut builder = CxxQtBuilder::new_qml_module(
        QmlModule::new("pg.gallery")
            .qml_files([
                "qml/GlobalShortcuts.qml",
                "qml/KeyButton.qml",
                "qml/KeyDropDown.qml",
                "qml/KeyField.qml",
                "qml/KeyNumberBox.qml",
                "qml/FieldPress.qml",
                "qml/KeyCheckBox.qml",
                "qml/KeyToolButton.qml",
                "qml/KeyItemDelegate.qml",
                "qml/KeyMenu.qml",
                "qml/KeyMenuItem.qml",
                "qml/KeySlider.qml",
                "qml/KeyTextArea.qml",
                "qml/KeyTextEdit.qml",
                "qml/KeyGroup.qml",
                "qml/WheelListView.qml",
                "qml/WheelStepper.qml",
                "qml/WheelFlickable.qml",
                "qml/ViewsMenu.qml",
                "qml/TaskRow.qml",
                "qml/TaskIndicator.qml",
                "qml/FolderPickerDialog.qml",
                "qml/ModalPanel.qml",
                "qml/OpenFailed.qml",
                "qml/Preparing.qml",
                "qml/TurnedVideoOutput.qml",
                "qml/ConfirmDialog.qml",
                "qml/DeleteViewDialog.qml",
                "qml/DeleteRunsDialog.qml",
                "qml/CutBordersDialog.qml",
                "qml/PanelKind.qml",
                "qml/RemoveFolderDialog.qml",
                "qml/DiscardRemovalDialog.qml",
                "qml/FolderPicking.qml",
                "qml/InboxPanel.qml",
                "qml/RatingPopup.qml",
                "qml/SaveViewDialog.qml",
                "qml/TopBar.qml",
                "qml/Mascot.qml",
                "qml/VolumeOfflineMark.qml",
                "qml/LibraryPanel.qml",
                "qml/RatingBar.qml",
                "qml/VideoTransport.qml",
                "qml/StatusBar.qml",
                "qml/BorderOverlay.qml",
                "qml/FocusGuard.qml",
                "qml/Layer.qml",
                "qml/InboxFileRow.qml",
                "qml/FocusRing.qml",
                "qml/Dot.qml",
                "qml/SlimScrollBar.qml",
                "qml/SlimProgressBar.qml",
                "qml/RowFill.qml",
                "qml/PanelFill.qml",
                "qml/PanelFrame.qml",
                "qml/ListPane.qml",
                "qml/LevelTile.qml",
                "qml/LevelIcon.qml",
                "qml/KeyPopup.qml",
            ])
            .qml_file(QmlFile::from("qml/LayerStack.qml").singleton(true))
            .qml_file(QmlFile::from("qml/WindowFocus.qml").singleton(true))
            .qml_file(QmlFile::from("qml/Ratings.qml").singleton(true))
            .qml_file(QmlFile::from("qml/Theme.qml").singleton(true))
            .qml_file(QmlFile::from("qml/Wheel.qml").singleton(true)),
    )
    // Before the files and resources below: the builder emits their path lines when they are added.
    // CI sets PG_DESKTOP_SHARED_CONTENT_KEY to a hash of this crate, so the build reruns when the crate changes and not when a
    // checkout makes its files newer. Local builds leave it unset and use the path lines.
    .content_key_env("PG_DESKTOP_SHARED_CONTENT_KEY")
    .qt_module("Quick")
    .qt_module("Multimedia")
    // The local socket a second start of the app reaches the first by (cpp/instance.cpp).
    .qt_module("Network")
    .files([
        "src/bridges/app_icon.rs",
        "src/bridges/clipboard.rs",
        "src/bridges/command_line_bridge.rs",
        "src/bridges/deadline_bridge.rs",
        "src/bridges/gui_app_bridge.rs",
        "src/bridges/held_keys.rs",
        "src/bridges/instance_bridge.rs",
        "src/bridges/keymap_bridge.rs",
        "src/bridges/mascots_bridge.rs",
        "src/bridges/picker_bridge.rs",
        "src/bridges/screenshot_bridge.rs",
        "src/bridges/settings_bridge.rs",
        "src/bridges/trace_bridge.rs",
        "src/bridges/words_bridge.rs",
    ])
    .cpp_file("cpp/app_icon.cpp")
    .cpp_file("cpp/clipboard.cpp")
    .cpp_file("cpp/deadline.cpp")
    .cpp_file("cpp/picker.cpp")
    .cpp_file("cpp/screenshot.cpp")
    .cpp_file("cpp/gui_app.cpp")
    .cpp_file("cpp/held_keys.cpp")
    .cpp_file("cpp/instance.cpp")
    // The window icon, set in app_icon.cpp (drawn by tools/make_icon.py), and the mascots Mascot.qml picks from.
    .qrc_resources(resources);
    // A static Qt (PG_QT_STATIC set): the modules the QML uses, the plugins' registration (cpp/static_qt.cpp), and the
    // libraries of the static link. Only that build sets the variable: the shared build is unchanged. The link is made here,
    // in the crate that names the static Qt's modules, and reaches the app that depends on this crate.
    if qt_static()? {
        builder = builder
            .qt_module("QuickControls2")
            .qt_module("QuickLayouts")
            .qt_module("Svg")
            .cpp_file("cpp/static_qt.cpp");
        static_qt_links()?;
    }
    builder.build().export();
    Ok(())
}

/// The static Qt's libraries beyond the modules cxx-qt links: the plugins and QML plugins (paths under PG_QT_DIR, the static
/// Qt's prefix), the Windows libraries Qt's static libraries need, and the static FFmpeg that Qt's FFmpeg plugin uses
/// (PG_FFMPEG_STATIC, its lib folder). The lists are the static link line of the check program.
///
/// The libraries go out as `rustc-link-search` and `rustc-link-lib`, which reach the binary that depends on this crate.
/// `rustc-link-arg` would not: it is for the crate's own link, so the plugins would be lost (the app would start without
/// its platform plugin). The `pg_static_qt` cfg tells gui_app.rs to call cpp/static_qt.cpp's `pg_static_qt_link`, which keeps
/// the registrations linked and runs the Quick Controls resource initializers.
fn static_qt_links() -> Result<(), String> {
    // Read through pg-platform: an empty value is unset, as every variable's is.
    let qt = std::path::PathBuf::from(
        pg_env::read(pg_env::Var::QtDir).ok_or("PG_QT_STATIC needs PG_QT_DIR, the static Qt's prefix")?,
    );
    let ffmpeg = std::path::PathBuf::from(
        pg_env::read(pg_env::Var::FfmpegStatic)
            .ok_or("PG_QT_STATIC needs PG_FFMPEG_STATIC, the static FFmpeg's lib folder")?,
    );
    println!("cargo:rustc-cfg=pg_static_qt");
    println!("cargo:rerun-if-changed=../video/ffmpeg-link.txt");
    for lib in STATIC_QT_LIBS {
        link_static(&qt.join(lib))?;
    }
    for lib in static_ffmpeg_libs() {
        link_static(&ffmpeg.join(format!("{lib}.lib")))?;
    }
    for lib in STATIC_QT_SYSTEM_LIBS {
        println!("cargo:rustc-link-lib={lib}");
    }
    Ok(())
}

/// Links one static library by its file: its folder is searched, and its name (without `.lib`) is the library.
fn link_static(path: &std::path::Path) -> Result<(), String> {
    let dir = path.parent().ok_or_else(|| format!("{}: no folder", path.display()))?;
    let name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{}: no library name", path.display()))?;
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static={name}");
    Ok(())
}

/// Qt's static plugin and QML plugin libraries the app imports (cpp/static_qt.cpp), relative to PG_QT_DIR.
const STATIC_QT_LIBS: &[&str] = &[
    "lib/Qt6FFmpegMediaPluginImpl.lib",
    // The modules the QML plugins below are built on (their .prl files name them, and qt-build-utils reads only the
    // modules' .prl files, not these).
    "lib/Qt6QuickControls2Impl.lib",
    "lib/Qt6QuickControls2Basic.lib",
    "lib/Qt6QuickControls2BasicStyleImpl.lib",
    "lib/Qt6QuickControls2Fusion.lib",
    "lib/Qt6QuickControls2FusionStyleImpl.lib",
    "lib/Qt6MultimediaQuick.lib",
    "plugins/platforms/qwindows.lib",
    "plugins/platforms/qoffscreen.lib",
    "plugins/imageformats/qgif.lib",
    "plugins/imageformats/qicns.lib",
    "plugins/imageformats/qico.lib",
    "plugins/imageformats/qjpeg.lib",
    "plugins/imageformats/qsvg.lib",
    "plugins/imageformats/qtga.lib",
    "plugins/imageformats/qtiff.lib",
    "plugins/imageformats/qwbmp.lib",
    "plugins/imageformats/qwebp.lib",
    "plugins/tls/qschannelbackend.lib",
    "plugins/tls/qcertonlybackend.lib",
    "plugins/multimedia/ffmpegmediaplugin.lib",
    "plugins/multimedia/windowsmediaplugin.lib",
    "plugins/iconengines/qsvgicon.lib",
    "qml/QtQml/qmlplugin.lib",
    "qml/QtQml/Models/modelsplugin.lib",
    "qml/QtQml/WorkerScript/workerscriptplugin.lib",
    "qml/QtQuick/qtquick2plugin.lib",
    "qml/QtQuick/Window/quickwindowplugin.lib",
    "qml/QtQuick/Layouts/qquicklayoutsplugin.lib",
    "qml/QtQuick/Templates/qtquicktemplates2plugin.lib",
    "qml/QtQuick/Controls/qtquickcontrols2plugin.lib",
    "qml/QtQuick/Controls/impl/qtquickcontrols2implplugin.lib",
    "qml/QtQuick/Controls/Basic/qtquickcontrols2basicstyleplugin.lib",
    "qml/QtQuick/Controls/Basic/impl/qtquickcontrols2basicstyleimplplugin.lib",
    "qml/QtQuick/Controls/Fusion/qtquickcontrols2fusionstyleplugin.lib",
    "qml/QtQuick/Controls/Fusion/impl/qtquickcontrols2fusionstyleimplplugin.lib",
    "qml/QtMultimedia/quickmultimediaplugin.lib",
];

/// The FFmpeg link list, shared with pg-video's build script and the Python tools (crates/video/ffmpeg-link.txt).
const FFMPEG_LINK_LIST: &str = include_str!("../video/ffmpeg-link.txt");

/// The FFmpeg libraries of the static build, in PG_FFMPEG_STATIC: the list's `ffmpeg` entries, in the file's order.
fn static_ffmpeg_libs() -> Vec<&'static str> {
    FFMPEG_LINK_LIST
        .lines()
        .filter_map(|line| {
            let mut words = line.split('#').next()?.split_whitespace();
            match (words.next(), words.next()) {
                (Some("ffmpeg"), Some(name)) => Some(name),
                _ => None,
            }
        })
        .collect()
}

/// The Windows libraries the static Qt's libraries use (the manifest's non-Qt6 system entries).
const STATIC_QT_SYSTEM_LIBS: &[&str] = &[
    "Dwmapi",
    "Dxva2",
    "advapi32",
    "amstrmid",
    "authz",
    "avrt",
    "bcrypt",
    "comdlg32",
    "crypt32",
    "d2d1",
    "d3d11",
    "d3d12",
    "d3d9",
    "dnsapi",
    "dwrite",
    "dxgi",
    "dxguid",
    "evr",
    "gdi32",
    "icuin",
    "icuuc",
    "imm32",
    "iphlpapi",
    "kernel32",
    "ksuser",
    "mf",
    "mfcore",
    "mfplat",
    "mfreadwrite",
    "mfuuid",
    "mpr",
    "mscms",
    "ncrypt",
    "netapi32",
    "ntdll",
    "ole32",
    "oleaut32",
    "propsys",
    "runtimeobject",
    "secur32",
    "setupapi",
    "shcore",
    "shell32",
    "shlwapi",
    "strmiids",
    "synchronization",
    "uiautomationcore",
    "user32",
    "userenv",
    "uuid",
    "uxtheme",
    "version",
    "windowsapp",
    "winhttp",
    "winmm",
    "winspool",
    "wmcodecdspuuid",
    "ws2_32",
    "wtsapi32",
];

/// Whether the static Qt is asked for (`PG_QT_STATIC`, a flag: on or off, unset is off). Text that is neither is an error,
/// so a typo does not build the shared Qt by mistake.
fn qt_static() -> Result<bool, String> {
    match pg_env::flag(pg_env::Var::QtStatic) {
        pg_env::Parsed::On => Ok(true),
        pg_env::Parsed::Off | pg_env::Parsed::Unset => Ok(false),
        pg_env::Parsed::Invalid(text) => Err(format!("PG_QT_STATIC: {text:?} is not on or off")),
    }
}

/// The mascots' count: the files are `01.png` to `NN.png`, one for each number from 1 with no gap, so the count is the
/// number of files. Any other name, a gap, or no file at all is a build error.
fn mascot_count(names: &[String]) -> Result<u32, String> {
    let mut numbers = Vec::with_capacity(names.len());
    for name in names {
        let number = name
            .strip_suffix(".png")
            .filter(|stem| stem.len() == 2 && stem.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|stem| stem.parse::<u32>().ok())
            .ok_or_else(|| format!("resources/mascots/{name} is not named NN.png (01.png to NN.png, without gaps)"))?;
        numbers.push(number);
    }
    numbers.sort_unstable();
    for (expected, number) in (1u32..).zip(&numbers) {
        if *number != expected {
            return Err(format!(
                "resources/mascots has no {expected:02}.png: the mascots are 01.png to NN.png, without gaps"
            ));
        }
    }
    if numbers.is_empty() {
        return Err(String::from("resources/mascots holds no mascot: it needs 01.png and up"));
    }
    u32::try_from(numbers.len()).map_err(|e| format!("too many mascots: {e}"))
}

/// Whether the content key is set (non-empty), as CI sets it: the builder then emits no path lines for the sources.
fn has_content_key() -> bool {
    pg_env::read(pg_env::Var::DesktopSharedContentKey).is_some()
}
