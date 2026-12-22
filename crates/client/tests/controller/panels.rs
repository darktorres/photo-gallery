//! Traces of the panels' flags, the modal panels' mirror and the global shortcuts' rule.

use pg_client::controller::panels::{Change, Event, PanelKind, Panels};
use pg_client::controller::{Command, Controller, Event as Report, Start};
use pg_client::keys::Global;
use pg_model::filter_style::FilterStyle;
use pg_model::query::{Query, Sort};
use pg_model::rules::Merged;
use pg_model::view::Listing;

use super::common::ROW_200;

#[test]
fn toggles_and_sets_report_only_real_changes() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::ToggleFilters), vec![Change::FiltersOpen(true)]);
    assert_eq!(panels.update(Event::ToggleFilters), vec![Change::FiltersOpen(false)]);
    assert_eq!(panels.update(Event::ToggleBorders), vec![Change::ShowBorders(true)]);
    assert_eq!(panels.update(Event::ToggleBorders), vec![Change::ShowBorders(false)]);
    assert!(!panels.filters_open());
    assert!(!panels.show_borders());
}

/// A window that starts with a panel open has it open: its toggle is the change, and the start itself reports nothing.
#[test]
fn a_start_sets_the_flags_without_reporting_them() {
    let mut panels = Panels::starting(true, true, true, FilterStyle::Lines);
    assert!(panels.filters_open() && panels.show_borders() && panels.dev_mode());
    assert_eq!(panels.update(Event::ToggleFilters), vec![Change::FiltersOpen(false)]);
    assert_eq!(panels.update(Event::ToggleBorders), vec![Change::ShowBorders(false)]);
}

#[test]
fn the_viewer_flag_reports_only_real_changes_and_leaves_the_others() {
    let mut panels = Panels::default();
    assert!(!panels.viewer_open());
    assert_eq!(panels.update(Event::SetViewerOpen(true)), vec![Change::ViewerOpen(true)]);
    assert_eq!(panels.update(Event::SetViewerOpen(true)), vec![]);
    assert!(panels.viewer_open());
    // Opening the filter bar while the viewer is open is the bar's own change, and the viewer's flag stays.
    assert_eq!(panels.update(Event::ToggleFilters), vec![Change::FiltersOpen(true)]);
    assert!(panels.viewer_open());
    assert_eq!(panels.update(Event::SetViewerOpen(false)), vec![Change::ViewerOpen(false)]);
    assert_eq!(panels.update(Event::SetViewerOpen(false)), vec![]);
    assert!(!panels.viewer_open());
    assert!(panels.filters_open());
    assert!(!panels.show_borders());
}

/// A dialog opened from the library panel closes first: each close names its kind, so it takes off the right one.
#[test]
fn nested_modals_close_by_their_kind() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Library)), vec![]);
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::FolderPicker)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Library, PanelKind::FolderPicker]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Library)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::FolderPicker]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::FolderPicker)), vec![]);
    assert!(panels.modals().is_empty());
    // A close of a kind that isn't open changes nothing.
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Log)), vec![]);
    assert!(panels.modals().is_empty());
}

/// A reloaded window has no modal open: the mirror is cleared, so the global keys work again, and what the new window
/// opens is mirrored as it reports it.
#[test]
fn a_window_reload_clears_the_modal_mirror() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Library)), vec![]);
    assert_eq!(panels.update(Event::WindowReloaded), vec![]);
    assert!(panels.modals().is_empty());
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Inbox]);
}

/// A kind opened again while it is open moves to the top, and is never in twice.
#[test]
fn a_duplicate_open_moves_the_kind_to_the_top() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Library)), vec![]);
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Library, PanelKind::Inbox]);
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Library, PanelKind::Inbox]);
    // One close takes it off: no second entry was left behind.
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Inbox)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Library]);
    assert!(!panels.is_open(PanelKind::Inbox));
}

