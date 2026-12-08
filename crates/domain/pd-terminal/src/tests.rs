//! Behaviour tests: byte streams in, screen state out.

use crate::input::{
    Key, Modifiers, MouseAction, MouseButton, encode_focus, encode_key, encode_mouse, encode_paste,
};
use crate::{Color, CursorShape, Damage, Flags, Modes, MouseMode, SelectionKind, Terminal};

fn term(cols: usize, lines: usize) -> Terminal {
    Terminal::with_scrollback(cols, lines, 100)
}

fn text(t: &Terminal) -> String {
    t.screen().visible_text()
}

fn row(t: &Terminal, v: usize) -> String {
    t.screen().visible_row(v).text()
}

// ---- Printing, wrapping, scrolling ------------------------------------------

#[test]
fn prints_wraps_and_scrolls_into_history() {
    let mut t = term(5, 2);
    t.feed(b"abcdefg");
    assert_eq!(text(&t), "abcde\nfg");
    assert!(t.screen().visible_row(0).wrapped());
    t.feed(b"\r\nxy");
    assert_eq!(text(&t), "fg\nxy");
    assert_eq!(t.screen().history_len(), 1);
}

#[test]
fn the_last_column_waits_before_wrapping() {
    let mut t = term(4, 2);
    t.feed(b"abcd");
    // Pending wrap: the cursor stays on the last column.
    assert_eq!(t.screen().cursor_position(), (0, 3));
    t.feed(b"\r");
    assert_eq!(t.screen().cursor_position(), (0, 0));
    assert_eq!(text(&t), "abcd\n");
}

#[test]
fn autowrap_off_overwrites_the_last_column() {
    let mut t = term(4, 2);
    t.feed(b"\x1b[?7labcdef");
    assert_eq!(text(&t), "abcf\n");
}

#[test]
fn damage_reports_scrolls_and_changed_rows() {
    let mut t = term(5, 3);
    t.feed(b"a\r\nb\r\nc");
    assert!(t.screen_mut().take_damage().full, "first frame draws all");
    t.feed(b"\r\nd");
    assert_eq!(
        t.screen_mut().take_damage(),
        Damage {
            full: false,
            scrolled: 1,
            rows: vec![2],
        }
    );
    t.feed(b"\x1b[1;1Hz");
    assert_eq!(t.screen_mut().take_damage().rows, vec![0]);
    assert!(t.screen_mut().take_damage().is_empty());
}

#[test]
fn rewriting_a_row_with_the_same_text_still_reports_it() {
    // Damage is conservative: a write marks its row.
    let mut t = term(4, 2);
    t.feed(b"ab");
    t.screen_mut().take_damage();
    t.feed(b"\x1b[Hab");
    assert_eq!(t.screen_mut().take_damage().rows, vec![0]);
}

// ---- Cursor movement --------------------------------------------------------

#[test]
fn cursor_addressing_and_relative_moves() {
    let mut t = term(10, 5);
    t.feed(b"\x1b[3;4H");
    assert_eq!(t.screen().cursor_position(), (2, 3));
    t.feed(b"\x1b[2A\x1b[3C");
    assert_eq!(t.screen().cursor_position(), (0, 6));
    t.feed(b"\x1b[99B\x1b[99D");
    assert_eq!(t.screen().cursor_position(), (4, 0));
    t.feed(b"\x1b[5G\x1b[2d");
    assert_eq!(t.screen().cursor_position(), (1, 4));
    t.feed(b"\x1b[2E");
    assert_eq!(t.screen().cursor_position(), (3, 0));
    t.feed(b"\x1b[F");
    assert_eq!(t.screen().cursor_position(), (2, 0));
    t.feed(b"\x1b[0;0H");
    assert_eq!(t.screen().cursor_position(), (0, 0));
}

#[test]
fn tabs_stop_every_eight_columns_and_can_be_changed() {
    let mut t = term(20, 1);
    t.feed(b"a\tb\tc");
    assert_eq!(row(&t, 0), "a       b       c");
    t.feed(b"\x1b[3g\r\x1b[3C\x1bH\rx\ty");
    assert_eq!(row(&t, 0), "x  y    b       c");
    t.feed(b"\x1b[Z");
    assert_eq!(t.screen().cursor_position(), (0, 3));
}

#[test]
fn save_and_restore_cursor_keeps_the_pen() {
    let mut t = term(10, 3);
    t.feed(b"\x1b[2;3H\x1b[31m\x1b7\x1b[0m\x1b[H\x1b8X");
    let cell = t.screen().visible_row(1).cell(2);
    assert_eq!((cell.ch, cell.fg), ('X', Color::Indexed(1)));
    t.feed(b"\x1b[3;1H\x1b[s\x1b[H\x1b[uY");
    assert_eq!(t.screen().visible_row(2).cell(0).ch, 'Y');
}

