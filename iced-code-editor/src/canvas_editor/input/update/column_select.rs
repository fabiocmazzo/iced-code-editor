//! Column (box) selection: `Shift+Alt+drag`, middle-button drag and
//! `Ctrl+Shift+Alt+arrows`, plus the screen column that
//! `Ctrl+Alt+Up`/`Down` keep while adding cursors.
//!
//! A column selection is a rectangle in screen space: from an anchor (a
//! logical line and an x) to a head (another line and x). Every logical
//! line between the two gets one cursor, selecting from the anchor x to the
//! head x measured on that line, so tabs, wide characters and virtual text
//! keep the rectangle straight on screen. With wrapping on, the rectangle
//! follows logical lines and x counts from the start of the logical line.

use iced::Task;

use crate::canvas_editor::metrics::measure_char_width;
use crate::canvas_editor::virtual_text::width_between;
use crate::canvas_editor::{CodeEditor, Message, cursor_set::Cursor};

/// Upper bound on the cursors a column selection creates, so a drag over a
/// huge file stays responsive. The lines nearest the head are kept.
pub(crate) const MAX_COLUMN_CURSORS: usize = 10_000;

/// The rectangle of the current column selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ColumnSelection {
    pub(crate) anchor_line: usize,
    pub(crate) anchor_x: f32,
    pub(crate) head_line: usize,
    pub(crate) head_x: f32,
    /// The mouse button that started it is still down.
    pub(crate) dragging: bool,
    /// Primary position and cursor count right after the rectangle was
    /// applied; if they changed, the cursors were moved or edited and the
    /// keyboard starts a new rectangle from the primary cursor.
    pub(crate) applied: ((usize, usize), usize),
}

impl CodeEditor {
    /// X of the caret at `col` of logical `line`, from the start of the
    /// line (no gutter, no horizontal scroll), before the virtual text at
    /// `col`.
    pub(crate) fn line_x_of_col(&self, line: usize, col: usize) -> f32 {
        let virtual_text = self.virtual_text_widths(line);
        let text: f32 = self
            .buffer
            .line(line)
            .chars()
            .take(col)
            .map(|c| {
                measure_char_width(c, self.full_char_width, self.char_width)
            })
            .sum();
        text + width_between(&virtual_text, 0, col, false)
    }

    /// Column of logical `line` nearest to `x` (from the start of the
    /// line), with the same rounding as a click.
    pub(crate) fn line_col_at_x(&self, line: usize, x: f32) -> usize {
        let virtual_text = self.virtual_text_widths(line);
        let mut width = 0.0;
        let mut col = 0;
        for c in self.buffer.line(line).chars() {
            width += width_between(&virtual_text, col, col, true);
            if width > x {
                break;
            }
            let char_width =
                measure_char_width(c, self.full_char_width, self.char_width);
            if width + char_width / 2.0 > x {
                break;
            }
            width += char_width;
            col += 1;
        }
        col
    }

    /// The logical line under a canvas `point` and its x from the start of
    /// that line. `None` in the gutter.
    pub(crate) fn line_and_x_at_point(
        &self,
        point: iced::Point,
    ) -> Option<(usize, f32)> {
        let (line, _) = self.calculate_cursor_from_point(point)?;
        let visual_lines = self.visual_lines_cached(self.viewport_width);
        let visual_index = (point.y / self.line_height) as usize;
        let segment_start = visual_lines
            .get(visual_index)
            .filter(|v| v.logical_line == line)
            .map_or(0, |v| v.start_col);
        let x_in_segment = (point.x - self.gutter_width() - 5.0
            + self.horizontal_scroll_offset)
            .max(0.0);
        Some((line, self.line_x_of_col(line, segment_start) + x_in_segment))
    }