/// A close of a kind not open changes nothing, among other panels open too.
#[test]
fn a_close_of_a_kind_not_open_changes_nothing() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::PanelOpened(PanelKind::ViewsMenu)), vec![]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Yandex)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::ViewsMenu]);
}

/// Nested panels closed out of their order each leave from where they are, and the rest keep their order.
#[test]
fn nested_closes_out_of_order_keep_the_others_order() {
    let mut panels = Panels::default();
    for kind in [PanelKind::Library, PanelKind::FolderPicker, PanelKind::Yandex, PanelKind::YandexPreview] {
        assert_eq!(panels.update(Event::PanelOpened(kind)), vec![]);
    }
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::FolderPicker)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Library, PanelKind::Yandex, PanelKind::YandexPreview]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Library)), vec![]);
    assert_eq!(panels.modals(), [PanelKind::Yandex, PanelKind::YandexPreview]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::YandexPreview)), vec![]);
    assert_eq!(panels.update(Event::PanelClosed(PanelKind::Yandex)), vec![]);
    assert!(panels.modals().is_empty());
}

/// However often each kind is reported opened, the panels open are at most every kind once.
#[test]
fn the_modals_are_bounded_by_the_kinds() {
    let mut panels = Panels::default();
    for _ in 0..3 {
        for kind in PanelKind::ALL {
            assert_eq!(panels.update(Event::PanelOpened(kind)), vec![]);
        }
    }
    assert_eq!(panels.modals(), PanelKind::ALL);
}

#[test]
fn dev_mode_as_the_window_starts_reports_only_a_real_change() {
    let mut panels = Panels::default();
    assert_eq!(panels.update(Event::SetDevMode(false)), vec![]);
    assert_eq!(panels.update(Event::SetDevMode(true)), vec![Change::DevMode(true)]);
    assert!(panels.dev_mode());
}

#[test]
fn the_filter_style_is_held_for_the_run_and_a_change_is_reported_once() {
    let mut panels = Panels::default();
    assert_eq!(panels.filter_style(), FilterStyle::Lines, "the default style until a start or a choice says otherwise");
    assert_eq!(panels.update(Event::SetFilterStyle(FilterStyle::Lines)), vec![], "the same style is no change");
    assert_eq!(panels.update(Event::SetFilterStyle(FilterStyle::Bars)), vec![Change::FilterStyle(FilterStyle::Bars)]);
    assert_eq!(panels.filter_style(), FilterStyle::Bars);
    // A start's style is set as the window starts, without a report (as the other flags are).
    let started = Panels::starting(false, false, false, FilterStyle::Search);
    assert_eq!(started.filter_style(), FilterStyle::Search);
}

fn controller() -> Controller {
    let listing =
        Listing { folder: Merged::default(), recursive: true, sort: Sort::default(), query: Query::default() };
    Controller::new(Start::new(listing, ROW_200, ROW_200))
}

fn report(c: &mut Controller, event: Report) -> Vec<Command> {
    c.update(0, event)
}

/// Out of dev mode the log's key is refused, and the refusal is named.
#[test]
fn the_log_key_is_refused_out_of_dev_mode() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Global(Global::Log)), vec![Command::GlobalRefused(Global::Log)]);
}

/// Dev mode's key turns it on and saves that; a start's dev mode (`--dev=1`) is not saved.
#[test]
fn the_dev_mode_key_saves_it_and_the_start_does_not() {
    let mut c = controller();
    assert_eq!(
        report(&mut c, Report::Panel(Event::SetDevMode(true))),
        vec![Command::Panel(Change::DevMode(true))],
        "the start's dev mode is shown, not saved"
    );
    assert_eq!(
        report(&mut c, Report::Global(Global::DevMode)),
        vec![Command::Panel(Change::DevMode(false)), Command::SaveDevMode(false)]
    );
    assert_eq!(
        report(&mut c, Report::Global(Global::DevMode)),
        vec![Command::Panel(Change::DevMode(true)), Command::SaveDevMode(true)]
    );
}

