//! Finding the user's own turns in an agent's transcript. Claude Code draws no
//! OSC 133 marks: a turn is a row that opens with its prompt glyph on a filled
//! background, which is what tells it from the empty input box at the bottom
//! and from a quoted `> ` line in an answer.

/// One grid row, oldest first: `line` is alacritty's line number.
pub(super) struct Row {
    pub line: i32,
    pub text: String,
    pub highlighted: bool,
    pub wraps: bool,
}

const MARKERS: [&str; 2] = ["❯ ", "> "];

fn after_marker(text: &str) -> Option<&str> {
    let body = text.strip_prefix("  ").or_else(|| text.strip_prefix(' ')).unwrap_or(text);
    MARKERS.iter().find_map(|m| body.strip_prefix(m))
}

/// Whether a row is the start of something the user said to the agent.
pub(super) fn is_user_turn(text: &str, highlighted: bool) -> bool {
    highlighted && after_marker(text).is_some_and(|rest| !rest.trim().is_empty())
}

/// The turn to land on from `anchor` (the line now at the jump row): the
/// nearest one strictly above or below it.
pub(super) fn pick_turn(turns: &[i32], anchor: i32, up: bool) -> Option<i32> {
    match up {
        true => turns.iter().copied().filter(|&l| l < anchor).max(),
        false => turns.iter().copied().filter(|&l| l > anchor).min(),
    }
}

fn is_rule(text: &str) -> bool {
    let t = text.trim();
    t.chars().count() >= 8 && t.chars().all(|c| matches!(c, '─' | '━' | '-'))
}

/// The agent's last reply as plain text: the rows after the last user turn,
/// minus the turn's own wrapped tail, cut before the input box frame.
pub(super) fn last_reply(rows: &[Row]) -> Option<String> {
    let turn = rows.iter().rposition(|r| is_user_turn(&r.text, r.highlighted))?;
    let mut body = &rows[turn + 1..];
    while body.first().is_some_and(|r| r.highlighted) {
        body = &body[1..];
    }
    // The input box is a rule, the prompt glyph, a rule: cut at its top edge.
    if let Some(cut) = body.windows(2).rposition(|w| {
        is_rule(&w[0].text) && (after_marker(&w[1].text).is_some() || w[1].text.trim() == "❯")
    }) {
        body = &body[..cut];
    }
    let mut out = String::new();
    for r in body {
        out.push_str(r.text.trim_end());
        if !r.wraps {
            out.push('\n');
        }
    }
    let out = out.trim_matches('\n').to_string();
    (!out.trim().is_empty()).then_some(out)
}

/// Where the "to the end" button stands: the history size when the reader
/// left the bottom (kept while they stay away), and whether anything has
/// arrived below since.
/// shortcut: once history hits the scrollback cap it stops growing, so new
/// output past that point goes unflagged; track a line counter if it matters.
pub(super) fn follow_state(offset: usize, history: usize, left_at: Option<usize>) -> (Option<usize>, bool) {
    if offset == 0 {
        return (None, false);
    }
    let mark = left_at.unwrap_or(history);
    (Some(mark), history > mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(line: i32, text: &str, highlighted: bool) -> Row {
        Row { line, text: text.into(), highlighted, wraps: false }
    }

    #[test]
    fn a_turn_is_a_prompt_glyph_on_a_filled_row() {
        assert!(is_user_turn("❯ да 1 2 3", true));
        assert!(is_user_turn("> fix the build", true));
        assert!(is_user_turn("  ❯ indented", true));
        assert!(!is_user_turn("❯ да 1 2 3", false), "the input box has no fill");
        assert!(!is_user_turn("> a quote in an answer", false));
        assert!(!is_user_turn("❯ ", true), "an empty prompt says nothing");
        assert!(!is_user_turn("● Editing 3 files", true));
        assert!(!is_user_turn("❯", true));
        assert!(!is_user_turn("x > y", true));
    }

    #[test]
    fn picks_the_nearest_turn_in_the_asked_direction() {
        let turns = [-120, -40, -3, 10];
        assert_eq!(pick_turn(&turns, 1, true), Some(-3));
        assert_eq!(pick_turn(&turns, -3, true), Some(-40));
        assert_eq!(pick_turn(&turns, -120, true), None);
        assert_eq!(pick_turn(&turns, -40, false), Some(-3));
        assert_eq!(pick_turn(&turns, 10, false), None);
        assert_eq!(pick_turn(&[], 0, true), None);
    }

    #[test]
    fn the_last_reply_drops_the_turn_and_the_input_box() {
        let rule = "─".repeat(40);
        let rows = vec![
            row(0, "❯ first", true),
            row(1, "old answer", false),
            row(2, "❯ да 1 2 3", true),
            row(3, "  and its wrapped tail", true),
            row(4, "", false),
            row(5, "● Editing 3 files", false),
            row(6, "  ⎿ done", false),
            row(7, "", false),
            row(8, &rule, false),
            row(9, "❯ ", false),
            row(10, &rule, false),
            row(11, "  ⏵⏵ auto mode on", false),
        ];
        assert_eq!(last_reply(&rows).as_deref(), Some("● Editing 3 files\n  ⎿ done"));
        assert_eq!(last_reply(&rows[8..]), None, "no turn, no reply");
    }

    #[test]
    fn wrapped_rows_join_into_one_line() {
        let mut rows = vec![row(0, "❯ q", true), row(1, "long", false), row(2, "line", false)];
        rows[1].wraps = true;
        assert_eq!(last_reply(&rows).as_deref(), Some("longline"));
    }

    #[test]
    fn the_button_remembers_where_the_reader_left() {
        assert_eq!(follow_state(0, 500, Some(400)), (None, false));
        assert_eq!(follow_state(10, 500, None), (Some(500), false));
        assert_eq!(follow_state(12, 502, Some(500)), (Some(500), true));
    }
}
