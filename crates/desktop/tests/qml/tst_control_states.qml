// The one set of controls in each of its states (docs/reference/WINDOW.md, 2.1): every control is made and drawn in its
// window, and the colour, size or opacity its state asks for is checked. Plain, primary, danger, link and small buttons;
// enabled, disabled and busy; the focus ring; checked and unchecked boxes; valid and invalid fields; the new shared pieces
// (the dot, the progress bar, the list's row fill and pane, the panel's frame, the level's mark and tile). A state that
// draws wrong fails here, before a screenshot shows it.
import QtQuick
import QtQuick.Controls.Fusion
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "ControlStates"
    visible: true
    when: windowShown
    width: 900
    height: 760

    Column {
        id: buttons
        x: 16
        y: 16
        spacing: 8

        KeyButton {
            id: plain
            text: "Plain"
        }
        KeyButton {
            id: primary
            primary: true
            text: "Primary"
        }
        KeyButton {
            id: danger
            primary: true
            danger: true
            text: "Delete"
        }
        KeyButton {
            id: dangerWords
            danger: true
            text: "Delete…"
        }
        KeyButton {
            id: link
            link: true
            text: "Link"
        }
        KeyButton {
            id: small
            small: true
            text: "Chip"
        }
        KeyButton {
            id: off
            primary: true
            enabled: false
            text: "Off"
        }
        KeyButton {
            id: busy
            primary: true
            busy: true
            text: "Busy"
        }
        KeyToolButton {
            id: tool
            icon.source: Theme.iconPath + "play.svg"
        }
        KeyToolButton {
            id: toolChecked
            checkable: true
            checked: true
            icon.source: Theme.iconPath + "views.svg"
        }
        KeySlider {
            id: slider
            from: 0
            to: 10
            value: 4
        }
        KeySlider {
            id: sliderOff
            enabled: false
            from: 0
            to: 10
            value: 4
        }
        KeyCheckBox {
            id: box
            text: "On"
            checked: true
        }
        KeyCheckBox {
            id: boxOff
            text: "Off"
        }
        KeyField {
            id: field
            width: 200
            text: "Fine"
        }
        KeyField {
            id: fieldBad
            width: 200
            invalid: true
            text: "bad"
        }
        KeyItemDelegate {
            id: chosenItem
            text: "Chosen"
            highlighted: true
        }
    }

    Column {
        id: marks
        x: 420
        y: 16
        spacing: 8

        Row {
            spacing: 8
            LevelIcon {
                id: info
                level: 0
            }
            LevelIcon {
                id: warning
                level: 1
            }
            LevelIcon {
                id: error
                level: 2
            }
            LevelTile {
                id: tile
                level: 1
            }
            Dot {
                id: dot
            }
        }
        SlimProgressBar {
            id: progress
            width: 200
            value: 0.5
        }
        SlimProgressBar {
            id: progressIdle
            width: 200
            indeterminate: true
        }
        // RowFill fills its parent (its root has anchors), so it sits in a sized Item: a Column does not place anchored children.
        Item {
            width: 260
            height: 40
            RowFill {
                id: chosenRow
                chosen: true
            }
        }
        Item {
            width: 260
            height: 40
            RowFill {
                id: keyedRow
                keyed: true
            }
        }
        ListPane {
            id: pane
            width: 260
            height: 60
        }
        Item {
            width: 40
            height: 20
            FocusRing {
                id: ring
                shown: true
            }
        }
    }

    PanelFrame {
        id: frame
        x: 420
        y: 330
        width: 300
        title: "A panel"
        KeyButton {
            text: "Close"
        }
    }

    // The button's words are the ink of its state: dark on the accent, white on the danger fill, the text colour otherwise.
    function test_a_primary_button_is_the_accent_with_light_words() {
        compare(primary.background.color, Theme.accent);
        compare(primary.ink, Theme.accentInk);
        compare(primary.opacity, 1);
    }

    function test_a_danger_primary_button_is_the_red_fill_with_white_words() {
        compare(danger.background.color, Theme.dangerFill);
        compare(danger.ink, Theme.paletteHighlightedText);
    }

    function test_a_danger_plain_button_has_red_words_and_no_fill() {
        compare(dangerWords.ink, Theme.dangerText);
        compare(dangerWords.background.color, Theme.paletteButton);
    }

    function test_a_plain_button_is_the_neutral_fill_with_the_text_colour() {
        compare(plain.background.color, Theme.paletteButton);
        compare(plain.ink, Theme.paletteText);
        compare(plain.implicitHeight, Theme.controlHeight);
    }

    function test_a_link_button_has_no_fill_and_is_underlined() {
        compare(link.background.color.a, 0);
        compare(link.font.underline, true);
    }

    function test_a_small_button_is_the_row_height_with_the_small_text() {
        compare(small.implicitHeight, Theme.smallHeight);
        compare(small.font.pixelSize, Theme.smallText);
    }

    function test_an_off_or_busy_button_is_dimmed() {
        compare(off.opacity, Theme.offOpacity);
        compare(busy.opacity, Theme.offOpacity);
    }

    function test_a_tool_button_is_checked_in_the_accent() {
        compare(toolChecked.background.color, Theme.accent);
        compare(tool.background.color.a, 0);
    }

    function test_a_disabled_slider_is_dimmed_and_an_enabled_one_is_not() {
        compare(sliderOff.opacity, Theme.offOpacity);
        compare(slider.opacity, 1);
        compare(slider.background.children[0].color, Theme.accent);
    }

    function test_a_checked_box_is_filled_with_the_accent_and_an_unchecked_one_is_not() {
        compare(box.indicator.color, Theme.accent);
        compare(boxOff.indicator.color, Theme.paletteBase);
        compare(boxOff.indicator.border.color, Theme.controlEdge);
    }

    function test_a_field_that_does_not_parse_has_the_red_words_and_edge() {
        compare(fieldBad.color, Theme.dangerText);
        compare(fieldBad.background.border.color, Theme.dangerText);
        compare(field.color, Theme.paletteText);
    }

    function test_a_highlighted_item_is_the_chosen_row() {
        compare(chosenItem.background.color, Theme.chosenRow);
    }

    function test_a_focus_ring_shows_only_while_shown() {
        compare(ring.visible, true);
        ring.shown = false;
        compare(ring.visible, false);
        ring.shown = true;
    }

    function test_a_level_mark_takes_its_levels_colour() {
        compare(info.color, Theme.infoText);
        compare(warning.color, Theme.statusWarning);
        compare(error.color, Theme.dangerText);
    }

    function test_a_level_tile_is_its_levels_tint() {
        compare(tile.color, Theme.warningTint);
        tile.level = 2;
        compare(tile.color, Theme.dangerTint);
        tile.level = 1;
    }

    function test_a_dot_is_eight_pixels_in_the_accent_hover() {
        compare(dot.width, 8);
        compare(dot.color, Theme.accentHover);
    }

    function test_a_progress_bar_fills_its_share() {
        // The done part is the first child of the track's rectangle.
        const done = progress.children[0].children[0];
        compare(done.width, progress.width * 0.5);
        compare(progress.Accessible.role, Accessible.ProgressBar);
    }

    function test_a_row_fill_chosen_has_the_bar_and_a_keyed_row_has_the_ring() {
        compare(chosenRow.color, Theme.chosenRow);
        compare(chosenRow.children[0].visible, true);
        compare(keyedRow.border.width, 2);
        compare(keyedRow.border.color, Theme.selectionOutline);
    }

    function test_a_list_pane_is_the_base_colour_with_the_divider_edge() {
        compare(pane.color, Theme.paletteBase);
        compare(pane.border.color, Theme.divider);
    }

    function test_a_panel_frame_is_the_panel_fill_with_a_title() {
        compare(frame.background.color, Theme.paletteWindow);
        compare(frame.background.radius, Theme.panelRadius);
        compare(frame.background.border.color, Theme.divider);
    }

    // Tab gives a control the keys by the reason the keyboard gives them: its ring (FocusRing) then shows.
    function test_a_button_has_visible_focus_once_the_keyboard_gives_it_the_keys() {
        plain.forceActiveFocus(Qt.TabFocusReason);
        compare(plain.visualFocus, true);
        plain.focus = false;
    }
}
