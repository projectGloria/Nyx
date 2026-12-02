//! Copyable command/input and output ranges in the retained terminal grid.
//!
//! Prompt signatures come from shell integration (with conventional prompt detection for
//! profiles without integration). Ranges are resolved against the current grid, so scrolling,
//! reflow and history eviction cannot leave stale line numbers pointing at another command.

use alacritty_terminal::{grid::Dimensions, index::{Column, Line, Point},
    term::{cell::Flags, Term, TermMode}};
use super::proxy::EventProxy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Input,
    Output,
    /// Fenced backtick code block (```` ``` ... ``` ````). `Block::start..=end` cover the fence
    /// rows for highlighting; `content_start..=content_end` are the inner code rows to copy.
    CodeBlock {
        content_start: Line,
        content_end: Line,
        indent: usize,
    },
    /// Inline backtick code span (`` `code` ``). `Block::start..=end` cover the span including
    /// backticks; `content_start..=content_end` are the inner code cells to copy.
    InlineCode {
        content_start: Point,
        content_end: Point,
    },
}

impl Kind {
    pub fn is_code(self) -> bool {
        matches!(self, Self::CodeBlock { .. } | Self::InlineCode { .. })
    }
}

/// How many distinct prompt signatures to remember.
///
/// Every cmd.exe prompt carries the working directory and most PowerShell ones do too, so the
/// table gains an entry per directory visited; a prompt carrying a clock or a git branch gains one
/// per command. Unbounded that is a table which grows for the life of the process — and it is not
/// only memory, because `prompt_columns` scans all of it once per history line. The oldest go
/// first: an evicted signature costs a block in old scrollback its exact bounds, which is the
/// paragraph fallback, not its copy button.
const MAX_PROMPTS: usize = 64;
// Hover work runs under the terminal lock. Hide controls when exact bounds cost an
// unbounded history walk; copying a silently truncated command would be misleading.
const MAX_SCAN_DISTANCE: i32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub start: Point,
    pub end: Point,
}

#[derive(Clone, Copy)]
struct CacheEntry {
    cursor: Point,
    history: usize,
    columns: usize,
    line: i32,
    col: Option<usize>,
    block: Block,
}

#[derive(Default)]
pub struct Blocks {
    prompts: Vec<Vec<char>>,
    pub pending_prompt: bool,
    cached: std::cell::RefCell<Option<CacheEntry>>,
}

impl Blocks {
    pub fn new() -> Self { Self { pending_prompt: true, ..Self::default() } }

    pub fn invalidate(&self) { *self.cached.borrow_mut() = None; }

    pub fn observe_prompt(&mut self, term: &Term<EventProxy>, integrated: bool) {
        if term.mode().contains(TermMode::ALT_SCREEN) || (integrated && !self.pending_prompt && !self.prompts.is_empty()) {
            return;
        }
        let cursor = term.grid().cursor.point;
        let cols = cursor.column.0.min(term.columns());
        if cols == 0 { return; }
        let row = &term.grid()[cursor.line];
        // A conventional prompt terminator excludes input already echoed during a
        // delayed repaint. Custom integrated prompts use the shell's input-start cursor.
        let marker = (0..cols).find(|&col| row[Column(col)].c == '>')
            .or_else(|| (0..cols).find(|&col| matches!(row[Column(col)].c, '$' | '#')));
        let end = if let Some(col) = marker {
            let mut end = col + 1;
            while end < cols && row[Column(end)].c == ' ' { end += 1; }
            end
        } else if integrated && self.pending_prompt { cols } else { return };
        let signature: Vec<char> = (0..end).map(|col| row[Column(col)].c).collect();
        if !integrated && !self.pending_prompt && end < cols && !self.prompts.contains(&signature) { return; }
        if !self.prompts.contains(&signature) {
            self.prompts.push(signature);
            if self.prompts.len() > MAX_PROMPTS { self.prompts.remove(0); }
            self.invalidate();
        }
        self.pending_prompt = false;
    }

