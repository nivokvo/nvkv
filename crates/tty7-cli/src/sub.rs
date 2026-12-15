//! `nvkv sub FILE`: what a subagent says, as it says it, from its transcript.

use std::io::{BufRead as _, BufReader, Write as _};

use anyhow::{Context as _, Result};
use serde_json::Value;

/// How long a finished turn has to stay the last word before the pane says
/// so: the blocks of one answer are written as lines of their own.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

pub fn follow(path: &std::path::Path) -> Result<()> {
    let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
    let mut lines = BufReader::new(file);
    let mut line = Vec::new();
    // Whether the last word ended the subagent's turn, since when, and whether
    // the pane already says so: the app closes a spent tail nobody opened.
    let (mut ended, mut since, mut said_so) = (false, std::time::Instant::now(), false);
    loop {
        // A line still being written comes in parts.
        if lines.read_until(b'\n', &mut line)? == 0 || line.last() != Some(&b'\n') {
            if ended && !said_so && since.elapsed() >= SETTLE {
                said_so = true;
                let title = tty7_core::core::config::SUB_DONE_TITLE;
                if write!(std::io::stdout(), "— {title} —\n\x1b]2;{title}\x07")
                    .and_then(|()| std::io::stdout().flush())
                    .is_err()
                {
                    return Ok(());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            continue;
        }
        if let Ok(entry) = serde_json::from_slice::<Value>(&line) {
            if let Some(now) = turn_ended(&entry) {
                if said_so && !now {
                    // Sent on with another message: it is working again.
                    let _ = write!(std::io::stdout(), "\x1b]2;субагент\x07");
                    said_so = false;
                }
                (ended, since) = (now, std::time::Instant::now());
            }
            if let Some(said) = told(&entry)
                && writeln!(std::io::stdout(), "{said}\n").is_err()
            {
                return Ok(());
            }
        }
        line.clear();
    }
}

/// Whether this entry leaves the subagent done: an answer with nothing left
/// to run. `None` for entries that say nothing about it.
fn turn_ended(entry: &Value) -> Option<bool> {
    match entry["type"].as_str()? {
        "user" => Some(false),
        "assistant" => {
            let message = &entry["message"];
            let runs_a_tool = message["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|p| p["type"] == "tool_use"));
            Some(message["stop_reason"] == "end_turn" && !runs_a_tool)
        }
        _ => None,
    }
}

fn told(entry: &Value) -> Option<String> {
    // A transcript quotes pages: their escapes must not reach the terminal.
    let clean = |s: &str, most: usize| -> String {
        s.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .take(most)
            .collect()
    };
    let who = entry["type"].as_str().filter(|t| matches!(*t, "user" | "assistant"))?;
    let content = &entry["message"]["content"];
    if let Some(text) = content.as_str() {
        return Some(format!("> {}", clean(text, 1500)));
    }
    let parts: Vec<String> = content
        .as_array()?
        .iter()
        .filter_map(|p| match p["type"].as_str()? {
            "text" if who == "assistant" => Some(clean(p["text"].as_str()?, 6000)),
            "tool_use" => {
                let input = &p["input"];
                let what = ["command", "description", "file_path", "code"]
                    .iter()
                    .find_map(|k| input[k].as_str())
                    .map_or_else(|| input.to_string(), str::to_string);
                Some(format!("● {} {}", clean(p["name"].as_str()?, 60), clean(&what, 300)))
            }
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_cannot_drive_the_terminal() {
        let entry = serde_json::json!({ "type": "assistant", "message": { "content": [
            { "type": "text", "text": "a\u{1b}[2Jb" },
            { "type": "tool_use", "name": "Bash", "input": { "command": "ls" } } ] } });
        assert_eq!(super::told(&entry).unwrap(), "a[2Jb\n● Bash ls");
        assert!(super::told(&serde_json::json!({ "type": "attachment" })).is_none());
    }

    #[test]
    fn only_a_last_answer_with_nothing_to_run_ends_the_turn() {
        use serde_json::json;
        let said = |stop: &str, part: &str| {
            json!({ "type": "assistant", "message": { "stop_reason": stop,
                "content": [{ "type": part, "text": "x", "name": "Bash", "input": {} }] } })
        };
        assert_eq!(super::turn_ended(&said("end_turn", "text")), Some(true));
        assert_eq!(super::turn_ended(&said("tool_use", "tool_use")), Some(false));
        assert_eq!(super::turn_ended(&said("end_turn", "tool_use")), Some(false));
        assert_eq!(super::turn_ended(&json!({ "type": "user", "message": {} })), Some(false));
        assert_eq!(super::turn_ended(&json!({ "type": "api-request" })), None);
    }
}