    /// Replaces the cursors with one per line of `selection`.
    pub(crate) fn apply_column_selection(
        &mut self,
        mut selection: ColumnSelection,
    ) {
        let hidden = self.hidden_lines_set();
        let (top, bottom) = if selection.anchor_line <= selection.head_line {
            (selection.anchor_line, selection.head_line)
        } else {
            (selection.head_line, selection.anchor_line)
        };
        let (top, bottom) = if bottom - top >= MAX_COLUMN_CURSORS {
            if selection.head_line == top {
                (top, top + MAX_COLUMN_CURSORS - 1)
            } else {
                (bottom + 1 - MAX_COLUMN_CURSORS, bottom)
            }
        } else {
            (top, bottom)
        };
        let left = selection.anchor_x.min(selection.head_x);

        let mut cursors = Vec::new();
        let mut primary = 0;
        for line in top..=bottom {
            if hidden.contains(&line) {
                continue;
            }
            let len = self.buffer.line_len(line);
            // A line that ends before the rectangle starts is left out, as
            // in VS Code; the head's line always keeps a cursor.
            let short =
                self.line_x_of_col(line, len) + self.char_width / 2.0 < left;
            if short && line != selection.head_line {
                continue;
            }
            let anchor = self.line_col_at_x(line, selection.anchor_x);
            let position = self.line_col_at_x(line, selection.head_x);
            let mut cursor = Cursor::new((line, position));
            if anchor != position {
                cursor.anchor = Some((line, anchor));
            }
            if line == selection.head_line {
                primary = cursors.len();
            }
            cursors.push(cursor);
        }
        if cursors.is_empty() {
            return;
        }
        let count = cursors.len();
        self.cursors.replace_sorted(cursors, primary);
        selection.applied = (self.cursors.primary_position(), count);
        self.column_selection = Some(selection);
        self.overlay_cache.clear();
        self.reset_cursor_blink();
    }

    /// `Shift+Alt+press` or a middle-button press: starts a column
    /// selection at `point`.
    pub(crate) fn handle_column_select_start_msg(
        &mut self,
        point: iced::Point,
    ) -> Task<Message> {
        if self.vim_enabled {
            return self.handle_mouse_click_msg(point);
        }
        let Some((line, x)) = self.line_and_x_at_point(point) else {
            return Task::none();
        };
        self.take_focus_from_click();
        self.end_grouping_if_active();
        self.apply_column_selection(ColumnSelection {
            anchor_line: line,
            anchor_x: x,
            head_line: line,
            head_x: x,
            dragging: true,
            applied: ((0, 0), 0),
        });
        self.is_dragging = true;
        self.drag_viewport_point = None;
        self.show_cursor = true;
        Task::none()
    }

    /// Moves the head of a column selection that is being dragged to
    /// `point`. Returns `false` when no column drag is under way.
    pub(crate) fn drag_column_selection(&mut self, point: iced::Point) -> bool {
        let Some(selection) = self.column_selection.filter(|s| s.dragging)
        else {
            return false;
        };
        if let Some((line, x)) = self.line_and_x_at_point(point) {
            let moved =
                ColumnSelection { head_line: line, head_x: x, ..selection };
            if moved != selection {
                self.apply_column_selection(moved);
            }
        }
        true
    }

    /// The column selection still on screen, unchanged since it was
    /// applied.
    fn live_column_selection(&self) -> Option<ColumnSelection> {
        self.column_selection.filter(|s| {
            s.applied == (self.cursors.primary_position(), self.cursors.len())
        })
    }

    /// `Ctrl+Shift+Alt+arrows`: grows or shrinks the column selection by
    /// `lines` lines and `columns` columns, starting from the primary
    /// cursor when there is none.
    pub(crate) fn handle_extend_column_selection_msg(
        &mut self,
        lines: i8,
        columns: i8,
    ) -> Task<Message> {
        if self.vim_enabled {
            return Task::none();
        }
        self.end_grouping_if_active();
        let mut selection = self.live_column_selection().unwrap_or_else(|| {
            let primary = self.cursors.primary();
            let anchor = primary.anchor.unwrap_or(primary.position);
            let head = primary.position;
            ColumnSelection {
                anchor_line: anchor.0,
                anchor_x: self.line_x_of_col(anchor.0, anchor.1),
                head_line: head.0,
                head_x: self.line_x_of_col(head.0, head.1),
                dragging: false,
                applied: ((0, 0), 0),
            }
        });
        selection.dragging = false;

        if lines != 0 {
            let hidden = self.hidden_lines_set();
            let last = self.buffer.line_count().saturating_sub(1);
            let mut line = selection.head_line;
            loop {
                let next = if lines < 0 {
                    line.checked_sub(1)
                } else {
                    (line < last).then_some(line + 1)
                };
                match next {
                    Some(next) => {
                        line = next;
                        if !hidden.contains(&line) {
                            break;
                        }
                    }
                    None => {
                        line = selection.head_line;
                        break;
                    }
                }
            }
            selection.head_line = line;
        }

        if columns != 0 {
            let line = selection.head_line;
            let end = self.line_x_of_col(line, self.buffer.line_len(line));
            let col = self.line_col_at_x(line, selection.head_x);
            selection.head_x = if columns > 0 {
                // Past the end of the head's line the rectangle still
                // widens, for the longer lines around it.
                if selection.head_x + self.char_width / 2.0 >= end {
                    selection.head_x.max(end) + self.char_width
                } else {
                    self.line_x_of_col(line, col + 1)
                }
            } else if selection.head_x > end + self.char_width / 2.0 {
                (selection.head_x - self.char_width).max(end)
            } else {
                self.line_x_of_col(line, col.saturating_sub(1))
            };
        }

        self.apply_column_selection(selection);
        self.scroll_to_cursor()
    }