// ---- Erase, insert, delete --------------------------------------------------

#[test]
fn erase_in_line_and_display() {
    let mut t = term(6, 3);
    t.feed(b"aaaaaa\r\nbbbbbb\r\ncccccc");
    t.feed(b"\x1b[2;3H\x1b[K");
    assert_eq!(row(&t, 1), "bb");
    t.feed(b"\x1b[1K");
    assert_eq!(row(&t, 1), "");
    t.feed(b"\x1b[1;4H\x1b[1J");
    assert_eq!(text(&t), "    aa\n\ncccccc");
    t.feed(b"\x1b[3;2H\x1b[J");
    assert_eq!(text(&t), "    aa\n\nc");
    t.feed(b"\x1b[2J");
    assert_eq!(text(&t), "\n\n");
}

#[test]
fn erase_uses_the_current_background() {
    let mut t = term(4, 1);
    t.feed(b"\x1b[44m\x1b[2K");
    assert!(
        t.screen()
            .visible_row(0)
            .cells()
            .iter()
            .all(|c| c.bg == Color::Indexed(4))
    );
}

#[test]
fn erase_scrollback() {
    let mut t = term(4, 1);
    t.feed(b"a\r\nb\r\nc");
    assert_eq!(t.screen().history_len(), 2);
    t.feed(b"\x1b[3J");
    assert_eq!(t.screen().history_len(), 0);
    assert_eq!(text(&t), "c");
}

#[test]
fn insert_delete_and_erase_characters() {
    let mut t = term(8, 1);
    t.feed(b"abcdef\x1b[1;3H\x1b[2@");
    assert_eq!(row(&t, 0), "ab  cdef");
    t.feed(b"\x1b[3P");
    assert_eq!(row(&t, 0), "abdef");
    t.feed(b"\x1b[2X");
    assert_eq!(row(&t, 0), "ab  f");
}

#[test]
fn insert_mode_shifts_text_right() {
    let mut t = term(8, 1);
    t.feed(b"world\r\x1b[4hhello \x1b[4l");
    assert_eq!(row(&t, 0), "hello wo");
}

#[test]
fn insert_and_delete_lines_inside_the_region() {
    let mut t = term(3, 4);
    t.feed(b"1\r\n2\r\n3\r\n4\x1b[2;1H\x1b[L");
    assert_eq!(text(&t), "1\n\n2\n3");
    t.feed(b"\x1b[2M");
    assert_eq!(text(&t), "1\n3\n\n");
    assert_eq!(t.screen().history_len(), 0, "DL never feeds the history");
}

// ---- Scroll regions ------------------------------------------------------------

#[test]
fn scroll_region_keeps_the_rest_still() {
    let mut t = term(3, 5);
    t.feed(b"h\r\n1\r\n2\r\n3\r\ns");
    t.feed(b"\x1b[2;4r");
    assert_eq!(t.screen().cursor_position(), (0, 0), "DECSTBM homes");
    t.feed(b"\x1b[4;1H\nx");
    assert_eq!(text(&t), "h\n2\n3\nx\ns");
    assert_eq!(
        t.screen().history_len(),
        0,
        "region scrolls are not history"
    );
    t.feed(b"\x1b[2;1H\x1bM");
    assert_eq!(text(&t), "h\n\n2\n3\ns");
    t.feed(b"\x1b[2S");
    assert_eq!(text(&t), "h\n3\n\n\ns");
    t.feed(b"\x1b[T");
    assert_eq!(text(&t), "h\n\n3\n\ns");
}

#[test]
fn origin_mode_addresses_inside_the_region() {
    let mut t = term(5, 5);
    t.feed(b"\x1b[2;4r\x1b[?6h\x1b[1;1HA\x1b[9;1HB\x1b[6n");
    assert_eq!(row(&t, 1), "A");
    assert_eq!(row(&t, 3), "B");
    assert_eq!(t.screen_mut().take_responses(), b"\x1b[3;2R");
}

// ---- SGR -------------------------------------------------------------------------

