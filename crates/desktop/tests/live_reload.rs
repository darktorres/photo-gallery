//! Debug builds read each QML module from its folder on disk (the live reload). This checks that every QML file of every
//! module is read from there, and not from the copy compiled into the program. The engine needs a Qt application on the main
//! thread, so this target has its own `main` (`harness = false` in Cargo.toml) rather than cargo's test harness.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "this check reports each failure and its pass on the console, since it has no test harness"
)]

#[cfg(debug_assertions)]
fn main() {
    // The application lives until `main` returns: the engine is a `QObject`, and Qt needs an application to make one.
    let _app = cxx_qt_lib::QCoreApplication::new();
    let failures = pg_desktop::check_live_reload_mapping();
    for failure in &failures {
        eprintln!("live reload: {failure}");
    }
    if !failures.is_empty() {
        std::process::exit(1);
    }
    println!("live reload: every QML file of every module is read from its folder");
}

#[cfg(not(debug_assertions))]
fn main() {
    println!("live reload: not built in release builds; nothing to check");
}
