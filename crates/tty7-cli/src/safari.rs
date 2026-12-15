//! `nvkv safari` and `nvkv app`: the user's own Safari over Apple Events and
//! any other app through cua-driver, so neither the pointer nor the front
//! window is taken.

use std::io::Write as _;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

const SCRIPT: &str = include_str!("safari.js");
const PRESS: &str = include_str!("app.js");

pub fn safari(args: &[String]) -> Result<String> {
    let mut args = args.to_vec();
    if let [op, tab, file, ..] = &args[..]
        && op == "shot"
    {
        return shot(tab, file);
    }
    if args.first().is_some_and(|op| op == "run" || op == "js")
        && let Some(code) = args.get_mut(2).filter(|code| *code == "-")
    {
        *code = std::io::read_to_string(std::io::stdin())?;
    }
    let mut child = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-"])
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot start osascript")?;
    child
        .stdin
        .take()
        .context("osascript has no stdin")?
        .write_all(SCRIPT.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("{}", reason(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What a script reads under `--json`: the value a `run` or `js` returned, as
/// itself when it is JSON, and everything else as its text.
pub fn json(args: &[String], out: &str) -> serde_json::Value {
    let returns = args.first().is_some_and(|op| op == "run" || op == "js");
    let value: serde_json::Value = returns
        .then(|| serde_json::from_str(out.trim_end()).ok())
        .flatten()
        .unwrap_or_else(|| out.trim_end().into());
    serde_json::json!({ "value": value })
}

const APP_USAGE: &str = "nvkv app [--as NAME]: ls | see APP [TEXT] | menu APP ITEM... | text APP [TEXT] | paste APP FILE... | run APP CODE | do [MACRO ARGS...]\n\
    menu: presses an item of the menu bar by its path: menu TextEdit Format Font Bold.\n\
    text: what the picture of the window says, as \"x y words\"; for dialogs that see does not list.\n\
    paste: files into the focused field, one by one; the clipboard comes back. Then run APP \"await app.pressKey('return')\".\n\
    CODE is JavaScript with `app` (press(...names), query, waitFor, click, typeText, setValue, pressKey, \
    scroll, getState, ...) and `cua`; a target is {role, name, nth?}. `-` reads stdin. --as gives the work a cursor of its own.\n\
    do: a saved macro from ~/.config/tty7/macros (a script that checks the window before and after); no name lists them.";

pub fn app(args: &[String]) -> Result<String> {
    // Every pane has a cursor of its own, so work can go on in parallel.
    let (session, args) = match args {
        [flag, name, rest @ ..] if flag == "--as" => (name.clone(), rest),
        _ => {
            let pane = std::env::var("TTY7_PANE").unwrap_or_default();
            let pane = pane.trim_start_matches('%');
            (
                format!("nvkv-{}", if pane.is_empty() { "cli" } else { pane }),
                args,
            )
        }
    };
    let word = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let body = match (word(0), word(1)) {
        ("ls", _) => "return (await cua.listWindows()).map ? (await cua.listWindows()) : \
                      (await cua.listWindows()).windows;"
            .to_string(),
        ("see" | "run", "") => bail!("{APP_USAGE}"),
        ("see", name) => format!(
            "const app = await cua.getApp({}); const s = await app.getState({}); \
             return s.element_count === 0 && s.degraded \
                 ? 'окно не отдаёт элементы: ' + (s.degraded_reason || 'причина неизвестна') \
                 : s.tree_markdown || s.text || '';",
            serde_json::to_string(name)?,
            match word(2) {
                "" => serde_json::json!({"include_screenshot": false, "max_elements": 200}),
                text => serde_json::json!({"include_screenshot": false, "query": text}),
            }
        ),
        ("text" | "paste", "") => bail!("{APP_USAGE}"),
        ("text", name) => {
            let wanted = word(2).to_lowercase();
            let text = words(&window(name)?, &session)?;
            let lines = text.lines().filter(|l| l.to_lowercase().contains(&wanted));
            return Ok(lines.collect::<Vec<_>>().join("\n"));
        }
        ("menu", name) if args.len() > 2 => {
            // An app just started has no window for a moment.
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let (pid, window) = loop {
                match window(name) {
                    Err(_) if std::time::Instant::now() < until => {
                        std::thread::sleep(std::time::Duration::from_millis(150))
                    }
                    found => break found?,
                }
            };
            let out = cua(
                "invoke_menu",
                serde_json::json!({ "pid": pid, "window_id": window, "path": &args[2..],
                    "delivery_mode": "background", "session": session }),
            )?;
            let out = out.to_string();
            if out.contains("\"effect\":\"refused\"") || out.contains("\"isError\":true") {
                if out.contains("window_not_key") {
                    bail!("не нажато: этому пункту нужно окно впереди, в фоне {name} его не даёт; попробуй клавишу: run {name} \"await app.pressKey('cmd+…')\" и сверь результат");
                }
                bail!("не нажато: {}", out.chars().take(400).collect::<String>());
            }
            // The driver sees the press, not what came of it.
            return Ok("отправлено, результат не подтверждён: сверь see или text".into());
        }
        ("paste", name) => return paste(name, &args[2..], &session),
        ("do", name) => return macro_do(name, args.get(2..).unwrap_or_default()),
        ("run", name) => {
            let code = match word(2) {
                "" => bail!("{APP_USAGE}"),
                "-" => std::io::read_to_string(std::io::stdin())?,
                code => code.to_string(),
            };
            let name = serde_json::to_string(name)?;
            format!("const app = await cua.getApp({name});\n{PRESS}{code}")
        }
        _ => bail!("{APP_USAGE}"),
    };
    if word(0) == "run" {
        // Not waited for: it only says how the cursor moves.
        let motion = serde_json::json!({
            "session": session, "style": "signature_arc", "timing": "fixed",
            "glide_duration_ms": 120, "dwell_after_click_ms": 0,
            "effects": { "ripple": "on", "squish": "on", "trail": "on", "glow": "on" },
        });
        driver("set_agent_cursor_motion", &motion)?.spawn().ok();
    }
    let out = cua(
        "run_script",
        serde_json::json!({ "script": body, "session": session }),
    )?;
    if let Some(error) = out.get("error").filter(|e| !e.is_null()) {
        let what = error["message"].as_str().unwrap_or("cua-driver failed");
        // The window comes with the failure, so nobody has to ask for it again.
        if word(0) == "run"
            && !what.contains("no window of app")
            && let Ok(tree) = app(&["--as".into(), session.clone(), "see".into(), word(1).into()])
        {
            let tree: String = tree.chars().take(2500).collect();
            bail!("{what}\noutcome: unknown (код мог успеть нажать, сверь окно до повтора)\n{tree}");
        }
        if what.contains("no window of app") {
            let name = word(1);
            bail!("у {name} нет окна; запусти в фоне: open -g -a {name} (Finder: open -g ПАПКА)");
        }
        bail!("{what}");
    }
    let mut said: Vec<String> = out["console"]
        .as_array()
        .into_iter()
        .flatten()
        .map(plain)
        .collect();
    let value = out
        .get("return_value")
        .or(out.get("result"))
        .or(out.get("value"));
    if let Some(value) = value.filter(|v| !v.is_null()) {
        said.push(match (word(0), value.as_array()) {
            ("ls", Some(windows)) => windows
                .iter()
                .filter(|w| w["bounds"]["height"].as_f64().is_some_and(|h| h > 100.))
                .map(|w| format!("{}  {}", plain(&w["app_name"]), plain(&w["title"])))
                .collect::<Vec<_>>()
                .join("\n"),
            ("see", _) => {
                let seen = without_menus(&plain(value));
                if seen.trim().is_empty() && !word(2).is_empty() {
                    format!("в окне нет «{}»; меню: menu APP ПУНКТ…, картинка: text APP", word(2))
                } else {
                    seen
                }
            }
            _ => plain(value),
        });
    }
    Ok(said.join("\n"))
}

/// The window without the menu bar, which is long, seldom wanted and, in a
/// browser, the user's history.
fn without_menus(tree: &str) -> String {
    const MOST: usize = 6000;
    let mut menu = None;
    let mut out = String::new();
    for line in tree.lines() {
        let depth = line.len() - line.trim_start().len();
        if menu.is_some_and(|at| depth > at) {
            continue;
        }
        menu = (depth == 0 && line.contains("] AXMenuBar ")).then_some(depth);
        // A search can list the menu bar's own items inside the window.
        if menu.is_some()
            || line.contains("] AXMenuBarItem")
            || line.is_empty()
            || line.starts_with('⚠')
            || line.starts_with("window_id=")
            || line.starts_with("element_token for")
        {
            continue;
        }
        if out.len() + line.len() > MOST {
            out.push_str("… дальше не показано, уточни: see APP TEXT\n");
            break;
        }
        out.push_str(
            &line
                .replace(" actions=[press]", "")
                .replace("[actions=[press]]", ""),
        );
        out.push('\n');
    }
    out
}

/// The app's largest window on the screen: its pid and number.
fn window(name: &str) -> Result<(u64, u64)> {
    let list = cua("list_windows", serde_json::json!({}))?;
    let wanted = name.to_lowercase();
    let area = |w: &serde_json::Value| {
        w["bounds"]["width"].as_f64().unwrap_or(0.) * w["bounds"]["height"].as_f64().unwrap_or(0.)
    };
    let found = list["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["is_on_screen"] == true)
        .filter(|w| {
            w["app_name"]
                .as_str()
                .is_some_and(|n| n.to_lowercase() == wanted)
        })
        .max_by(|a, b| area(a).total_cmp(&area(b)))
        .with_context(|| format!("нет окна {name} на этом столе"))?;
    Ok((
        found["pid"].as_u64().context("no pid")?,
        found["window_id"].as_u64().context("no window")?,
    ))
}

fn words(&(pid, window): &(u64, u64), session: &str) -> Result<String> {
    let file = std::env::temp_dir().join(format!("nvkv-{}.png", std::process::id()));
    let taken = cua(
        "get_window_state",
        serde_json::json!({ "pid": pid, "window_id": window, "session": session,
            "include_accessibility_tree": false, "screenshot_out_file": file }),
    );
    let out = taken.and_then(|_| {
        Ok(Command::new(crate::browser::helper()?)
            .arg("ocr")
            .arg(&file)
            .output()?)
    });
    std::fs::remove_file(&file).ok();
    let out = out?;
    if !out.status.success() {
        bail!(
            "{}",
            String::from_utf8_lossy(&out.stderr).trim().to_string()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// One file at a time: apps take only some of a list. The helper puts the
/// user's clipboard back when its input closes, also if we are killed.
fn paste(name: &str, files: &[String], session: &str) -> Result<String> {
    use std::io::{BufRead as _, BufReader};
    use std::time::{Duration, Instant};
    let files = files
        .iter()
        .map(std::fs::canonicalize)
        .collect::<std::io::Result<Vec<_>>>()?;
    if files.is_empty() {
        bail!("{APP_USAGE}");
    }
    let at = window(name)?;
    let mut text = words(&at, session)?;
    let mut clip = Command::new(crate::browser::helper()?)
        .arg("clip")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut to = clip.stdin.take().context("no stdin")?;
    let mut from = BufReader::new(clip.stdout.take().context("no stdout")?);
    let mut all = || -> Result<()> {
        for (i, file) in files.iter().enumerate() {
            writeln!(to, "{}", file.display())?;
            let mut ready = String::new();
            from.read_line(&mut ready)?;
            if ready.trim() != "ok" {
                bail!("буфер обмена не принял {}", file.display());
            }
            cua(
                "hotkey",
                serde_json::json!({ "pid": at.0, "window_id": at.1, "session": session,
                    "keys": ["cmd", "v"] }),
            )?;
            // The app reads the clipboard later, so it is kept until the window changes.
            let until = Instant::now() + Duration::from_secs(6);
            std::thread::sleep(Duration::from_millis(900));
            loop {
                let now = words(&at, session)?;
                if now != text {
                    text = now;
                    break;
                }
                if Instant::now() > until {
                    bail!("вставилось {i} из {}, дальше окно не меняется (обычные приложения Mac, как TextEdit, в фоне файлы не вставляют)", files.len());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(())
    };
    let done = all();
    drop(to);
    clip.wait()?;
    done?;
    Ok(text)
}

fn plain(v: &serde_json::Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// The window's own picture, taken by the driver that has the permission.
fn shot(tab: &str, file: &str) -> Result<String> {
    let window: u64 = tab.split(':').next().unwrap_or_default().parse()?;
    let pid = Command::new("/usr/bin/pgrep")
        .args(["-x", "Safari"])
        .output()?;
    let pid: u64 = String::from_utf8_lossy(&pid.stdout)
        .lines()
        .next()
        .context("Safari is not running")?
        .parse()?;
    let front = safari(&["tabs".into()])?;
    if !front.lines().any(|l| l.starts_with(&format!("{tab} "))) {
        bail!("нет вкладки {tab}");
    }
    // Снимок окна показывает только его текущую вкладку. Если наша вкладка
    // в фоне чужого окна, картинка была бы чужой: не снимаем.
    if safari(&["shown".into(), tab.into()])?.trim() != "yes" {
        bail!(
            "вкладка {tab} в фоне своего окна (там открыта другая вкладка), снимок был бы чужой; \
             смотри текст: nvkv safari text {tab}, или снимок без Safari: nvkv browser shot"
        );
    }
    cua(
        "get_window_state",
        serde_json::json!({
            "pid": pid, "window_id": window, "include_accessibility_tree": false,
            "display_only": true, "screenshot_out_file": file,
        }),
    )?;
    Ok(format!("{file} (показана открытая вкладка окна)"))
}

fn driver(tool: &str, input: &serde_json::Value) -> Result<Command> {
    let home = std::env::var("HOME")?;
    let mut command = Command::new(format!("{home}/.local/bin/cua-driver"));
    command
        .args(["call", tool, &input.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

fn cua(tool: &str, input: serde_json::Value) -> Result<serde_json::Value> {
    let out = driver(tool, &input)?
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("cannot start cua-driver")?;
    serde_json::from_slice(&out.stdout)
        .with_context(|| String::from_utf8_lossy(&out.stderr).trim().to_string())
}

/// What went wrong, without osascript's own wrapping around it.
fn reason(stderr: &str) -> &str {
    let s = stderr.trim();
    // Only the wrapping at the front: the message can quote a page that says "Error: ".
    let mut s = s.split_once("execution error: ").map_or(s, |(_, s)| s);
    while let Some(rest) = s.strip_prefix("Error: ") {
        s = rest;
    }
    match s.rsplit_once(" (") {
        Some((msg, code)) if code.trim_end_matches(')').parse::<i32>().is_ok() => msg,
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_seen_without_its_menus() {
        let tree = "window_id=1 pid=2\n- [0] AXWindow\n  - [1] AXButton [id=a actions=[press]]\n- [2] AXMenuBar [x]\n  - [3] AXMenuItem \"x\"\n- [4] AXWindow\n  - [5] AXMenuBarItem \"Help\"\n    - [6] AXText";
        assert_eq!(
            without_menus(tree),
            "- [0] AXWindow\n  - [1] AXButton [id=a]\n- [4] AXWindow\n    - [6] AXText\n"
        );
    }

    #[test]
    fn json_keeps_a_returned_value_and_leaves_text_alone() {
        let args = |op: &str| [op.to_string()];
        assert_eq!(json(&args("run"), "{\"n\":1}\n")["value"]["n"], 1);
        assert_eq!(json(&args("run"), "ok\n")["value"], "ok");
        assert_eq!(json(&args("text"), "12\n")["value"], "12");
    }

    #[test]
    fn a_failure_says_only_what_went_wrong() {
        assert_eq!(
            reason("-: execution error: Error: Error: нет вкладки 1:1 (-2700)\n"),
            "нет вкладки 1:1"
        );
        assert_eq!(
            reason("-: execution error: Error: не нашёл: x\nError: page (-2700)"),
            "не нашёл: x\nError: page"
        );
        assert_eq!(reason("-: boom"), "-: boom");
    }
}

fn tty7_config(sub: &str) -> std::path::PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".config/tty7").join(sub)
}

/// `# key: value` / `// key: value` lines at the top of a macro or site command.
fn header(text: &str, key: &str) -> String {
    text.lines()
        .take_while(|l| l.starts_with('#') || l.starts_with("//") || l.trim().is_empty())
        .find_map(|l| {
            let l = l.trim_start_matches(['#', '/', '!']).trim();
            l.strip_prefix(key)?.strip_prefix(':').map(|v| v.trim().to_string())
        })
        .unwrap_or_default()
}

fn listing(dir: &std::path::Path, ext: &str, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut ents: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    ents.sort();
    for p in ents {
        if p.is_dir() {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            out.extend(listing(&p, ext, &format!("{prefix}{name} ")));
            continue;
        }
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let exec = {
            use std::os::unix::fs::PermissionsExt as _;
            p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        };
        if name.starts_with('.') || name.ends_with(".last.json") || !name.ends_with(ext) || ext.is_empty() && !exec {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let name = name.trim_end_matches(ext);
        let args = header(&text, "args");
        let about = header(&text, "about");
        out.push(format!("{prefix}{name} {args}  — {about}"));
    }
    out
}

/// `nvkv app do NAME ARGS…`: a saved script that drives apps and checks the
/// window before and after, so a known chore is one call instead of a dozen.
fn macro_do(name: &str, args: &[String]) -> Result<String> {
    let dir = tty7_config("macros");
    if name.is_empty() {
        let all = listing(&dir, "", "");
        return Ok(if all.is_empty() {
            format!("макросов нет; положи исполняемый скрипт в {} (# about: / # args: в шапке)", dir.display())
        } else {
            all.join("\n")
        });
    }
    let path = dir.join(name);
    if !path.is_file() {
        bail!("нет макроса {name}; список: nvkv app do\noutcome: not_done");
    }
    let out = Command::new(&path).args(args).output().with_context(|| format!("не запустил {}", path.display()))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        // Exit 3 from a macro: it stopped before acting; anything else may have acted.
        let outcome = if out.status.code() == Some(3) { "not_done" } else { "unknown (макрос мог успеть действовать, сверь окно до повтора)" };
        bail!("макрос {name} упал: {}\noutcome: {outcome}", text.trim());
    }
    Ok(text.trim_end().to_string())
}

/// `nvkv site [SITE [CMD ARGS…]]`, `nvkv site test SITE CMD`: a command saved
/// as ~/.config/tty7/sites/SITE/CMD.js runs inside the user's Safari tab of
/// that site (`// url:` in its header), with `args` and `p` (p.fetch with the
/// login, p.click…), and returns JSON. Found the API once, call it ever after.
pub fn site(args: &[String]) -> Result<String> {
    let dir = tty7_config("sites");
    let w = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let (test, site, cmd, rest) = match w(0) {
        "test" => (true, w(1), w(2), args.get(3..).unwrap_or_default().to_vec()),
        _ => (false, w(0), w(1), args.get(2..).unwrap_or_default().to_vec()),
    };
    if cmd.is_empty() {
        let all = listing(&if site.is_empty() { dir.clone() } else { dir.join(site) }, ".js", "");
        return Ok(if all.is_empty() {
            format!(
                "команд нет. Новая: {}/SITE/CMD.js, шапка // url: // about: // args: // test: // expect:, \
                 тело — код nvkv safari run с args и p.fetch(url,{{method,body,headers}}) → {{status,json,text}}; \
                 адреса API ищи через nvkv safari net T и net T static",
                dir.display()
            )
        } else {
            all.join("\n")
        });
    }
    let path = dir.join(site).join(format!("{cmd}.js"));
    let code = std::fs::read_to_string(&path)
        .with_context(|| format!("нет команды {site} {cmd}; список: nvkv site {site}\noutcome: not_done"))?;
    let url = header(&code, "url");
    if url.is_empty() {
        bail!("в {} нет строки // url:", path.display());
    }
    let rest = if test && rest.is_empty() {
        header(&code, "test").split_whitespace().map(String::from).collect()
    } else {
        rest
    };
    let body = format!("const args = {};\n{code}", serde_json::to_string(&rest)?);
    let out = safari(&["run".into(), url, body])?;
    if !test {
        return Ok(out);
    }
    // test: the result is JSON, not empty, and has the fields the header expects.
    let val: serde_json::Value = serde_json::from_str(&out)
        .map_err(|_| anyhow::anyhow!("FAIL {site} {cmd}: не JSON: {}", out.chars().take(300).collect::<String>()))?;
    let first = match &val {
        serde_json::Value::Array(a) => a.first().cloned().unwrap_or_default(),
        v => v.clone(),
    };
    if first.is_null() || first.as_object().is_some_and(|o| o.is_empty()) {
        bail!("FAIL {site} {cmd}: пустой ответ; сайт мог поменять API или выйти из входа");
    }
    let missing: Vec<String> = header(&code, "expect")
        .split([',', ' '])
        .filter(|k| !k.is_empty() && first.get(k).is_none())
        .map(String::from)
        .collect();
    if !missing.is_empty() {
        bail!("FAIL {site} {cmd}: нет полей {}; есть: {}", missing.join(", "),
            first.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default());
    }
    std::fs::write(path.with_extension("last.json"), &out).ok();
    let n = val.as_array().map(|a| a.len()).unwrap_or(1);
    Ok(format!("ok {site} {cmd}: {n} записей"))
}