    fn prompt_columns(&self, term: &Term<EventProxy>, line: i32) -> Option<usize> {
        let row = &term.grid()[Line(line)];
        self.prompts.iter().filter(|signature| signature.len() <= term.columns())
            .filter(|signature| signature.iter().enumerate().all(|(col, c)| row[Column(col)].c == *c))
            .map(Vec::len).max()
    }

    fn wrapped(term: &Term<EventProxy>, line: i32) -> bool {
        term.grid()[Line(line)][Column(term.columns() - 1)].flags.contains(Flags::WRAPLINE)
    }

    fn blank(term: &Term<EventProxy>, line: i32) -> bool {
        (0..term.columns()).all(|col| term.grid()[Line(line)][Column(col)].c == ' ')
    }

    fn logical_line_text(term: &Term<EventProxy>, start: i32, end: i32) -> String {
        let cols = term.columns();
        let mut out = String::new();
        for row_idx in start..=end {
            let row = &term.grid()[Line(row_idx)];
            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                out.push(cell.c);
            }
        }
        let trimmed_len = out.trim_end_matches(' ').len();
        out.truncate(trimmed_len);
        out
    }

    fn parse_fence(text: &str) -> Option<(usize, usize, &str)> {
        let indent = text.bytes().take_while(|&b| b == b' ').count();
        let rest = &text[indent..];
        let ticks = rest.bytes().take_while(|&b| b == b'`').count();
        if ticks < 3 {
            return None;
        }
        let info = rest[ticks..].trim();
        Some((indent, ticks, info))
    }

    fn fenced_code_at(
        &self,
        term: &Term<EventProxy>,
        scan_start: i32,
        scan_end: i32,
        line: i32,
    ) -> Option<Block> {
        let cols = term.columns();
        let mut open: Option<(i32, i32, usize, usize)> = None;
        let mut row = scan_start;
        while row <= scan_end {
            if self.prompt_columns(term, row).is_some() {
                open = None;
                row += 1;
                continue;
            }
            let log_start = row;
            while row < scan_end && Self::wrapped(term, row) {
                row += 1;
            }
            let log_end = row;
            let text = Self::logical_line_text(term, log_start, log_end);
            if let Some((open_start, open_end, open_ticks, open_indent)) = open {
                if let Some((_, ticks, info)) = Self::parse_fence(&text) {
                    if ticks >= open_ticks && info.is_empty() {
                        if line >= open_start && line <= log_end {
                            let content_start = open_end + 1;
                            let content_end = log_start - 1;
                            if content_start <= content_end
                                && (content_start..=content_end).any(|r| !Self::blank(term, r))
                            {
                                return Some(Block {
                                    kind: Kind::CodeBlock {
                                        content_start: Line(content_start),
                                        content_end: Line(content_end),
                                        indent: open_indent,
                                    },
                                    start: Point::new(Line(open_start), Column(0)),
                                    end: Point::new(Line(log_end), Column(cols - 1)),
                                });
                            }
                        }
                        open = None;
                    }
                }
            } else if let Some((indent, ticks, info)) = Self::parse_fence(&text) {
                if !info.contains('`') {
                    open = Some((log_start, log_end, ticks, indent));
                }
            }
            row += 1;
        }
        None
    }

    fn inline_code_at(
        term: &Term<EventProxy>,
        scan_start: i32,
        scan_end: i32,
        point: Point,
    ) -> Option<Block> {
        let line = point.line.0;
        let mut log_start = line;
        while log_start > scan_start && Self::wrapped(term, log_start - 1) {
            log_start -= 1;
        }
        let mut log_end = line;
        while log_end < scan_end && Self::wrapped(term, log_end) {
            log_end += 1;
        }
        let cols = term.columns();
        let mut cells: Vec<(char, Point)> = Vec::new();
        for row_idx in log_start..=log_end {
            let row = &term.grid()[Line(row_idx)];
            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                cells.push((cell.c, Point::new(Line(row_idx), Column(col))));
            }
        }
        while cells.last().is_some_and(|(c, _)| *c == ' ') {
            cells.pop();
        }
        let mut i = 0;
        while i < cells.len() {
            if cells[i].0 != '`' {
                i += 1;
                continue;
            }
            let open_start = i;
            while i < cells.len() && cells[i].0 == '`' {
                i += 1;
            }
            let tick_len = i - open_start;
            let mut j = i;
            let mut matched = None;
            while j < cells.len() {
                if cells[j].0 == '`' {
                    let close_start = j;
                    while j < cells.len() && cells[j].0 == '`' {
                        j += 1;
                    }
                    if j - close_start == tick_len {
                        matched = Some((close_start, j - 1));
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            if let Some((close_start, close_end)) = matched {
                if close_start > i && cells[i..close_start].iter().any(|(c, _)| *c != ' ') {
                    let visual_start = cells[open_start].1;
                    let visual_end = cells[close_end].1;
                    if point >= visual_start && point <= visual_end {
                        return Some(Block {
                            kind: Kind::InlineCode {
                                content_start: cells[i].1,
                                content_end: cells[close_start - 1].1,
                            },
                            start: visual_start,
                            end: visual_end,
                        });
                    }
                }
                i = close_end + 1;
            }
        }
        None
    }

    #[cfg(test)]
    pub fn at(&self, term: &Term<EventProxy>, line: i32) -> Option<Block> {
        self.at_cell(term, line, None)
    }

    pub fn at_point(&self, term: &Term<EventProxy>, point: Point) -> Option<Block> {
        self.at_cell(term, point.line.0, Some(point.column.0))
    }

    fn at_cell(&self, term: &Term<EventProxy>, line: i32, col: Option<usize>) -> Option<Block> {
        if term.mode().intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE) || term.columns() == 0 { return None; }
        let first = -(term.history_size() as i32);
        let cursor = term.grid().cursor.point;
        let last = if cursor.column.0 == 0 { cursor.line.0 - 1 } else { cursor.line.0 };
        if line < first || line > last { return None; }
        if let Some(entry) = *self.cached.borrow() {
            if entry.cursor == cursor
                && entry.history == term.history_size()
                && entry.columns == term.columns()
                && entry.line == line
                && entry.col == col
            {
                return Some(entry.block);
            }
        }
        let cache = |block: Block| {
            *self.cached.borrow_mut() = Some(CacheEntry {
                cursor,
                history: term.history_size(),
                columns: term.columns(),
                line,
                col,
                block,
            });
            Some(block)
        };
        let lower = first.max(line.saturating_sub(MAX_SCAN_DISTANCE));
        let upper = last.min(line.saturating_add(MAX_SCAN_DISTANCE));
        let prompt = (lower..=line).rev().find_map(|row| self.prompt_columns(term, row).map(|cols| (row, cols)));
        if let Some((start, prompt_cols)) = prompt {
            let mut input_end = start;
            while input_end < upper && Self::wrapped(term, input_end) { input_end += 1; }
            if input_end < last && Self::wrapped(term, input_end) { return None; }
            if line <= input_end {
                let input_start = if prompt_cols == term.columns() {
                    Point::new(Line(start + 1), Column(0))
                } else { Point::new(Line(start), Column(prompt_cols)) };
                if input_start.line.0 > input_end { return None; }
                return cache(Block { kind: Kind::Input, start: input_start,
                    end: Point::new(Line(input_end), Column(term.columns() - 1)) });
            }
            let next_prompt = ((input_end + 1)..=upper).find(|&row| self.prompt_columns(term, row).is_some());
            if next_prompt.is_none() && upper < last { return None; }
            let end = next_prompt.map(|row| row - 1).unwrap_or(last);
            if line <= end {
                let out_start = input_end + 1;
                if let Some(code) = self.fenced_code_at(term, out_start, end, line) {
                    return cache(code);
                }
                if let Some(col) = col {
                    let point = Point::new(Line(line), Column(col.min(term.columns() - 1)));
                    if let Some(inline) = Self::inline_code_at(term, out_start, end, point) {
                        return cache(inline);
                    }
                }
                return cache(Block { kind: Kind::Output,
                    start: Point::new(Line(out_start), Column(0)),
                    end: Point::new(Line(end), Column(term.columns() - 1)) });
            }
            return None;
        }
        // Unintegrated output: check fenced code blocks first so blank lines inside a fenced
        // block do not split it into separate paragraphs.
        if let Some(code) = self.fenced_code_at(term, lower, upper, line) {
            return cache(code);
        }
        // Startup messages and unintegrated output are still copyable as paragraphs.
        if Self::blank(term, line) { return None; }
        let mut start = line;
        let mut end = line;
        while start > lower && !Self::blank(term, start - 1) { start -= 1; }
        while end < upper && !Self::blank(term, end + 1) && self.prompt_columns(term, end + 1).is_none() { end += 1; }
        if (start > first && !Self::blank(term, start - 1))
            || (end < last && !Self::blank(term, end + 1) && self.prompt_columns(term, end + 1).is_none()) { return None; }
        if let Some(col) = col {
            let point = Point::new(Line(line), Column(col.min(term.columns() - 1)));
            if let Some(inline) = Self::inline_code_at(term, start, end, point) {
                return cache(inline);
            }
        }
        cache(Block { kind: Kind::Output, start: Point::new(Line(start), Column(0)),
            end: Point::new(Line(end), Column(term.columns() - 1)) })
    }

    pub fn text(term: &Term<EventProxy>, block: Block) -> String {
        match block.kind {
            Kind::Input | Kind::Output => {
                term.bounds_to_string(block.start, block.end)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned()
            }
            Kind::CodeBlock { content_start, content_end, indent } => {
                let cols = term.columns();
                if cols == 0 {
                    return String::new();
                }
                let raw = term
                    .bounds_to_string(
                        Point::new(content_start, Column(0)),
                        Point::new(content_end, Column(cols - 1)),
                    )
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                if indent > 0
                    && raw
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .all(|l| l.bytes().take(indent).all(|b| b == b' ') && l.len() >= indent)
                {
                    raw.lines()
                        .map(|l| if l.len() >= indent { &l[indent..] } else { "" })
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    raw
                }
            }
            Kind::InlineCode { content_start, content_end } => {
                let raw = term
                    .bounds_to_string(content_start, content_end)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                // CommonMark rule: strip one leading and one trailing space if both are present
                // and the span is not all spaces (e.g. `` `foo` `` -> `foo`).
                if raw.len() >= 2
                    && raw.starts_with(' ')
                    && raw.ends_with(' ')
                    && raw.bytes().any(|b| b != b' ')
                {
                    raw[1..raw.len() - 1].to_owned()
                } else {
                    raw
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{testing::headless_term, GridSize};
    use alacritty_terminal::vte::ansi::Processor;

    #[test]
    fn oversized_hover_ranges_are_hidden_instead_of_scanning_or_copying_partial_output() {
        let mut term = headless_term(GridSize::new(20, 3));
        let blocks = Blocks::new();
        feed(&mut term, &"data\r\n".repeat(1200));
        assert!(blocks.at(&term, -600).is_none());
        feed(&mut term, "\r\nshort\r\n\r\n");
        let block = blocks.at(&term, 0).unwrap();
        assert_eq!(Blocks::text(&term, block), "short");
    }

    fn feed(term: &mut Term<EventProxy>, bytes: &str) {
        let mut parser: Processor = Processor::new();
        parser.advance(term, bytes.as_bytes());
    }

    #[test]
    fn commands_and_outputs_copy_separately_without_the_next_prompt() {
        let mut term = headless_term(GridSize::new(40, 12));
        let mut blocks = Blocks::new();
        feed(&mut term, "C:\\work>");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "dir\r\nalpha\r\n\r\nbeta\r\nC:\\work>echo ok\r\nok\r\nC:\\work>");
        let input = blocks.at(&term, 0).unwrap();
        assert_eq!(input.kind, Kind::Input);
        assert_eq!(Blocks::text(&term, input), "dir");
        let output = blocks.at(&term, 2).unwrap();
        assert_eq!(output.kind, Kind::Output);
        assert_eq!(Blocks::text(&term, output), "alpha\n\nbeta");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 4).unwrap()), "echo ok");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 5).unwrap()), "ok");
        assert!(blocks.at(&term, 8).is_none());
    }

    #[test]
    fn wrapped_commands_and_output_keep_logical_lines() {
        let mut term = headless_term(GridSize::new(12, 12));
        let mut blocks = Blocks::new();
        feed(&mut term, "$ ");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "echo abcdefghijklmnop\r\nabcdefghijklmnopqrst\r\n$ ");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 1).unwrap()), "echo abcdefghijklmnop");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 3).unwrap()), "abcdefghijklmnopqrst");
    }

    #[test]
    fn retained_history_is_resolved_after_scrolling() {
        let mut term = headless_term(GridSize::new(20, 3));
        let mut blocks = Blocks::new();
        feed(&mut term, "$ ");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "dir\r\na\r\nb\r\nc\r\n$ ");
        let block = blocks.at(&term, -1).unwrap();
        assert_eq!(Blocks::text(&term, block), "a\nb\nc");
        term.scroll_display(alacritty_terminal::grid::Scroll::Top);
        assert_eq!(Blocks::text(&term, blocks.at(&term, -1).unwrap()), "a\nb\nc");
    }

    #[test]
    fn evicted_commands_cannot_leave_stale_ranges() {
        let mut term = headless_term(GridSize::new(20, 3));
        term.set_options(alacritty_terminal::term::Config { scrolling_history: 2, ..Default::default() });
        let mut blocks = Blocks::new();
        feed(&mut term, "$ ");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "dir\r\na\r\nb\r\nc\r\nd\r\ne\r\nf\r\n$ ");
        assert!(blocks.at(&term, -3).is_none());
        assert_eq!(Blocks::text(&term, blocks.at(&term, -2).unwrap()), "c\nd\ne\nf");
    }

    #[test]
    fn unicode_and_combining_characters_are_copied_from_original_cells() {
        let mut term = headless_term(GridSize::new(40, 8));
        let mut blocks = Blocks::new();
        feed(&mut term, "PS C:\\世界> ");
        blocks.observe_prompt(&term, true);
        feed(&mut term, "dir\r\ncafe\u{301} 世界\r\nPS C:\\世界> ");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 0).unwrap()), "dir");
        assert_eq!(Blocks::text(&term, blocks.at(&term, 1).unwrap()), "cafe\u{301} 世界");
    }

    #[test]
    fn unintegrated_folder_changes_and_input_redirection_keep_the_prompt_separate() {
        let mut term = headless_term(GridSize::new(40, 8));
        let mut blocks = Blocks::new();
        feed(&mut term, "C:\\old>");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "cd ..\r\nC:\\new>");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "dir > listing.txt");
        blocks.observe_prompt(&term, false);
        assert_eq!(Blocks::text(&term, blocks.at(&term, 1).unwrap()), "dir > listing.txt");
    }

    #[test]
    fn the_prompt_table_does_not_grow_without_bound() {
        // A prompt that carries the working directory produces a new signature per directory, and
        // one carrying a clock produces one per command. Left unbounded this is both a leak and a
        // table `prompt_columns` rescans for every line of a million-line scrollback.
        let mut term = headless_term(GridSize::new(40, 8));
        let mut blocks = Blocks::new();
        for i in 0..MAX_PROMPTS * 3 {
            feed(&mut term, &format!(r"C:\dir{i}>"));
            blocks.pending_prompt = true;
            blocks.observe_prompt(&term, false);
            feed(&mut term, "cd ..\r\n");
        }
        assert!(blocks.prompts.len() <= MAX_PROMPTS, "{} signatures kept", blocks.prompts.len());
        // The newest is what a live prompt is matched against, so it must be the one that stayed.
        assert!(blocks.prompts.iter().any(|p| p.iter().collect::<String>()
            .contains(&format!("dir{}>", MAX_PROMPTS * 3 - 1))));
    }

    #[test]
    fn alternate_screen_and_mouse_reporting_do_not_get_copy_controls() {
        let mut term = headless_term(GridSize::new(20, 3));
        feed(&mut term, "output\r\n\x1b[?1049h");
        assert!(Blocks::new().at(&term, 0).is_none());
        feed(&mut term, "\x1b[?1049l\x1b[?1000h");
        assert!(Blocks::new().at(&term, 0).is_none());
    }

    #[test]
    fn fenced_backtick_code_block_copies_inner_code_without_fences() {
        let mut term = headless_term(GridSize::new(40, 12));
        let mut blocks = Blocks::new();
        feed(&mut term, "$ ");
        blocks.observe_prompt(&term, false);
        feed(
            &mut term,
            "explain\r\nHere is an example:\r\n```rust\r\nfn main() {\r\n    println!(\"hi\");\r\n}\r\n```\r\nDone.\r\n$ ",
        );
        // Line 1 is prose before the fence -> normal Output block.
        assert_eq!(blocks.at(&term, 1).unwrap().kind, Kind::Output);
        // Lines 2..=6 are the fenced code block (opening fence, 3 code lines, closing fence).
        for row in 2..=6 {
            let block = blocks.at(&term, row).unwrap();
            assert!(matches!(block.kind, Kind::CodeBlock { .. }), "row {row} should be CodeBlock");
            assert_eq!(block.start.line.0, 2);
            assert_eq!(block.end.line.0, 6);
            assert_eq!(Blocks::text(&term, block), "fn main() {\n    println!(\"hi\");\n}");
        }
        // Line 7 is prose after the fence -> normal Output block.
        assert_eq!(blocks.at(&term, 7).unwrap().kind, Kind::Output);
    }

    #[test]
    fn indented_fenced_code_block_strips_shared_fence_indent_and_preserves_blank_lines() {
        let mut term = headless_term(GridSize::new(40, 12));
        let blocks = Blocks::new();
        feed(
            &mut term,
            "  ```py\r\n  x = 1\r\n\r\n  y = 2\r\n  ```\r\n",
        );
        let block = blocks.at(&term, 2).unwrap();
        assert!(matches!(block.kind, Kind::CodeBlock { .. }));
        assert_eq!(Blocks::text(&term, block), "x = 1\n\ny = 2");
    }

    #[test]
    fn four_backtick_fence_wraps_inner_triple_backticks() {
        let mut term = headless_term(GridSize::new(40, 10));
        let blocks = Blocks::new();
        feed(
            &mut term,
            "````md\r\n```sh\r\necho hi\r\n```\r\n````\r\n",
        );
        let block = blocks.at(&term, 2).unwrap();
        assert!(matches!(block.kind, Kind::CodeBlock { .. }));
        assert_eq!(Blocks::text(&term, block), "```sh\necho hi\n```");
    }

    #[test]
    fn unclosed_fence_falls_back_to_normal_output() {
        let mut term = headless_term(GridSize::new(40, 8));
        let blocks = Blocks::new();
        feed(&mut term, "```rust\r\nlet x = 1;\r\n");
        let block = blocks.at(&term, 1).unwrap();
        assert_eq!(block.kind, Kind::Output);
    }

    #[test]
    fn inline_backtick_code_span_copies_without_backticks_and_respects_columns() {
        let mut term = headless_term(GridSize::new(60, 6));
        let mut blocks = Blocks::new();
        feed(&mut term, "$ ");
        blocks.observe_prompt(&term, false);
        feed(&mut term, "help\r\nRun `cargo test` or `` echo `hi` `` now\r\n$ ");
        // Hovering "Run" (col 1) -> normal Output block.
        assert_eq!(
            blocks.at_point(&term, Point::new(Line(1), Column(1))).unwrap().kind,
            Kind::Output
        );
        // Hovering inside `cargo test` (cols 4..=15) -> InlineCode.
        let first = blocks.at_point(&term, Point::new(Line(1), Column(8))).unwrap();
        assert!(matches!(first.kind, Kind::InlineCode { .. }));
        assert_eq!(Blocks::text(&term, first), "cargo test");
        // Hovering "or" (col 17) -> normal Output block.
        assert_eq!(
            blocks.at_point(&term, Point::new(Line(1), Column(17))).unwrap().kind,
            Kind::Output
        );
        // Hovering inside `` echo `hi` `` (cols 20..=34) -> InlineCode with CommonMark space trim.
        let second = blocks.at_point(&term, Point::new(Line(1), Column(25))).unwrap();
        assert!(matches!(second.kind, Kind::InlineCode { .. }));
        assert_eq!(Blocks::text(&term, second), "echo `hi`");
    }
}
