//! The file layer's filter: a fixed floor, unioned with the directives in `PG_LOG` (or a session's `set_filter`).
//!
//! The floor admits the project's own targets (`pg_*` and the `gallery` binary) at `info` and above, and every other target
//! at `warn` and above. The directives can only add to it, and only for the project's targets: a directive that names a
//! third-party crate (`ureq`, `native_tls`) is ignored, so `PG_LOG` cannot raise that detail, by design. The union is
//! behind a `reload` handle, so the session's control can replace the directives while the process runs; a change applies
//! to the spans created afterwards. Setting the directives also sets the `log` crate's maximum level and the timed tallies
//! (`pg_span::set_timing`) when a debug directive is in force.
//!
//! The floor is a plain function of the target and the level: it keeps no state and reads nothing. Only the directives
//! are read from the environment (`PG_LOG`, through `pg_env::read`).

use std::sync::{Mutex, OnceLock};

use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Metadata, Subscriber, span};
use tracing_subscriber::layer::{Context, Filter};
use tracing_subscriber::{EnvFilter, reload};

use super::file::lock;

/// The `reload` layer that holds the directives' filter, for a subscriber whose layer stack is `S`.
pub(crate) type EnvLayer<S> = reload::Layer<EnvFilter, S>;

/// Whether `target` is one of the project's: `gallery` or `gallery::*`, or a `pg_*` crate.
pub(crate) fn project(target: &str) -> bool {
    target == "gallery" || target.starts_with("gallery::") || target.starts_with("pg_")
}

/// Whether the floor admits a record of `level` at `target`: `info` and above for the project, `warn` and above for the
/// rest.
pub(crate) fn floor_admits_parts(target: &str, level: &tracing::Level) -> bool {
    let limit = if project(target) { tracing::Level::INFO } else { tracing::Level::WARN };
    *level <= limit
}

/// Whether the floor admits a callsite's record (see [`floor_admits_parts`]).
pub(crate) fn floor_admits(meta: &Metadata<'_>) -> bool {
    floor_admits_parts(meta.target(), meta.level())
}

/// The floor: a filter of the target and the level, with no state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Floor;

impl<S> Filter<S> for Floor {
    fn enabled(&self, meta: &Metadata<'_>, _cx: &Context<'_, S>) -> bool {
        floor_admits(meta)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if floor_admits(meta) { Interest::always() } else { Interest::never() }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::INFO)
    }
}

/// The union of the floor and the directives' filter. A record is enabled when the floor admits it, or when the directives
/// admit it at a project target. The span callbacks go to the directives' filter, which keeps the state its own matching
/// needs (the directives may match on a span's fields); the floor has none.
pub(crate) struct Union<S> {
    /// The floor, always in force.
    pub(crate) floor: Floor,
    /// The directives' filter, behind a `reload` handle the session's control swaps.
    pub(crate) env: EnvLayer<S>,
}

/// The interest of a callsite for the union: always when either side is, never when both are, else sometimes.
fn combine(floor: Interest, env: Interest) -> Interest {
    if floor.is_always() || env.is_always() {
        Interest::always()
    } else if floor.is_never() && env.is_never() {
        Interest::never()
    } else {
        Interest::sometimes()
    }
}

impl<S: Subscriber> Filter<S> for Union<S> {
    fn enabled(&self, meta: &Metadata<'_>, cx: &Context<'_, S>) -> bool {
        floor_admits(meta) || (project(meta.target()) && <EnvLayer<S> as Filter<S>>::enabled(&self.env, meta, cx))
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        let floor = <Floor as Filter<S>>::callsite_enabled(&self.floor, meta);
        let env = if project(meta.target()) {
            <EnvLayer<S> as Filter<S>>::callsite_enabled(&self.env, meta)
        } else {
            Interest::never()
        };
        combine(floor, env)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        // `None` (unbounded) stays `None`; otherwise the wider of the floor's INFO and the directives' level.
        <EnvLayer<S> as Filter<S>>::max_level_hint(&self.env).map(|hint| hint.max(LevelFilter::INFO))
    }

    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, cx: Context<'_, S>) {
        <EnvLayer<S> as Filter<S>>::on_new_span(&self.env, attrs, id, cx);
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, cx: Context<'_, S>) {
        <EnvLayer<S> as Filter<S>>::on_record(&self.env, id, values, cx);
    }

    fn on_enter(&self, id: &span::Id, cx: Context<'_, S>) {
        <EnvLayer<S> as Filter<S>>::on_enter(&self.env, id, cx);
    }

    fn on_exit(&self, id: &span::Id, cx: Context<'_, S>) {
        <EnvLayer<S> as Filter<S>>::on_exit(&self.env, id, cx);
    }

    fn on_close(&self, id: span::Id, cx: Context<'_, S>) {
        <EnvLayer<S> as Filter<S>>::on_close(&self.env, id, cx);
    }
}

/// Parses a directives string into the directives' filter. An invalid directive fails the whole string (the caller keeps
/// the floor alone); the empty string is valid and admits nothing.
pub(crate) fn build(directives: &str) -> Result<EnvFilter, String> {
    EnvFilter::builder().parse(directives).map_err(|error| error.to_string())
}

/// The swap the session's control makes: it parses the directives, replaces the filter behind the handle, and sets the
/// levels that follow from them. Type-erased, so the control needs no name for the subscriber stack.
type Control = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// The control, installed once with the layer stack.
static CONTROL: OnceLock<Control> = OnceLock::new();