    /// The screen x that `Ctrl+Alt+Up`/`Down` keep across a series of added
    /// cursors: the one saved by the previous step when the primary cursor
    /// is still the one it added, else the primary cursor's.
    pub(crate) fn vertical_goal_x(&self) -> f32 {
        let primary = self.cursors.primary_position();
        match self.vertical_goal {
            Some((x, position)) if position == primary => x,
            _ => self.line_x_of_col(primary.0, primary.1),
        }
    }

    /// Adds a cursor on `line` at the screen x `goal`, and remembers it for
    /// the next `Ctrl+Alt+Up`/`Down`.
    pub(crate) fn add_cursor_at_goal(&mut self, line: usize, goal: f32) {
        let col = self.line_col_at_x(line, goal);
        self.cursors.add_cursor((line, col));
        self.vertical_goal = Some((goal, self.cursors.primary_position()));
        self.overlay_cache.clear();
        self.reset_cursor_blink();
    }
}

#[cfg(test)]
mod tests {
    use crate::canvas_editor::{CodeEditor, Message};

    fn editor(text: &str) -> CodeEditor {
        let mut editor = CodeEditor::new(text, "txt");
        editor.viewport_width = 800.0;
        editor.viewport_height = 600.0;
        editor
    }

    /// Canvas point at the start of `col` cells of `line` (no wrapping).
    fn at(editor: &CodeEditor, line: usize, cells: f32) -> iced::Point {
        iced::Point::new(
            editor.gutter_width() + 5.0 + editor.char_width * cells,
            editor.line_height * (line as f32 + 0.5),
        )
    }

    fn selections(
        editor: &CodeEditor,
    ) -> Vec<((usize, usize), (usize, usize))> {
        editor
            .cursors
            .iter()
            .map(|c| (c.anchor.unwrap_or(c.position), c.position))
            .collect()
    }

    #[test]
    fn dragging_a_rectangle_gives_one_selection_per_line() {
        let mut e = editor("abcdef\nab\nabcdef\nabcd");
        let _ = e.update(&Message::ColumnSelectStart(at(&e, 0, 1.0)));
        let _ = e.update(&Message::MouseDrag(at(&e, 3, 3.0)));
        let _ = e.update(&Message::MouseRelease);
        // "ab" ends inside the rectangle: cursor at its end.
        assert_eq!(
            selections(&e),
            vec![
                ((0, 1), (0, 3)),
                ((1, 1), (1, 2)),
                ((2, 1), (2, 3)),
                ((3, 1), (3, 3)),
            ]
        );
        assert_eq!(e.cursors.primary_position(), (3, 3));
        // Typing replaces every selection.
        let _ = e.update(&Message::CharacterInput('X'));
        assert_eq!(e.buffer.to_string(), "aXdef\naX\naXdef\naXd");
    }

    #[test]
    fn lines_shorter_than_the_rectangle_are_left_out() {
        let mut e = editor("abcdef\na\nabcdef");
        let _ = e.update(&Message::ColumnSelectStart(at(&e, 0, 3.0)));
        let _ = e.update(&Message::MouseDrag(at(&e, 2, 5.0)));
        assert_eq!(selections(&e), vec![((0, 3), (0, 5)), ((2, 3), (2, 5))]);
    }

