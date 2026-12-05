//! The key map's media codes, checked against the gallery's `MediaKind` enum. Shared's key map reads the enum's values as
//! ints (`pg_desktop_shared::keymap`), and cannot name the enum itself, so this test sits in the crate that owns it.

use crate::bridges::gallery_bridge::qobject::MediaKind;
use pg_desktop_shared::keymap::{MEDIA_ANIMATED, MEDIA_IMAGE, MEDIA_VIDEO};

/// Each of the key map's media codes is the value of its `MediaKind`: a reordering of the enum fails here.
#[test]
fn the_media_kind_codes_are_the_enum_values() {
    assert_eq!(MediaKind::Image.repr, MEDIA_IMAGE);
    assert_eq!(MediaKind::Animated.repr, MEDIA_ANIMATED);
    assert_eq!(MediaKind::Video.repr, MEDIA_VIDEO);
}
