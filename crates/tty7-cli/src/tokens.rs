//! `nvkv tokens`: what every task of a Claude session cost, from the session's
//! own transcript. Nothing is sent anywhere.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use serde_json::{Value, json};

#[derive(Default)]
struct Tool {
    calls: u64,
    chars: usize,
    images: usize,
}

#[derive(Default)]
struct Task {
    text: String,
    /// Replies of the model: each one reads the whole conversation again.
    rounds: u64,
    /// Calls a script made by itself; no round is paid for them.
    inner: u64,
    fresh: u64,
    cached: u64,
    out: u64,
    tools: BTreeMap<String, Tool>,
}

fn transcript(session: Option<String>) -> Result<PathBuf> {
    let session = session
        .or_else(|| std::env::var("CLAUDE_CODE_SESSION_ID").ok())
        .context("no Claude session here: nvkv tokens [N] --session ID")?;
    let projects = PathBuf::from(std::env::var("HOME")?).join(".claude/projects");
    std::fs::read_dir(projects)?
        .flatten()
        .map(|dir| dir.path().join(format!("{session}.jsonl")))
        .find(|path| path.is_file())
        .with_context(|| format!("no transcript of {session}"))
}

fn tally(lines: impl Iterator<Item = String>) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    let mut seen = HashSet::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut inner = HashSet::new();
    for line in lines {
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if entry["isSidechain"] == true {
            continue;
        }
        let message = &entry["message"];
        if entry["type"] == "user" && entry["origin"]["kind"] == "human" {
            let text = match &message["content"] {
                Value::String(text) => text.clone(),
                parts => parts
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            tasks.push(Task {
                text: text.split_whitespace().collect::<Vec<_>>().join(" "),
                ..Task::default()
            });
            continue;
        }
        let Some(task) = tasks.last_mut() else {
            continue;
        };
        let parts = message["content"].as_array().into_iter().flatten();
        if entry["type"] == "assistant" {
            let usage = |key: &str| message["usage"][key].as_u64().unwrap_or(0);
            // A script's own calls are written down as replies that cost nothing.
            let by_script = usage("output_tokens") == 0;
            let id = message["id"].as_str().unwrap_or_default();
            // One reply takes several lines, each with the same usage.
            if !by_script && seen.insert(id.to_string()) {
                task.rounds += 1;
                task.fresh += usage("input_tokens") + usage("cache_creation_input_tokens");
                task.cached += usage("cache_read_input_tokens");
                task.out += usage("output_tokens");
            }
            for part in parts.filter(|p| p["type"] == "tool_use") {
                let id = part["id"].as_str().unwrap_or_default().to_string();
                if by_script {
                    task.inner += 1;
                    inner.insert(id);
                } else {
                    let name = part["name"].as_str().unwrap_or("?").to_string();
                    task.tools.entry(name.clone()).or_default().calls += 1;
                    names.insert(id, name);
                }
            }
        } else if entry["type"] == "user" {
            for part in parts.filter(|p| p["type"] == "tool_result") {
                let id = part["tool_use_id"].as_str().unwrap_or_default();
                if inner.contains(id) {
                    continue;
                }
                let Some(name) = names.get(id) else { continue };
                let tool = task.tools.entry(name.clone()).or_default();
                match &part["content"] {
                    Value::String(text) => tool.chars += text.chars().count(),
                    parts => {
                        for part in parts.as_array().into_iter().flatten() {
                            match part["text"].as_str() {
                                Some(text) => tool.chars += text.chars().count(),
                                None => tool.images += usize::from(part["type"] == "image"),
                            }
                        }
                    }
                }
            }
        }
    }
    tasks
}

fn short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

pub fn tokens(last: usize, session: Option<String>) -> Result<(String, Value)> {
    use std::io::BufRead as _;
    let file = std::fs::File::open(transcript(session)?)?;
    let lines = std::io::BufReader::new(file).lines().map_while(Result::ok);
    let tasks = tally(lines);
    let tasks = &tasks[tasks.len().saturating_sub(last)..];
    let mut human = Vec::new();
    for t in tasks {
        let tools = t.tools.iter().map(|(name, tool)| {
            let images = match tool.images {
                0 => String::new(),
                n => format!(" + {n} карт."),
            };
            format!(
                "{name} {}× {} симв.{images}",
                tool.calls,
                short(tool.chars as u64)
            )
        });
        human.push(format!(
            "{}\n  заходов {}, внутри скриптов {}; новое {}, кэш {}, ответ {}\n  {}",
            t.text.chars().take(60).collect::<String>(),
            t.rounds,
            t.inner,
            short(t.fresh),
            short(t.cached),
            short(t.out),
            tools.collect::<Vec<_>>().join("; "),
        ));
    }
    let json = tasks
        .iter()
        .map(|t| {
            let tools: serde_json::Map<String, Value> = t
                .tools
                .iter()
                .map(|(name, tool)| {
                    (
                        name.clone(),
                        json!({ "calls": tool.calls, "chars": tool.chars, "images": tool.images }),
                    )
                })
                .collect();
            json!({ "task": t.text.chars().take(60).collect::<String>(), "rounds": t.rounds,
                "inner": t.inner, "new": t.fresh, "cached": t.cached, "out": t.out, "tools": tools })
        })
        .collect();
    Ok((human.join("\n"), json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_counts_once_and_a_script_costs_no_round() {
        let usage = json!({ "input_tokens": 1, "cache_creation_input_tokens": 10,
            "cache_read_input_tokens": 100, "output_tokens": 5 });
        let reply = |part: Value| {
            json!({ "type": "assistant",
            "message": { "id": "m", "usage": usage, "content": [part] } })
        };
        let result = |id: &str, content: Value| {
            json!({ "type": "user",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] } })
        };
        let lines = [
            reply(json!({ "type": "text" })), // before the first task
            json!({ "type": "user", "origin": { "kind": "human" }, "message": { "content": "a  b" } }),
            reply(json!({ "type": "tool_use", "name": "REPL", "id": "1" })),
            json!({ "type": "assistant", "message": { "id": "s", "usage": { "output_tokens": 0 },
                "content": [{ "type": "tool_use", "name": "Bash", "id": "2" }] } }),
            result("2", json!("not read by the model")),
            result(
                "1",
                json!([{ "type": "text", "text": "четыре" }, { "type": "image" }]),
            ),
            reply(json!({ "type": "text" })),
        ];
        let mut tasks = tally(lines.iter().map(Value::to_string));
        // The first reply is of no task, so its second line is counted here once.
        let task = tasks.pop().unwrap();
        assert!(tasks.is_empty());
        assert_eq!((task.text.as_str(), task.rounds, task.inner), ("a b", 1, 1));
        assert_eq!((task.fresh, task.cached, task.out), (11, 100, 5));
        let repl = &task.tools["REPL"];
        assert_eq!((repl.calls, repl.chars, repl.images), (1, 6, 1));
        assert_eq!(task.tools.len(), 1);
    }
}
