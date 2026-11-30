//! The driver's console layer: the events the log records, written to stderr as one line each, for a person at the terminal.
//! It handles events only and enables no span, so span enablement is the file layer's alone (the file layer decides which
//! spans exist, and the tallies find them). Its level is `info` unless the directives in force say otherwise, and a session's
//! `set_filter` changes it with the file layer's directives.

use std::fmt::{Debug, Write as _};
use std::io::{self, Write as _};
use std::sync::OnceLock;

use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Filter, Layer};
use tracing_subscriber::registry::Registry;
use tracing_subscriber::{EnvFilter, reload};

/// The handle of the console's directives, held by the console's filter: a session's `set_filter` replaces the directives
/// here as it does in the file layer. Set once, by [`layer`].
static HANDLE: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

/// The console layer for the driver: events to stderr, admitted by `PG_LOG` (or `info`) through its own filter.
pub(super) fn layer() -> impl Layer<Registry> + Send + Sync + 'static {
    let directives = pg_platform::env::read(pg_platform::env::Var::Log)
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    // An invalid directive leaves the console at `info`: the file layer reports the error at attach.
    let env = build(&directives).unwrap_or_else(|_| build("").unwrap_or_default());
    let (filter, handle) = reload::Layer::new(env);
    let _ = HANDLE.set(handle);
    <ConsoleLayer as Layer<Registry>>::with_filter(ConsoleLayer, EventsOnly { env: filter })
}

/// Replaces the console's directives with `directives`, as the session's control does for the file layer. Nothing happens
/// before [`layer`] has run; an invalid directive is an error the caller reports.
pub(crate) fn set_directives(directives: &str) -> Result<(), String> {
    let env = build(directives)?;
    if let Some(handle) = HANDLE.get() {
        handle.reload(env).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The console's directives: `info` for every target the directives do not name.
fn build(directives: &str) -> Result<EnvFilter, String> {
    EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(directives)
        .map_err(|error| error.to_string())
}

/// The console's filter: events the directives admit, and no span at all.
struct EventsOnly {
    env: reload::Layer<EnvFilter, Registry>,
}

impl Filter<Registry> for EventsOnly {
    fn enabled(&self, meta: &Metadata<'_>, cx: &Context<'_, Registry>) -> bool {
        meta.is_event() && <reload::Layer<EnvFilter, Registry> as Filter<Registry>>::enabled(&self.env, meta, cx)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if meta.is_event() {
            <reload::Layer<EnvFilter, Registry> as Filter<Registry>>::callsite_enabled(&self.env, meta)
        } else {
            Interest::never()
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        <reload::Layer<EnvFilter, Registry> as Filter<Registry>>::max_level_hint(&self.env)
    }
}

/// The layer that writes an admitted event as one line: its level, target, message and fields.
struct ConsoleLayer;

impl<S: Subscriber> Layer<S> for ConsoleLayer {
    fn on_event(&self, event: &Event<'_>, _cx: Context<'_, S>) {
        let mut fields = Line::default();
        event.record(&mut fields);
        let meta = event.metadata();
        let line = format!("{:>5} {}: {}{}", meta.level(), meta.target(), fields.message, fields.rest);
        // A console that cannot be written to is no reason to fail the command: the record is in the run file.
        let _ = writeln!(io::stderr().lock(), "{line}");
    }
}

/// An event's text: the message, and the other fields as ` name=value`.
#[derive(Default)]
struct Line {
    message: String,
    rest: String,
}

impl Visit for Line {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.rest, " {}={value:?}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.rest, " {}={value:?}", field.name());
        }
    }
}