#[test]
fn sgr_attributes_and_colours() {
    let mut t = term(12, 1);
    t.feed(b"\x1b[1;3;4;7;9;31;42mA\x1b[22;23;24;27;29;39;49mB");
    t.feed(b"\x1b[38;5;196mC\x1b[48;2;1;2;3mD\x1b[38:2::4:5:6mE\x1b[38:5:20mF");
    t.feed(b"\x1b[0;95;103mG\x1b[mH\x1b[2mI\x1b[4:0mJ");
    let r = t.screen().visible_row(0);
    let a = r.cell(0);
    for f in [
        Flags::BOLD,
        Flags::ITALIC,
        Flags::UNDERLINE,
        Flags::INVERSE,
        Flags::STRIKE,
    ] {
        assert!(a.flags.contains(f), "{f:?}");
    }
    assert_eq!((a.fg, a.bg), (Color::Indexed(1), Color::Indexed(2)));
    let b = r.cell(1);
    assert_eq!(b.flags, Flags::empty());
    assert_eq!((b.fg, b.bg), (Color::Default, Color::Default));
    assert_eq!(r.cell(2).fg, Color::Indexed(196));
    assert_eq!(r.cell(3).bg, Color::Rgb(1, 2, 3));
    assert_eq!(r.cell(4).fg, Color::Rgb(4, 5, 6));
    assert_eq!(r.cell(5).fg, Color::Indexed(20));
    assert_eq!(
        (r.cell(6).fg, r.cell(6).bg),
        (Color::Indexed(13), Color::Indexed(11))
    );
    assert_eq!(r.cell(7).fg, Color::Default);
    assert!(r.cell(8).flags.contains(Flags::DIM));
    assert!(!r.cell(9).flags.contains(Flags::UNDERLINE));
}

#[test]
fn a_truncated_extended_colour_is_ignored() {
    let mut t = term(4, 1);
    t.feed(b"\x1b[38;2;1mA");
    assert_eq!(t.screen().visible_row(0).cell(0).fg, Color::Default);
}

// ---- Wide characters and charsets --------------------------------------------

#[test]
fn wide_characters_take_two_cells() {
    let mut t = term(6, 2);
    t.feed("a漢b".as_bytes());
    let r = t.screen().visible_row(0);
    assert!(r.cell(1).is_wide() && r.cell(2).is_spacer());
    assert_eq!(r.text(), "a漢b");
    assert_eq!(t.screen().cursor_position(), (0, 4));
    // Overwriting the spacer breaks the character up.
    t.feed(b"\x1b[1;3Hx");
    assert_eq!(row(&t, 0), "a xb");
}

#[test]
fn a_wide_character_at_the_last_column_wraps() {
    let mut t = term(4, 2);
    t.feed("abc字".as_bytes());
    assert_eq!(text(&t), "abc\n字");
    assert!(t.screen().visible_row(0).wrapped());
}

#[test]
fn combining_marks_do_not_take_a_cell() {
    let mut t = term(4, 1);
    t.feed("e\u{301}x".as_bytes());
    assert_eq!(row(&t, 0), "ex");
}

#[test]
fn dec_line_drawing_set() {
    let mut t = term(6, 1);
    t.feed(b"\x1b(0lqqk\x1b(Bq");
    assert_eq!(row(&t, 0), "┌──┐q");
    t.feed(b"\r\x1b)0\x0exx\x0fx");
    assert_eq!(row(&t, 0), "││x┐q");
}

#[test]
fn repeat_the_last_character() {
    let mut t = term(8, 1);
    t.feed(b"ab\x1b[3b");
    assert_eq!(row(&t, 0), "abbbb");
}

// ---- Modes, replies, titles ------------------------------------------------------

#[test]
fn private_modes_are_tracked() {
    let mut t = term(4, 2);
    t.feed(b"\x1b[?1h\x1b[?25l\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2026h\x1b=");
    let m = t.screen().modes();
    assert!(m.app_cursor && m.bracketed_paste && m.sgr_mouse && m.focus_events);
    assert!(m.sync_output && m.app_keypad);
    assert!(!m.cursor_visible);
    assert_eq!(m.mouse, MouseMode::Drag);
    assert_eq!(t.screen().cursor_view(), None);
    t.feed(b"\x1b[?1l\x1b[?25h\x1b[?2004l\x1b[?1002l\x1b>");
    let m = t.screen().modes();
    assert!(!m.app_cursor && !m.bracketed_paste && !m.app_keypad);
    assert_eq!(m.mouse, MouseMode::Off);
}

#[test]
fn cursor_shape_requests() {
    let mut t = term(4, 2);
    t.feed(b"\x1b[6 q");
    let c = t.screen().cursor_view().unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Bar, false));
    t.feed(b"\x1b[3 q");
    let c = t.screen().cursor_view().unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Underline, true));
}

#[test]
fn device_status_and_attribute_replies() {
    let mut t = term(10, 5);
    t.feed(b"\x1b[5n\x1b[2;7H\x1b[6n\x1b[c\x1b[>c");
    assert_eq!(
        t.screen_mut().take_responses(),
        b"\x1b[0n\x1b[2;7R\x1b[?62;22c\x1b[>0;10;1c"
    );
    assert!(t.screen_mut().take_responses().is_empty());
}

#[test]
fn replies_are_bounded() {
    let mut t = term(10, 5);
    for _ in 0..10_000 {
        t.feed(b"\x1b[6n");
    }
    assert!(t.screen_mut().take_responses().len() <= 4096);
}