/// In dev mode the log's key opens it, and closes it when it is open (the panel reports its own opening).
#[test]
fn the_log_key_toggles_the_log() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Panel(Event::SetDevMode(true))), vec![Command::Panel(Change::DevMode(true))]);
    assert_eq!(report(&mut c, Report::Global(Global::Log)), vec![Command::OpenPanel(PanelKind::Log)]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(PanelKind::Log))), vec![]);
    assert_eq!(report(&mut c, Report::Global(Global::Log)), vec![Command::ClosePanel(PanelKind::Log)]);
}

/// Turning dev mode off closes the log, which needs it.
#[test]
fn turning_dev_mode_off_closes_the_log() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Panel(Event::SetDevMode(true))), vec![Command::Panel(Change::DevMode(true))]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(PanelKind::Log))), vec![]);
    assert_eq!(
        report(&mut c, Report::Global(Global::DevMode)),
        vec![Command::Panel(Change::DevMode(false)), Command::SaveDevMode(false), Command::ClosePanel(PanelKind::Log)]
    );
}

/// The inbox's key opens and closes it, in dev mode or not; from the log, it closes the log first.
#[test]
fn the_inbox_key_opens_and_closes_it() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Global(Global::Inbox)), vec![Command::OpenPanel(PanelKind::Inbox)]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(PanelKind::Inbox))), vec![]);
    assert_eq!(report(&mut c, Report::Global(Global::Inbox)), vec![Command::ClosePanel(PanelKind::Inbox)]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelClosed(PanelKind::Inbox))), vec![]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(PanelKind::Log))), vec![]);
    assert_eq!(
        report(&mut c, Report::Global(Global::Inbox)),
        vec![Command::ClosePanel(PanelKind::Log), Command::OpenPanel(PanelKind::Inbox)]
    );
}

/// From the inbox, the log's key closes the inbox and opens the log.
#[test]
fn the_log_key_switches_from_the_inbox() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Panel(Event::SetDevMode(true))), vec![Command::Panel(Change::DevMode(true))]);
    assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(PanelKind::Inbox))), vec![]);
    assert_eq!(
        report(&mut c, Report::Global(Global::Log)),
        vec![Command::ClosePanel(PanelKind::Inbox), Command::OpenPanel(PanelKind::Log)]
    );
}

/// While a dialog or a menu is open, it takes every key: the global shortcuts are refused, dev mode's included.
#[test]
fn another_modal_takes_the_global_keys() {
    let mut c = controller();
    assert_eq!(report(&mut c, Report::Panel(Event::SetDevMode(true))), vec![Command::Panel(Change::DevMode(true))]);
    for kind in PanelKind::ALL.into_iter().filter(|k| !k.is_switchable()) {
        assert_eq!(report(&mut c, Report::Panel(Event::PanelOpened(kind))), vec![], "{kind:?}");
        assert_eq!(report(&mut c, Report::Global(Global::Log)), vec![Command::GlobalRefused(Global::Log)], "{kind:?}");
        assert_eq!(
            report(&mut c, Report::Global(Global::DevMode)),
            vec![Command::GlobalRefused(Global::DevMode)],
            "{kind:?}"
        );
        assert_eq!(report(&mut c, Report::Panel(Event::PanelClosed(kind))), vec![], "{kind:?}");
    }
    assert!(c.panels().dev_mode());
}

#[test]
fn the_new_events_and_commands_read_back_as_written() {
    for event in [
        Report::Global(Global::Log),
        Report::Panel(Event::PanelOpened(PanelKind::YandexPreview)),
        Report::Panel(Event::PanelClosed(PanelKind::Inbox)),
        Report::Panel(Event::SetDevMode(true)),
    ] {
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Report>(&text).unwrap(), event);
    }
    for command in [Command::OpenPanel(PanelKind::Log), Command::ClosePanel(PanelKind::Log), Command::SaveDevMode(true)]
    {
        let text = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&text).unwrap(), command);
    }
}