/// The directives in force (what the session's control last set, or `PG_LOG` at install), for a restore after a floor-only
/// period.
static IN_FORCE: Mutex<String> = Mutex::new(String::new());

/// Installs the control over the handle of the directives' filter. Called once, at install, with the stack's handle.
pub(crate) fn install_control<S: 'static>(handle: reload::Handle<EnvFilter, S>) {
    let control: Control = Box::new(move |directives: &str| {
        let env = build(directives)?;
        let hint = env.max_level_hint();
        super::console::set_directives(directives)?;
        handle.reload(env).map_err(|error| error.to_string())?;
        apply_levels(hint);
        Ok(())
    });
    if CONTROL.set(control).is_err() {
        tracing::warn!("the log's filter control is already installed: set_filter keeps driving the first stack");
    }
}

/// Records the directives in force at install (the `PG_LOG` value, or empty).
pub(crate) fn set_in_force(directives: &str) {
    *lock(&IN_FORCE) = directives.to_string();
}

/// Sets the `log` crate's maximum level and the timed tallies from the directives' hint: the timed tallies time their
/// occurrences when a debug (or finer) directive is in force, and the `log` crate lets through what the union can admit.
pub(crate) fn apply_levels(hint: Option<LevelFilter>) {
    let debug = hint.is_none_or(|level| level >= LevelFilter::DEBUG);
    pg_span::set_timing(debug);
    let widest = hint.map_or(LevelFilter::TRACE, |level| level.max(LevelFilter::INFO));
    tracing_log::log::set_max_level(to_log(widest));
}

/// The `log` crate's level for a `tracing` level filter.
fn to_log(level: LevelFilter) -> tracing_log::log::LevelFilter {
    use tracing_log::log::LevelFilter as Log;
    if level == LevelFilter::OFF {
        Log::Off
    } else if level == LevelFilter::ERROR {
        Log::Error
    } else if level == LevelFilter::WARN {
        Log::Warn
    } else if level == LevelFilter::INFO {
        Log::Info
    } else if level == LevelFilter::DEBUG {
        Log::Debug
    } else {
        Log::Trace
    }
}

/// Replaces the session's directives for the file layer, and nothing else: the floor stays. An invalid directive is an
/// error and changes nothing. A change applies to the spans created from now on, not to the open ones. The same
/// directives as `PG_LOG` are the usual form (`pg_scan=debug,pg_catalog=trace`); an empty string leaves the floor alone.
pub fn set_filter(directives: &str) -> Result<(), String> {
    let Some(control) = CONTROL.get() else {
        return Err("the log is not installed".to_string());
    };
    control(directives)?;
    set_in_force(directives);
    Ok(())
}

/// Applies the floor alone (the free-space guard's step down), keeping the directives in force for [`restore`].
pub(crate) fn floor_only() -> Result<(), String> {
    match CONTROL.get() {
        Some(control) => control(""),
        None => Err("the log is not installed".to_string()),
    }
}

/// Applies the directives in force again (after the guard's floor-only period).
pub(crate) fn restore() -> Result<(), String> {
    let directives = lock(&IN_FORCE).clone();
    match CONTROL.get() {
        Some(control) => control(&directives),
        None => Err("the log is not installed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_admits_the_project_at_info_and_the_rest_at_warn() {
        assert!(floor_admits_parts("pg_scan", &tracing::Level::INFO));
        assert!(!floor_admits_parts("pg_scan", &tracing::Level::DEBUG), "a debug record needs a directive");
        assert!(floor_admits_parts("gallery", &tracing::Level::INFO));
        assert!(floor_admits_parts("gallery::window", &tracing::Level::INFO));
        assert!(floor_admits_parts("ureq", &tracing::Level::WARN));
        assert!(!floor_admits_parts("ureq", &tracing::Level::INFO), "a third-party info is not in the floor");
        assert!(floor_admits_parts("native_tls", &tracing::Level::ERROR));
        assert!(!project("gallerytools"), "the name must be the binary's, not a prefix of it");
    }

    #[test]
    fn a_directive_for_a_third_party_crate_cannot_raise_it_and_a_project_one_can() {
        // The union admits a third-party debug record only through the floor, which says no; the directive is parsed
        // (it is valid) but `enabled` never asks it for a non-project target.
        let env = build("ureq=debug,pg_scan=debug").expect("valid directives");
        assert_eq!(env.max_level_hint(), Some(LevelFilter::DEBUG));
        assert!(!project("ureq"));
        assert!(project("pg_scan"));
    }

    #[test]
    fn an_invalid_directive_fails_the_whole_string_and_the_empty_one_is_valid() {
        assert!(build("pg_scan=debug,[not a directive").is_err());
        assert!(build("").is_ok(), "the empty string is valid: no directive, the floor alone");
    }

    #[test]
    fn the_union_of_two_interests_is_always_if_either_is_and_never_only_if_both_are() {
        assert!(combine(Interest::always(), Interest::never()).is_always());
        assert!(combine(Interest::never(), Interest::always()).is_always());
        assert!(combine(Interest::never(), Interest::never()).is_never());
        assert!(combine(Interest::sometimes(), Interest::never()).is_sometimes());
    }

    #[test]
    fn the_levels_follow_the_hint() {
        apply_levels(Some(LevelFilter::DEBUG));
        assert!(pg_span::timing(), "a debug directive times the timed tallies");
        apply_levels(Some(LevelFilter::INFO));
        assert!(!pg_span::timing(), "an info-only filter leaves the timing off");
        apply_levels(Some(LevelFilter::INFO));
    }
}