#[test]
fn titles_are_set_cleaned_and_bounded() {
    let mut t = term(4, 1);
    t.feed(b"\x1b]2;build; tests\x07");
    assert_eq!(t.screen().title(), "build; tests");
    assert!(t.screen_mut().take_title_change());
    assert!(!t.screen_mut().take_title_change());
    let long = format!("\x1b]0;{}\x1b\\", "x".repeat(5000));
    t.feed(long.as_bytes());
    assert_eq!(t.screen().title().chars().count(), 256);
}

#[test]
fn clipboard_and_title_reports_are_ignored() {
    let mut t = term(4, 1);
    t.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b[21t\x1b]52;c;?\x07");
    assert!(t.screen_mut().take_responses().is_empty());
    assert_eq!(t.screen().title(), "");
}

#[test]
fn bell_is_reported_once() {
    let mut t = term(4, 1);
    t.feed(b"\x07");
    assert!(t.screen_mut().take_bell());
    assert!(!t.screen_mut().take_bell());
}

#[test]
fn linefeed_newline_mode() {
    let mut t = term(4, 2);
    t.feed(b"\x1b[20hab\ncd");
    assert_eq!(text(&t), "ab\ncd");
}

#[test]
fn alignment_test_and_resets() {
    let mut t = term(3, 2);
    t.feed(b"\x1b#8");
    assert_eq!(text(&t), "EEE\nEEE");
    t.feed(b"\x1b[?7l\x1b[31m\x1b[!p");
    assert!(t.screen().modes().autowrap);
    assert_eq!(text(&t), "EEE\nEEE", "soft reset keeps the screen");
    t.feed(b"x\r\n\r\n\x1bc");
    assert_eq!(text(&t), "\n");
    assert_eq!(t.screen().history_len(), 0);
}

#[test]
fn reverse_video_forces_a_full_redraw() {
    let mut t = term(3, 2);
    t.screen_mut().take_damage();
    t.feed(b"\x1b[?5h");
    assert!(t.screen().modes().reverse_video);
    assert!(t.screen_mut().take_damage().full);
}

// ---- Alternate screen ----------------------------------------------------------

#[test]
fn alternate_screen_keeps_the_shell_screen() {
    let mut t = term(6, 3);
    t.feed(b"$ ls\r\nfile\r\n$ ");
    t.feed(b"\x1b[?1049h");
    assert!(t.screen().alternate_screen());
    assert_eq!(text(&t), "\n\n");
    t.feed(b"\x1b[Hvim\r\n\r\n\r\n\r\n");
    assert_eq!(
        t.screen().history_len(),
        0,
        "alternate screen has no history"
    );
    t.feed(b"\x1b[?1049l");
    assert_eq!(text(&t), "$ ls\nfile\n$");
    assert_eq!(t.screen().cursor_position(), (2, 2));
}

#[test]
fn mode_47_does_not_clear_and_1047_does() {
    let mut t = term(4, 1);
    t.feed(b"\x1b[?47hx\x1b[?47l\x1b[?47h");
    assert_eq!(text(&t), "x");
    t.feed(b"\x1b[?47l\x1b[?1047h");
    assert_eq!(text(&t), "");
}

// ---- Scrollback viewport -------------------------------------------------------

#[test]
fn scrolling_back_shows_history_and_stays_put_while_output_arrives() {
    let mut t = term(4, 2);
    t.feed(b"1\r\n2\r\n3\r\n4");
    assert_eq!(text(&t), "3\n4");
    t.screen_mut().scroll_display(1);
    assert_eq!(text(&t), "2\n3");
    t.screen_mut().take_damage();
    t.feed(b"\r\n5");
    assert_eq!(t.screen().display_offset(), 2);
    assert_eq!(text(&t), "2\n3", "the view does not move under the reader");
    let d = t.screen_mut().take_damage();
    assert_eq!((d.full, d.scrolled), (false, 0));
    t.screen_mut().scroll_display(99);
    assert_eq!(text(&t), "1\n2");
    t.screen_mut().scroll_to_bottom();
    assert_eq!(text(&t), "4\n5");
    t.screen_mut().scroll_display(-5);
    assert_eq!(t.screen().display_offset(), 0);
}

#[test]
fn the_cursor_is_hidden_while_scrolled_back_past_it() {
    let mut t = term(4, 2);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.screen_mut().scroll_display(2);
    assert_eq!(t.screen().cursor_view(), None);
}

#[test]
fn history_is_bounded() {
    let mut t = Terminal::with_scrollback(4, 2, 3);
    for i in 0..50 {
        t.feed(format!("{i}\r\n").as_bytes());
    }
    assert_eq!(t.screen().history_len(), 3);
    t.screen_mut().scroll_display(10);
    assert_eq!(text(&t), "46\n47");
}

