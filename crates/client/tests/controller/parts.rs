//! A list that comes in parts (`Event::ListGrew`, then `Event::ListShown`): what waits for more of it (the last session's photo, a
//! reveal, the End key, the viewer's step, a refresh), and what makes it wait no longer.

use pg_client::controller::listing::Event as Listed;
use pg_client::controller::panels::Event as Panel;
use pg_client::controller::{Command, Controller, Event, Start};
use pg_client::keys::GridKey;
use pg_model::ids::FileId;
use pg_model::size::GridWidth;
use pg_model::verdict::Verdict;
use pg_model::view::Listing;

use super::common::{ROW_200, controller, folder};

const LAST: FileId = FileId::new(5);

/// The generation of the one `OpenList` among `commands`.
#[expect(
    clippy::panic,
    reason = "a test's helper, which fails the test it serves; clippy counts only a `#[test]` function or a `#[cfg(test)]` item as a test"
)]
fn opened(commands: &[Command]) -> u64 {
    let mut lists = commands.iter().filter_map(|c| match c {
        Command::OpenList { generation, .. } => Some(*generation),
        _ => None,
    });
    let list = lists.next().unwrap_or_else(|| panic!("no list is asked for: {commands:?}"));
    assert_eq!(lists.next(), None, "one list: {commands:?}");
    list
}

fn opens(commands: &[Command]) -> bool {
    commands.iter().any(|c| matches!(c, Command::OpenList { .. }))
}

/// A part of the list is shown, `count` items so far.
fn grew(c: &mut Controller, generation: u64, count: usize) -> Vec<Command> {
    c.update(1, Event::ListGrew { count, generation })
}

/// The whole list is shown.
fn ended(c: &mut Controller, generation: u64, count: usize) -> Vec<Command> {
    c.update(1, Event::ListShown { count, generation: Some(generation) })
}

/// A controller whose list is loading, with 10 items shown so far, and the list's generation.
fn loading() -> (Controller, u64) {
    let mut c = controller(Listing::default());
    let list = opened(&c.update(0, Event::Reload));
    assert!(grew(&mut c, list, 10).is_empty());
    (c, list)
}

/// The same at the start of a window whose last session left `LAST` selected.
fn starting() -> (Controller, u64) {
    let start = Start { last_file: Some(LAST), ..Start::new(Listing::default(), ROW_200, ROW_200) };
    let mut c = Controller::new(start);
    let list = opened(&c.update(0, Event::Reload));
    (c, list)
}

/// What the user does that says where they are.
fn moves() -> [Event; 7] {
    [
        Event::CurrentChanged(Some(3)),
        Event::ViewMoved,
        Event::Key(GridKey::Step { dx: 0, dy: 1 }),
        Event::Key(GridKey::First),
        Event::Key(GridKey::Last),
        Event::Key(GridKey::Open),
        Event::Panel(Panel::SetViewerOpen(true)),
    ]
}

#[test]
fn the_last_sessions_photo_is_looked_for_in_each_part_until_it_is_selected() {
    let (mut c, list) = starting();
    let restore = [Command::RestoreSelection(LAST)];
    assert_eq!(grew(&mut c, list, 10), restore);
    assert_eq!(grew(&mut c, list, 20), restore);
    assert!(c.waits_to_move());
    // The model found it: it is the selection.
    assert!(c.update(2, Event::CurrentChanged(Some(14))).is_empty(), "the user's selection says nothing more");
    assert!(!c.waits_to_move());
    assert!(grew(&mut c, list, 30).is_empty());
    assert!(!ended(&mut c, list, 35).contains(&restore[0]));
}

#[test]
fn the_last_sessions_photo_may_be_in_the_last_part() {
    let (mut c, list) = starting();
    assert_eq!(grew(&mut c, list, 10), [Command::RestoreSelection(LAST)]);
    assert!(ended(&mut c, list, 20).contains(&Command::RestoreSelection(LAST)));
}

#[test]
fn the_last_sessions_photo_is_not_selected_once_the_user_went_somewhere() {
    for event in moves() {
        let (mut c, list) = starting();
        assert_eq!(grew(&mut c, list, 10), [Command::RestoreSelection(LAST)]);
        let moved = c.update(2, event.clone());
        assert!(!moved.contains(&Command::RestoreSelection(LAST)), "{event:?}: {moved:?}");
        for out in [grew(&mut c, list, 20), ended(&mut c, list, 30)] {
            assert!(!out.contains(&Command::RestoreSelection(LAST)), "{event:?}: {out:?}");
        }
    }
}

