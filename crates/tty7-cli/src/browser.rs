//! `nvkv browser`: WebKit tabs of the agent's own, in a small process that
//! comes with the app and outlives its windows. Pages get real input events;
//! the user's focus and pointer stay where they are.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

const USAGE: &str = "nvkv browser: tabs | open URL [--isolated] | read URL... (all at once) | run T CODE | \
    go/back/reload T | snap/text/find T | click/dblclick/hover/fill/select/check/upload/press/drag/scroll T ... | \
    wait/gone T TEXT [SEC] | js T CODE | console/net/dialogs/downloads/cookies T | answer T yes|no [TEXT] | \
    shot T FILE [EL|full] | pdf T FILE | only T DOMAIN... | block T REGEX | init T JS | viewport T W H | \
    save/load T FILE | record T DIR|stop | secret NAME DOMAIN (value on stdin) | show/hide T | close T | quit\n\
    EL: a number from snap, f2/5 in a foreign frame, css=..., or the visible text. +snap at the end: what changed.\n\
    run: p.* as above, p.secret('NAME') for fill, open(URL) and tab(N) for other tabs; CODE `-` reads stdin.\n\
    run answers only with `return VALUE`; await is allowed and not needed. js runs in the page (document, fetch, promises), \
    but does not see into a shadow root: snap and find do. Quote a URL with ?: zsh takes it for a pattern.";

pub fn browser(args: &[String]) -> Result<String> {
    let op = args.first().map(String::as_str).unwrap_or("help");
    if op == "help" || args.iter().take(2).any(|a| a == "--help" || a == "-h") {
        return Ok(USAGE.into());
    }
    let mut args = args.to_vec();
    let mut stdin = String::new();
    if op == "secret" {
        std::io::stdin().read_to_string(&mut stdin)?;
    } else if let Some(code) = args.get_mut(2).filter(|code| *code == "-") {
        *code = std::io::read_to_string(std::io::stdin())?;
    }
    // The browser has a working directory of its own.
    let file = match op {
        "shot" | "pdf" | "save" | "load" | "record" => Some(2),
        "upload" => Some(3),
        _ => None,
    };
    if let Some(path) = file.and_then(|i| args.get_mut(i)).filter(|p| *p != "stop") {
        *path = std::path::absolute(&*path)?.to_string_lossy().into_owned();
    }
    let request = json!({ "args": args, "page": page(), "stdin": stdin,
        "screen": tty7_core::core::agent_screen::dir() });
    let socket = socket()?;
    let mut stream = match UnixStream::connect(&socket) {
        Ok(stream) => stream,
        Err(_) if op == "quit" || op == "tabs" => return Ok(String::new()),
        Err(_) => start(&socket)?,
    };
    // One line; JSON has no bare newline in it.
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut out = String::new();
    stream.read_to_string(&mut out)?;
    let out: Value = serde_json::from_str(&out).context("the browser hung up")?;
    match out["err"].as_str() {
        Some(err) => bail!("{err}"),
        None => Ok(out["ok"].as_str().unwrap_or_default().into()),
    }
}

/// The part of the Safari script that runs inside a page; both speak it.
fn page() -> &'static str {
    let script = include_str!("safari.js");
    let from = script.find("const PAGE = ").map_or(0, |i| i + 13);
    let to = script[from..]
        .find("\n};\n")
        .map_or(script.len(), |i| from + i + 2);
    &script[from..to]
}

fn socket() -> Result<PathBuf> {
    let dir =
        PathBuf::from(std::env::var("HOME")?).join("Library/Application Support/nvkv-browser");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("s"))
}

pub fn helper() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let contents = exe.ancestors().nth(2).context("no bundle around nvkv")?;
    Ok(contents.join("Helpers/nvkv-browser.app/Contents/MacOS/nvkv-browser"))
}

fn start(socket: &Path) -> Result<UnixStream> {
    let bin = helper()?;
    Command::new(&bin)
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("cannot start {}", bin.display()))?;
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(e) if Instant::now() > until => return Err(e).context("the browser did not start"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_script_is_one_whole_function() {
        let page = super::page();
        assert!(page.starts_with("function (op, a, b) {"));
        assert!(page.ends_with("\n}"));
        assert!(!page.contains("function run(argv)"));
    }
}