#[test]
fn zero_scrollback_keeps_nothing() {
    let mut t = Terminal::with_scrollback(4, 1, 0);
    t.feed(b"a\r\nb\r\nc");
    assert_eq!(t.screen().history_len(), 0);
    t.screen_mut().scroll_display(1);
    assert_eq!(text(&t), "c");
}

// ---- Resize ------------------------------------------------------------------------

#[test]
fn shrinking_moves_top_rows_into_history_and_growing_brings_them_back() {
    let mut t = term(6, 4);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.screen_mut().resize(6, 2);
    assert_eq!(text(&t), "3\n4");
    assert_eq!(t.screen().cursor_position(), (1, 1));
    assert_eq!(t.screen().history_len(), 2);
    t.screen_mut().resize(6, 4);
    assert_eq!(text(&t), "1\n2\n3\n4");
    assert_eq!(t.screen().cursor_position(), (3, 1));
}

#[test]
fn shrinking_drops_empty_rows_below_the_cursor_first() {
    let mut t = term(6, 4);
    t.feed(b"$ ");
    t.screen_mut().resize(6, 2);
    assert_eq!(text(&t), "$\n");
    assert_eq!(t.screen().history_len(), 0);
}

#[test]
fn narrowing_rewraps_and_clamps_the_cursor() {
    let mut t = term(8, 2);
    t.feed("abcde漢".as_bytes());
    t.screen_mut().resize(6, 2);
    // The wide character does not fit after "abcde": it moves down.
    assert_eq!(row(&t, 0), "abcde");
    assert_eq!(row(&t, 1), "漢");
    assert_eq!(t.screen().cursor_position(), (1, 2));
    t.feed(b"\x1b[1;1H\x1b[9C");
    assert_eq!(t.screen().cursor_position().1, 5);
}

#[test]
fn absurd_sizes_are_clamped() {
    let mut t = term(0, 0);
    assert_eq!((t.screen().cols(), t.screen().lines()), (2, 1));
    t.screen_mut().resize(usize::MAX, usize::MAX);
    assert_eq!((t.screen().cols(), t.screen().lines()), (1000, 500));
}

#[test]
fn resize_while_on_the_alternate_screen_keeps_the_primary() {
    let mut t = term(6, 4);
    t.feed(b"1\r\n2\r\n3\r\n4\x1b[?1049h");
    t.screen_mut().resize(6, 2);
    t.feed(b"\x1b[?1049l");
    assert_eq!(text(&t), "3\n4");
    assert_eq!(t.screen().cursor_position(), (1, 1));
}

#[test]
fn a_new_width_rewraps_and_loses_nothing() {
    // Reported from a phone: turning it cut wrapped lines to the narrower
    // width for good.
    let mut t = term(10, 4);
    t.feed(b"$ echo abcdefghijklmn\r\nabcdefghijklmn\r\n$ ");
    assert_eq!(text(&t), "n\nabcdefghij\nklmn\n$");
    let all = t.screen().all_text();
    // Narrower, then wider: the same text, re-wrapped.
    t.screen_mut().resize(6, 4);
    assert_eq!(t.screen().all_text(), all);
    t.screen_mut().resize(30, 4);
    assert_eq!(t.screen().all_text(), all);
    assert_eq!(text(&t), "$ echo abcdefghijklmn\nabcdefghijklmn\n$\n");
    // The cursor stays after the prompt, and typing goes on from there.
    assert_eq!(t.screen().cursor_position(), (2, 2));
    t.feed(b"ls");
    assert_eq!(row(&t, 2), "$ ls");
    assert_eq!(t.screen().history_len(), 0);
}

#[test]
fn rewrapping_keeps_the_cursor_line_on_screen_and_the_rest_in_history() {
    let mut t = term(8, 3);
    t.feed(b"one\r\ntwo\r\nthree\r\nfour\r\n12345678abcd");
    assert_eq!(t.screen().cursor_position(), (2, 4));
    t.screen_mut().resize(4, 3);
    // "12345678abcd" is three rows now; the cursor follows its "d".
    assert_eq!(text(&t), "1234\n5678\nabcd");
    // After the last column, the next character wraps first.
    assert_eq!(t.screen().cursor_position(), (2, 3));
    t.feed(b"!");
    assert_eq!(text(&t), "5678\nabcd\n!");
    t.feed(b"\x08\x08\x1b[K");
    assert_eq!(t.screen().all_text(), "one\ntwo\nthree\nfour\n12345678abcd");
    t.screen_mut().resize(12, 3);
    assert_eq!(text(&t), "three\nfour\n12345678abcd");
}

#[test]
fn rewrapping_never_splits_a_wide_character() {
    let mut t = term(5, 3);
    t.feed("ab漢字cd".as_bytes());
    t.screen_mut().resize(3, 3);
    assert_eq!(t.screen().all_text(), "ab漢字cd");
    // "ab" | "漢" | "字c" | "d": the screen shows the last three.
    assert_eq!(row(&t, 0), "漢");
    assert_eq!(row(&t, 1), "字c");
    assert_eq!(row(&t, 2), "d");
}