/// The start is over once, after the whole list, however many parts it came in.
#[test]
fn the_start_ends_once_after_the_last_part() {
    let mut c = controller(Listing::default());
    let list = opened(&c.update(0, Event::Reload));
    let mut out = c.update(0, Event::TreeLoaded);
    for count in [10, 20, 30] {
        out.extend(grew(&mut c, list, count));
    }
    assert!(!c.started() && !out.contains(&Command::Started), "{out:?}");
    assert!(ended(&mut c, list, 30).is_empty(), "the start waits for the list's position");
    assert!(c.update(2, Event::ListPositioned).contains(&Command::Started));
}

#[test]
fn a_reveal_is_looked_for_in_each_part_and_its_end_is_the_last_word() {
    let mut c = controller(Listing::default());
    let file = FileId::new(7);
    let list = opened(&c.update(0, Event::Reveal { file, folder: folder("beta") }));
    assert_eq!(grew(&mut c, list, 10), [Command::RevealInPart(file)]);
    assert!(ended(&mut c, list, 20).contains(&Command::Reveal(file)), "found, or gone");
    assert!(!ended(&mut c, list, 20).contains(&Command::Reveal(file)), "once");

    // Found in a part, or the user went elsewhere in the list: nothing more is said of it.
    for event in moves() {
        let list = opened(&c.update(0, Event::Reveal { file, folder: folder("beta") }));
        assert_eq!(grew(&mut c, list, 10), [Command::RevealInPart(file)]);
        let moved = c.update(1, event.clone());
        assert!(!moved.contains(&Command::RevealInPart(file)) && !moved.contains(&Command::Reveal(file)), "{event:?}");
        for out in [grew(&mut c, list, 20), ended(&mut c, list, 30)] {
            assert!(!out.contains(&Command::RevealInPart(file)) && !out.contains(&Command::Reveal(file)), "{event:?}");
        }
    }
}

/// A selection in the list before it, still on screen, does not drop a reveal.
#[test]
fn a_move_in_the_list_before_it_leaves_a_reveal_waiting() {
    let (mut c, _) = loading();
    let file = FileId::new(7);
    let list = opened(&c.update(0, Event::Reveal { file, folder: folder("beta") }));
    assert!(c.update(1, Event::CurrentChanged(Some(3))).is_empty(), "the reveal's list is not the one moved in");
    assert_eq!(grew(&mut c, list, 10), [Command::RevealInPart(file)]);
}

#[test]
fn the_end_key_waits_for_the_lists_end() {
    let (mut c, list) = loading();
    assert!(c.update(2, Event::Key(GridKey::Last)).is_empty());
    assert!(c.waits_to_move());
    assert!(grew(&mut c, list, 20).is_empty());
    assert_eq!(ended(&mut c, list, 25), [Command::Select(24)]);
    assert!(!c.waits_to_move());
    // In a whole list it goes at once, also while a refresh of it loads.
    assert!(opens(&c.update(3, Event::Reload)), "the refresh is asked for");
    assert_eq!(c.update(3, Event::Key(GridKey::Last)), [Command::Select(24)]);
}

#[test]
fn the_end_key_no_longer_waits_once_the_user_went_elsewhere() {
    let others = [Event::Key(GridKey::Rate(3)), Event::Listing(Box::new(Listed::OpenFolder(folder("beta"))))];
    for event in moves().into_iter().chain(others).filter(|e| *e != Event::Key(GridKey::Last)) {
        let (mut c, list) = loading();
        assert!(c.update(2, Event::Key(GridKey::Last)).is_empty());
        let list = if opens(&c.update(3, event.clone())) { list + 1 } else { list };
        assert!(!ended(&mut c, list, 25).contains(&Command::Select(24)), "{event:?}");
    }
}

#[test]
fn the_viewers_step_past_the_last_photo_loaded_goes_on_when_the_next_one_comes() {
    let steps = [
        Event::ViewerStep { from: 9, by: 1 },
        Event::SetVerdictInViewer { item: 9, verdict: Some(Verdict::Pick) },
        Event::ToggleFixInViewer(9),
    ];
    for step in steps {
        let (mut c, list) = loading();
        let viewer = c.update(2, Event::Panel(Panel::SetViewerOpen(true)));
        assert!(c.panels().viewer_open(), "the viewer is open: {viewer:?}");
        let out = c.update(2, step.clone());
        assert!(!out.contains(&Command::ShowViewer(10)), "{step:?}: {out:?}");
        assert_eq!(grew(&mut c, list, 20), [Command::ShowViewer(10)], "{step:?}");
        assert!(grew(&mut c, list, 30).is_empty(), "{step:?}: once");
    }
    // The next photo may be in the last part.
    let (mut c, list) = loading();
    assert!(c.update(2, Event::ViewerStep { from: 9, by: 1 }).is_empty(), "the step waits for the next photo");
    assert_eq!(ended(&mut c, list, 11), [Command::ShowViewer(10)]);
}

