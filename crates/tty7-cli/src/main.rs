// nvkv: modified from upstream tty7 (Apache-2.0). See NOTICE and docs/CHANGES-FROM-TTY7.md.
mod address;
mod backend;
#[cfg(target_os = "macos")]
mod browser;
mod cli;
mod commands;
mod exec;
mod gui;
mod keys;
mod output;
mod resolve;
#[cfg(target_os = "macos")]
mod safari;
mod screen;
mod server;
mod stdio;
#[cfg(test)]
mod testbed;
mod sub;
mod tokens;

use clap::Parser;

fn main() -> std::process::ExitCode {
    // Before the first byte goes out, and before clap can print a usage error.
    stdio::end_pipelines_quietly();
    let cli = cli::Cli::parse();
    let json = cli.json;
    let quiet = cli.quiet;
    let ctx = address::Context::from_env();
    let mut backend = backend::RealBackend::new(cli.machine.clone());
    match commands::execute(cli, &ctx, &mut backend) {
        // `run` stands in for the command it launched, so its exit code is
        // ours. The report rides along anyway: --json must not go silent just
        // because the verb also carries an exit code.
        Ok(commands::Outcome::Exit(code, report)) => {
            // No flush needed before the exit below: `stdio::out` already did.
            emit(report, json, quiet);
            std::process::exit(code)
        }
        Ok(commands::Outcome::Report(report)) => {
            emit(report, json, quiet);
            std::process::ExitCode::SUCCESS
        }
        // --quiet suppresses output on success, not the reason for a failure:
        // swallowing this leaves a bare exit code and nothing to debug.
        Err(e) => {
            // Под --json ошибка тоже идёт в stdout одним объектом: агенту не надо
            // разбирать stderr, а outcome говорит, можно ли повторять действие.
            if json {
                stdio::line(&error_json(&format!("{e:#}")).to_string());
            }
            eprintln!("tty7: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn emit(report: commands::Report, json: bool, quiet: bool) {
    if quiet {
        return;
    }
    if json {
        if !report.json.is_null() {
            stdio::line(&report.json.to_string());
        }
    } else if !report.human.is_empty() {
        stdio::out(ensure_newline(report.human).as_bytes());
    }
}

fn ensure_newline(mut s: String) -> String {
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// `{"ok":false,"error":{code,message,outcome,hint}}`. outcome: "unknown" —
/// действие могло пройти, повтор только после проверки; "not_done" — не прошло.
fn error_json(msg: &str) -> serde_json::Value {
    let low = msg.to_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| low.contains(x));
    let (code, hint) = if has(&["не нашёл", "not found", "нет вкладки", "нет файла", "нет запроса"]) {
        ("not_found", "сделай snap и возьми номер элемента")
    } else if has(&["подходит "]) {
        ("ambiguous", "уточни номером из списка")
    } else if has(&["не дождался", "не исчезло", "timed out", "timeout"]) {
        ("timeout", "проверь страницу: могла не загрузиться или текст другой")
    } else if has(&["закрыт другим", "выключен"]) {
        ("blocked", "закрой окно сверху или дождись, пока элемент включится")
    } else if has(&["не ответила", "not running", "connection refused"]) {
        ("no_response", "страница или приложение не отвечает: проверь, что оно открыто")
    } else if has(&["usage", "nvkv safari:", "nvkv app", "нужен url", "пустой элемент"]) {
        ("usage", "запусти команду без аргументов: печатает справку")
    } else {
        ("failed", "")
    };
    let outcome = msg
        .lines()
        .find_map(|l| l.strip_prefix("outcome: "))
        .map(|o| o.split_whitespace().next().unwrap_or("").to_string())
        .unwrap_or_else(|| "not_done".into());
    serde_json::json!({"ok": false, "error": {"code": code, "message": msg, "outcome": outcome, "hint": hint}})
}

#[cfg(test)]
mod error_json_tests {
    use super::error_json;

    #[test]
    fn outcome_and_code() {
        let e = error_json("не нашёл: Купить\noutcome: not_done");
        assert_eq!(e["error"]["code"], "not_found");
        assert_eq!(e["error"]["outcome"], "not_done");
        let e = error_json("страница не ответила\noutcome: unknown (действие могло пройти)");
        assert_eq!(e["error"]["code"], "no_response");
        assert_eq!(e["error"]["outcome"], "unknown");
        assert_eq!(error_json("что-то")["error"]["outcome"], "not_done");
    }
}