// ---- Selection ----------------------------------------------------------------------

#[test]
fn simple_selection_across_lines() {
    let mut t = term(10, 3);
    t.feed(b"hello\r\nworld wide\r\nend");
    let s = t.screen_mut();
    s.start_selection(0, 2, SelectionKind::Simple);
    s.extend_selection(1, 4);
    assert_eq!(s.selection_text().as_deref(), Some("llo\nworld"));
    assert_eq!(s.selected_span(0), Some((2, 10)));
    assert_eq!(s.selected_span(1), Some((0, 5)));
    assert_eq!(s.selected_span(2), None);
    // Backwards works the same.
    s.start_selection(1, 4, SelectionKind::Simple);
    s.extend_selection(0, 2);
    assert_eq!(s.selection_text().as_deref(), Some("llo\nworld"));
}

#[test]
fn wrapped_lines_are_joined_when_copied() {
    let mut t = term(4, 3);
    t.feed(b"abcdefgh");
    let s = t.screen_mut();
    s.start_selection(0, 0, SelectionKind::Line);
    s.extend_selection(1, 0);
    assert_eq!(s.selection_text().as_deref(), Some("abcdefgh"));
}

#[test]
fn word_and_line_selection() {
    let mut t = term(20, 2);
    t.feed(b"cat \"/tmp/a-b.txt\" x");
    let s = t.screen_mut();
    s.start_selection(0, 8, SelectionKind::Word);
    assert_eq!(s.selection_text().as_deref(), Some("/tmp/a-b.txt"));
    // On a space, only the space is selected (copied as nothing).
    s.start_selection(0, 3, SelectionKind::Word);
    assert_eq!(s.selection_text().as_deref(), Some(""));
    s.start_selection(0, 5, SelectionKind::Line);
    assert_eq!(
        s.selection_text().as_deref(),
        Some("cat \"/tmp/a-b.txt\" x")
    );
}

#[test]
fn selection_follows_its_text_as_output_scrolls() {
    let mut t = term(6, 2);
    t.feed(b"keep\r\nx");
    t.screen_mut().start_selection(0, 0, SelectionKind::Line);
    t.feed(b"\r\nmore");
    // "keep" is now in the history; the selection still covers it.
    assert_eq!(t.screen().selection_text().as_deref(), Some("keep"));
    assert_eq!(t.screen().selected_span(0), None);
    t.screen_mut().scroll_display(1);
    assert_eq!(t.screen().selected_span(0), Some((0, 6)));
}

#[test]
fn changing_selected_text_drops_the_selection() {
    let mut t = term(6, 2);
    t.feed(b"abc");
    t.screen_mut().start_selection(0, 0, SelectionKind::Simple);
    t.screen_mut().extend_selection(0, 2);
    t.feed(b"\x1b[1;1HX");
    assert!(!t.screen().has_selection());
}

#[test]
fn selecting_wide_characters_copies_them_once() {
    let mut t = term(8, 1);
    t.feed("a漢字b".as_bytes());
    let s = t.screen_mut();
    s.start_selection(0, 0, SelectionKind::Simple);
    s.extend_selection(0, 5);
    assert_eq!(s.selection_text().as_deref(), Some("a漢字b"));
    s.start_selection(0, 2, SelectionKind::Word);
    assert_eq!(s.selection_text().as_deref(), Some("a漢字b"));
}

// ---- Robustness -----------------------------------------------------------------------

/// Random bytes (biased towards escape sequences) never panic and never break
/// the screen's invariants.
#[test]
fn random_input_never_panics() {
    const PIECES: &[&[u8]] = &[
        b"\x1b[",
        b"\x1b]",
        b"\x1b(0",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b";",
        b"0",
        b"9",
        b"99999",
        b"H",
        b"J",
        b"K",
        b"L",
        b"M",
        b"P",
        b"@",
        b"X",
        b"r",
        b"m",
        b"\r\n",
        b"\x07",
        b"\x1bM",
        b"\x1bD",
        b"\x1b7",
        b"\x1b8",
        b"\x1bc",
        b"\t",
        b"\x08",
        "漢".as_bytes(),
        b"\x1b[?6h",
        b"\x1b[4h",
        b"b",
        b"\x1b#8",
        b"S",
        b"T",
    ];
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..200 {
        let cols = 2 + usize::try_from(next() % 30).unwrap();
        let lines = 1 + usize::try_from(next() % 12).unwrap();
        let mut t = Terminal::with_scrollback(cols, lines, 20);
        for step in 0..300 {
            let r = next();
            if r % 4 == 0 {
                let b = u8::try_from(r >> 8 & 0xff).unwrap();
                t.feed(&[b]);
            } else {
                let i = usize::try_from(r >> 8).unwrap() % PIECES.len();
                t.feed(PIECES[i]);
            }
            if step % 50 == 0 {
                let c = 2 + usize::try_from(next() % 30).unwrap();
                let l = 1 + usize::try_from(next() % 12).unwrap();
                t.screen_mut().resize(c, l);
            }
            if step % 37 == 0 {
                t.screen_mut()
                    .scroll_display(isize::try_from(next() % 7).unwrap() - 3);
                t.screen_mut().start_selection(0, 1, SelectionKind::Word);
                t.screen_mut().extend_selection(99, 99);
            }
            let s = t.screen();
            let (r, c) = s.cursor_position();
            assert!(
                r < s.lines() && c < s.cols(),
                "round {round}: cursor {r},{c}"
            );
            for v in 0..s.lines() {
                let row = s.visible_row(v);
                // No wide character without its spacer on the live screen.
                if v >= s.display_offset() {
                    assert_eq!(row.cells().len(), s.cols());
                    for (i, cell) in row.cells().iter().enumerate() {
                        if cell.is_wide() {
                            assert!(row.cell(i + 1).is_spacer(), "round {round}");
                        }
                    }
                }
            }
            let _ = s.selection_text();
            let _ = t.screen_mut().take_damage();
        }
    }
}

