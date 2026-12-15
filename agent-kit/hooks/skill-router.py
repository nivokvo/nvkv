#!/usr/bin/env python3
"""UserPromptSubmit: по словам задачи подсказывает, какой скилл прочитать (одна строка, не содержимое).
07.12 Глеб: узлы графа читают только свои скиллы; оркестратор (архитектор) их не грузит, чтобы не забить контекст.
Сессия, где хоть раз был префикс оркестратора, помечается и пропускается, пока её оркестрация идёт.
07.12: кончилась (все узлы done/fail) или закрыта (orch-shelf close, кнопка «Чат») — дальше это обычный чат,
и правки вида он делает сам: подсказки снова нужны. Любая ошибка: молча код 0."""
import json, os, re, sys

ROUTES = [
    ("design", re.compile(r"дизайн|сайт|лендинг|вёрст|верст|макет|интерфейс|\bui\b|\bux\b|css|tailwind|figma|фигм|анимаци|hero|landing|website|frontend|фронтенд|страниц[аеуы] сайта|редизайн|шрифт|палитр", re.I),
     "Вид сайта или интерфейса: до первой правки прочти скилл design (там развилка, дальше один файл)."),
    ("safari", re.compile(r"браузер|кликн|нажми на сайте|залогин|войди в|safari|открой (страниц|сайт)|заполни форм", re.I),
     "Браузер или окна приложений: сначала скилл safari."),
    ("solver", re.compile(r"работай\s+\d+\s*час|до утра|\bаудит|перепиши\s+(вс[её]|везде)|\bвезде\b|всю систему", re.I),
     "Похоже на большую задачу: прочти скилл solver (режь, раздавай вниз, принимай сам). Мелочь делай сам."),
]
MARK = "Режим: оркестратор nvkv"
STATE = os.path.expanduser("~/.local/state/skill-router")
ORCH = os.environ.get("ORCH_STATE") or os.path.expanduser("~/.local/state/orch")


def orch_over(sid):
    d = os.path.join(ORCH, sid)
    if os.path.exists(os.path.join(d, "closed")):
        return True
    try:
        with open(os.path.join(d, "graph.json")) as f:
            nodes = json.load(f).get("nodes") or []
    except (OSError, ValueError, AttributeError):
        return False
    return bool(nodes) and all(isinstance(n, dict) and n.get("status") in ("done", "fail") for n in nodes)


def design_context(cwd):
    """10.12 (Глеб: не обязательные файлы, а хук там, где надо): к подсказке design сразу вкус Глеба и DESIGN.md проекта."""
    out = []
    try:
        t = open(os.path.expanduser("~/.claude/skills/design/client-gleb.md")).read()
        m = re.search(r"<!-- hook -->\n(.*?)<!-- /hook -->", t, re.S)
        if m:
            out.append(m.group(1).strip())
    except OSError:
        pass
    d, home = os.path.abspath(cwd or "."), os.path.expanduser("~")
    for _ in range(4):  # DESIGN.md проекта: cwd и до 3 родителей, не выше дома
        f = os.path.join(d, "DESIGN.md")
        if d != home and os.path.isfile(f):
            body = open(f).read()
            out.append(f"DESIGN.md проекта ({f}), держись его:\n" + (body[:3000] + "\n…(обрезано)" if len(body) > 3000 else body))
            break
        if d in (home, "/"):
            break
        d = os.path.dirname(d)
    else:
        pass
    if len(out) < 2:
        out.append("DESIGN.md в проекте нет: заведи по шаблону из скилла design, когда поймёшь систему сайта.")
    return "\n\n".join(out)


def main():
    free = bool(os.environ.get("CLAUDE_FREE"))  # 08.12: в free подсказок нет; 09.12: кроме design (замер: в дизайне free хуже)
    try:
        d = json.loads(sys.stdin.read() or "{}")
    except ValueError:
        return
    text, sid = d.get("prompt") or "", re.sub(r"[^\w-]", "", str(d.get("session_id") or ""))[:64]
    if not text or not sid:
        return
    os.makedirs(STATE, exist_ok=True)
    f = os.path.join(STATE, sid)
    seen = set(open(f).read().split()) if os.path.exists(f) else set()
    if MARK in text:
        seen.add("orch")
    orch = MARK in text or ("orch" in seen and not orch_over(sid))
    hits = [(k, t) for k, rx, t in ROUTES if k not in seen and not orch and rx.search(text) and (not free or k == "design")]
    if not hits and "orch" not in seen:
        return
    seen |= {k for k, _ in hits}
    with open(f, "w") as out:
        out.write(" ".join(sorted(seen)))
    if hits:
        print(json.dumps({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit",
                                                 "additionalContext": "\n".join(t + ("\n\n" + design_context(d.get("cwd")) if k == "design" else "") for k, t in hits)}}, ensure_ascii=False))


try:
    main()
except Exception:
    pass