#[test]
fn a_step_that_goes_somewhere_waits_for_nothing() {
    let elsewhere = [
        Event::ViewerStep { from: 9, by: -1 },
        Event::ViewerStep { from: 3, by: 1 },
        Event::SetVerdictInViewer { item: 9, verdict: None },
        Event::Panel(Panel::SetViewerOpen(false)),
    ];
    for event in elsewhere {
        let (mut c, list) = loading();
        assert!(c.update(2, Event::ViewerStep { from: 9, by: 1 }).is_empty());
        let went = c.update(3, event.clone());
        assert!(!went.contains(&Command::ShowViewer(10)), "{event:?}: {went:?}");
        assert!(grew(&mut c, list, 20).is_empty(), "{event:?}");
    }
    // At the end of a whole list there is nothing to wait for.
    let (mut c, list) = loading();
    assert!(ended(&mut c, list, 10).is_empty(), "the whole list is shown, and nothing waits for it");
    assert!(c.update(2, Event::ViewerStep { from: 9, by: 1 }).is_empty());
    let refresh = opened(&c.update(3, Event::Reload));
    assert!(ended(&mut c, refresh, 12).is_empty());
}

/// Refreshes asked for while a list loads don't begin it again: they are one, after its end.
#[test]
fn refreshes_wait_for_the_list_and_are_one() {
    let (mut c, list) = loading();
    for _ in 0..3 {
        assert!(c.update(2, Event::Reload).is_empty());
        assert!(grew(&mut c, list, 20).is_empty());
    }
    let out = ended(&mut c, list, 20);
    assert!(matches!(&out[..], [Command::OpenList { keep: true, .. }]), "{out:?}");
    // The refresh is a list that loads too.
    let refresh = opened(&out);
    assert!(c.update(3, Event::Reload).is_empty());
    let again = opened(&ended(&mut c, refresh, 21));
    assert!(ended(&mut c, again, 21).is_empty(), "nothing waits any more");
    assert!(opens(&c.update(4, Event::Reload)));
}

#[test]
fn a_change_of_folder_cancels_the_list_and_takes_a_waiting_refresh_with_it() {
    let (mut c, old) = loading();
    assert!(c.update(2, Event::Reload).is_empty(), "a refresh waits for the list");
    let list = opened(&c.update(3, Event::Listing(Box::new(Listed::OpenFolder(folder("beta"))))));
    assert!(grew(&mut c, old, 20).is_empty(), "a part of the list that was cancelled");
    assert!(!opens(&ended(&mut c, list, 5)));
}

/// A window starts with a few widths before its first photos come. They are laid out at the last of them, with no second layout
/// after the pause that a resize has.
#[test]
fn a_width_counts_at_once_until_photos_are_shown() {
    let mut c = controller(Listing::default());
    let at = |px: f64| GridWidth::new(px).expect("a width");
    let laid = |px: f64| vec![Command::Relayout { width: at(px), row_height: ROW_200 }];
    assert!(c.update(0, Event::GridResized(None)).is_empty(), "no width yet");
    assert_eq!(c.update(1, Event::GridResized(Some(at(256.0)))), laid(256.0));
    let list = opened(&c.update(2, Event::Reload));
    assert_eq!(c.update(3, Event::GridResized(Some(at(1250.0)))), laid(1250.0));
    assert!(grew(&mut c, list, 500).is_empty(), "the part is laid out at the width it has");
    assert!(c.update(1000, Event::Timeout).is_empty(), "the width they were laid out at stands");
    // With photos shown, a resize waits for its rest.
    assert!(c.update(1001, Event::GridResized(Some(at(900.0)))).is_empty());
    assert_eq!(c.update(1051, Event::Timeout), laid(900.0));
}

/// A window made again asks for its list itself; the one its old grid was loading never ends.
#[test]
fn a_reloaded_windows_list_is_not_kept_waiting() {
    let (mut c, _) = loading();
    assert!(c.update(2, Event::Panel(Panel::WindowReloaded)).is_empty(), "the reload reports nothing");
    assert!(opens(&c.update(3, Event::Reload)));
}