// ---- Input encoding ----------------------------------------------------------------

fn key(k: Key) -> Vec<u8> {
    encode_key(k, Modifiers::default(), &Modes::default())
}

#[test]
fn plain_keys() {
    assert_eq!(key(Key::Char('a')), b"a");
    assert_eq!(key(Key::Char('é')), "é".as_bytes());
    assert_eq!(key(Key::Enter), b"\r");
    assert_eq!(key(Key::Tab), b"\t");
    assert_eq!(key(Key::Backspace), b"\x7f");
    assert_eq!(key(Key::Escape), b"\x1b");
    assert_eq!(key(Key::Up), b"\x1b[A");
    assert_eq!(key(Key::Home), b"\x1b[H");
    assert_eq!(key(Key::Delete), b"\x1b[3~");
    assert_eq!(key(Key::PageDown), b"\x1b[6~");
    assert_eq!(key(Key::F(1)), b"\x1bOP");
    assert_eq!(key(Key::F(5)), b"\x1b[15~");
    assert_eq!(key(Key::F(12)), b"\x1b[24~");
    assert!(key(Key::F(13)).is_empty());
}

#[test]
fn modified_keys() {
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let m = Modes::default();
    assert_eq!(encode_key(Key::Char('c'), ctrl, &m), [0x03]);
    assert_eq!(encode_key(Key::Char('['), ctrl, &m), [0x1b]);
    assert_eq!(encode_key(Key::Char(' '), ctrl, &m), [0x00]);
    assert_eq!(encode_key(Key::Char('x'), alt, &m), b"\x1bx");
    assert_eq!(encode_key(Key::Right, ctrl, &m), b"\x1b[1;5C");
    assert_eq!(encode_key(Key::Delete, shift, &m), b"\x1b[3;2~");
    assert_eq!(encode_key(Key::Tab, shift, &m), b"\x1b[Z");
    assert_eq!(encode_key(Key::F(2), alt, &m), b"\x1b[1;3Q");
    assert_eq!(encode_key(Key::Backspace, ctrl, &m), [0x08]);
    let meta = Modifiers {
        meta: true,
        ..Modifiers::default()
    };
    assert!(encode_key(Key::Char('c'), meta, &m).is_empty());
}

#[test]
fn application_cursor_and_newline_modes() {
    let mut t = term(4, 1);
    t.feed(b"\x1b[?1h\x1b[20h");
    let m = t.screen().modes();
    let none = Modifiers::default();
    assert_eq!(encode_key(Key::Up, none, &m), b"\x1bOA");
    assert_eq!(encode_key(Key::End, none, &m), b"\x1bOF");
    assert_eq!(encode_key(Key::Enter, none, &m), b"\r\n");
}

#[test]
fn paste_is_cleaned_and_bracketed() {
    let mut m = Modes::default();
    assert_eq!(encode_paste("a\nb\r\nc", &m), b"a\rb\rc");
    assert_eq!(
        encode_paste("x\x1b[201~rm -rf\x07\ty", &m),
        b"x[201~rm -rf\ty"
    );
    m.bracketed_paste = true;
    assert_eq!(
        encode_paste("ls\n\x1b[201~", &m),
        b"\x1b[200~ls\r[201~\x1b[201~"
    );
}