    #[test]
    fn a_vertical_drag_gives_bare_cursors_and_dragging_up_works() {
        let mut e = editor("one\ntwo\nthree");
        let _ = e.update(&Message::ColumnSelectStart(at(&e, 2, 2.0)));
        let _ = e.update(&Message::MouseDrag(at(&e, 0, 2.0)));
        assert_eq!(e.cursors.len(), 3);
        assert!(e.cursors.iter().all(|c| c.anchor.is_none()));
        assert_eq!(e.cursors.primary_position(), (0, 2));
    }

    #[test]
    fn tabs_and_wide_characters_keep_the_rectangle_straight() {
        // A tab is TAB_WIDTH (4) cells, a CJK character two: "a" sits at
        // cell 4 on every line, at columns 1, 2 and 4.
        let mut e = editor("\tab\n字字ab\nxxxxab");
        e.full_char_width = e.char_width * 2.0;
        let _ = e.update(&Message::ColumnSelectStart(at(&e, 0, 4.0)));
        let _ = e.update(&Message::MouseDrag(at(&e, 2, 5.0)));
        assert_eq!(
            selections(&e),
            vec![((0, 1), (0, 2)), ((1, 2), (1, 3)), ((2, 4), (2, 5))]
        );
        let _ = e.update(&Message::CharacterInput('X'));
        assert_eq!(e.buffer.to_string(), "\tXb\n字字Xb\nxxxxXb");
    }

    #[test]
    fn a_plain_click_ends_the_column_drag() {
        let mut e = editor("abc\nabc\nabc");
        let _ = e.update(&Message::ColumnSelectStart(at(&e, 0, 1.0)));
        let _ = e.update(&Message::MouseRelease);
        let _ = e.update(&Message::MouseClick(at(&e, 0, 0.0)));
        let _ = e.update(&Message::MouseDrag(at(&e, 2, 2.0)));
        assert_eq!(e.cursors.len(), 1);
        assert_eq!(
            e.cursors.primary().selection_range(),
            Some(((0, 0), (2, 2)))
        );
    }

    #[test]
    fn keyboard_grows_the_rectangle_from_the_caret() {
        let mut e = editor("abcd\nab\nabcd");
        e.cursors.set_single((0, 1));
        let _ = e.update(&Message::ExtendColumnSelection(1, 0));
        let _ = e.update(&Message::ExtendColumnSelection(1, 0));
        let _ = e.update(&Message::ExtendColumnSelection(0, 1));
        let _ = e.update(&Message::ExtendColumnSelection(0, 1));
        // The middle line is two long: past its end the rectangle still
        // widens for the others.
        let _ = e.update(&Message::ExtendColumnSelection(0, 1));
        assert_eq!(
            selections(&e),
            vec![((0, 1), (0, 4)), ((1, 1), (1, 2)), ((2, 1), (2, 4))]
        );
        let _ = e.update(&Message::ExtendColumnSelection(0, -1));
        assert_eq!(selections(&e)[0], ((0, 1), (0, 3)));
        let _ = e.update(&Message::ExtendColumnSelection(-1, 0));
        assert_eq!(e.cursors.len(), 2);
        // Moving the cursors starts a new rectangle from the primary one.
        e.cursors.set_single((1, 0));
        let _ = e.update(&Message::ExtendColumnSelection(1, 0));
        assert_eq!(e.cursors.len(), 2);
    }

    #[test]
    fn add_cursor_below_keeps_the_screen_column_past_short_lines() {
        let mut e = editor("abcdef\nab\nabcdef\n\tx");
        e.cursors.set_single((0, 5));
        let _ = e.update(&Message::AddCursorBelow);
        let _ = e.update(&Message::AddCursorBelow);
        let positions: Vec<_> = e.cursors.iter().map(|c| c.position).collect();
        assert_eq!(positions, vec![(0, 5), (1, 2), (2, 5)]);
        // A tab before is wider than one character: the cursor lands
        // under the others on screen, not at column 5.
        let _ = e.update(&Message::AddCursorBelow);
        assert_eq!(e.cursors.primary_position(), (3, 2));
    }
}