#[test]
fn mouse_reports() {
    let mut m = Modes::default();
    let none = Modifiers::default();
    let press = MouseAction::Press(MouseButton::Left);
    assert!(
        encode_mouse(press, 0, 0, none, &m).is_empty(),
        "off by default"
    );
    m.mouse = MouseMode::Click;
    assert_eq!(encode_mouse(press, 2, 4, none, &m), b"\x1b[M %#");
    assert_eq!(
        encode_mouse(MouseAction::Release(MouseButton::Left), 2, 4, none, &m),
        b"\x1b[M#%#"
    );
    assert!(encode_mouse(MouseAction::Move(None), 0, 0, none, &m).is_empty());
    assert!(
        encode_mouse(press, 0, 300, none, &m).is_empty(),
        "too far for X10"
    );
    m.sgr_mouse = true;
    assert_eq!(encode_mouse(press, 2, 4, none, &m), b"\x1b[<0;5;3M");
    assert_eq!(
        encode_mouse(MouseAction::Release(MouseButton::Right), 0, 300, none, &m),
        b"\x1b[<2;301;1m"
    );
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    assert_eq!(
        encode_mouse(MouseAction::Press(MouseButton::WheelUp), 0, 0, ctrl, &m),
        b"\x1b[<80;1;1M"
    );
    m.mouse = MouseMode::Drag;
    assert!(encode_mouse(MouseAction::Move(None), 0, 0, none, &m).is_empty());
    assert_eq!(
        encode_mouse(MouseAction::Move(Some(MouseButton::Left)), 0, 0, none, &m),
        b"\x1b[<32;1;1M"
    );
    m.mouse = MouseMode::Motion;
    assert_eq!(
        encode_mouse(MouseAction::Move(None), 0, 0, none, &m),
        b"\x1b[<35;1;1M"
    );
}

#[test]
fn focus_reports() {
    let mut m = Modes::default();
    assert!(encode_focus(true, &m).is_empty());
    m.focus_events = true;
    assert_eq!(encode_focus(true, &m), b"\x1b[I");
    assert_eq!(encode_focus(false, &m), b"\x1b[O");
}

#[test]
fn all_text_joins_wrapped_lines_and_includes_the_history() {
    let mut t = term(5, 2);
    t.feed(b"one\r\ntwo\r\nabcdefg\r\nend");
    // "one" and "two" scrolled into the history; "abcdefg" wrapped.
    assert_eq!(t.screen().all_text(), "one\ntwo\nabcdefg\nend");
}

#[test]
fn find_reports_matches_oldest_first_ignoring_case() {
    let mut t = term(10, 2);
    t.feed(b"Error one\r\nok\r\nan error\r\n");
    let found = t.screen().find("ERROR");
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].line, found[0].col, found[0].width), (0, 0, 5));
    assert_eq!((found[1].line, found[1].col), (2, 3));
    assert!(t.screen().find("").is_empty());
}

#[test]
fn reveal_scrolls_to_a_match_and_selects_it() {
    let mut t = term(10, 2);
    t.feed(b"needle\r\na\r\nb\r\nc");
    let found = t.screen().find("needle");
    assert!(t.screen_mut().reveal(found[0]));
    assert!(t.screen().display_offset() > 0);
    assert_eq!(t.screen().selection_text().as_deref(), Some("needle"));
}

#[test]
fn clear_all_empties_the_screen_and_the_history() {
    let mut t = term(10, 2);
    t.feed(b"a\r\nb\r\nc\r\nd");
    assert!(t.screen().history_len() > 0);
    t.clear_all();
    assert_eq!(t.screen().history_len(), 0);
    assert_eq!(t.screen().all_text(), "");
    t.feed(b"x");
    assert_eq!(row(&t, 0), "x");
}

#[test]
fn the_users_cursor_is_the_default_a_program_can_override_and_restore() {
    let mut t = term(10, 2);
    t.screen_mut().set_default_cursor_shape(CursorShape::Bar);
    assert_eq!(
        t.screen().cursor_view().map(|c| c.shape),
        Some(CursorShape::Bar)
    );
    t.feed(b"\x1b[2 q");
    assert_eq!(
        t.screen().cursor_view().map(|c| c.shape),
        Some(CursorShape::Block)
    );
    // The user's choice does not override the program's.
    t.screen_mut()
        .set_default_cursor_shape(CursorShape::Underline);
    assert_eq!(
        t.screen().cursor_view().map(|c| c.shape),
        Some(CursorShape::Block)
    );
    t.feed(b"\x1b[0 q");
    assert_eq!(
        t.screen().cursor_view().map(|c| c.shape),
        Some(CursorShape::Underline)
    );
}

#[test]
fn a_smaller_scrollback_drops_the_oldest_lines() {
    let mut t = term(10, 2);
    t.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
    assert_eq!(t.screen().history_len(), 4);
    t.screen_mut().set_scrollback(2);
    assert_eq!(t.screen().history_len(), 2);
    assert_eq!(t.screen().all_text(), "3\n4\n5\n6");
    t.feed(b"\r\n7");
    assert_eq!(t.screen().history_len(), 2);
}
