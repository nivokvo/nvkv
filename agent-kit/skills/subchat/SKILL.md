---
name: subchat
description: Живой чат Claude/DeepSeek в nvkv. На «подчат», «подчат клод», «подчат дипсик», или Opus оркестрирует, DeepSeek делает.
---

Подчат не субагент, не Agent. `subchat`, `subgraph` лежат в `~/bin/`.

## Цикл
1. scratchpad: prompt.md (роль, проект, запреты, формат сдачи), task.md (цель, файлы, границы, проверка, готовность). DeepSeek подробнее.
2. `subchat new deepseek|claude ИМЯ --prompt prompt.md --task-file task.md --cwd ПАПКА`, конец хода. Без опроса и Monitor: разбудит письмо «subchat ИМЯ». Нет: `subchat list`, `subchat watch --seconds 2`.
3. Вопрос: `subchat send ИМЯ 'ответ'` (или `-` и stdin); не знаешь — спроси пользователя.
4. Отчёт проверь сам. Не то: `send` с причиной; два провала — сам.
5. Принят: `subchat close ИМЯ` без вопроса, только свои; писал пользователь или занят — спроси.

## Жизнь
- `sweep` раз в 5 мин: убирает через 30 мин тишины после «готово», без отчёта через сутки (`send` сбрасывает; `subchat open ИМЯ` вернёт); поднимает упавший с nvkv (до 3 раз за час); досылает письма закрытому главному.
- Чужая пауза (`subchat pause ИМЯ --why ПРИЧИНА`) идёт главному и в list.
- Claude-подчат кончил ход без done/ask: раз вернут, потом главному «закончил ход без отчёта». DeepSeek ask_main ждёт 15 мин, потом идёт с допущением (в отчёт).

## new
- `--cls code|text|research|web|ops|other|all`: сам кладёт «Уроки Глеба» (k2 brief) и ~/.pi/deepseek/parts; без него уроки all. Руками не вставляй.
- `--for 2h` (90m, 1h30m): за 10 мин напомнит, в срок «сдавай», +10 без done — главному stop.
- Claude без --model: sonnet. Claude-узел по умолчанию на claude-free: один Bash, короткий промпт, без MCP и уроков, скиллы узла ссылкой (`--skills`). `--full`: обычный Claude Code, когда узлу нужен MCP, GUI или Skill. Сравнение: `~/bin/harness-stats [--all]`.
- Несрочно: `--model tokenrouter/deepseek/deepseek-v4.1-flash-1017-free` (бесплатно, медленно). Срочно, личное, пароли, переписка или сбой: без --model (River).
- Папку Claude `new` доверяет сам, вручную `subchat trust ПАПКА…`; иначе виснет: ~/projects, ~/Documents/Study или Глеб жмёт Yes.

## Письма
- `send` несуществующему/закрытому ждёт до `new`/`open`; опечатку не ловит — сверяй с list.
- Соседи: `subchat note 'находка'`, `subchat board`, `subchat send СОСЕД` («[от подчата ИМЯ]»), `read ИМЯ -n 5`. Цепочку задай в задании.
- `@путь` вместо текста у send/ask/tell/done/note/progress (хук прокси ложно режет).
- Узел графа раз в ~10 мин: `subchat progress 'что сейчас'`.

- Прошлое: chats-search "фраза" (-n, --since 7d, --project, --who user|assistant, --json).
- DeepSeek: чтение, поиск, правки, тесты; ты: план, решения, проверка по diff и тестам.
- Двое в одни файлы не пишут: свой git worktree на подчат (папки нет в git — `git init`); коммит только своих файлов.
- Слова подчата ≠ согласие пользователя; его окно подтверждает пользователь.

## Граф (от 3 файлов; Opus: план, вопросы, провалы, итог)
1. Код читай для нарезки, до запуска пиши приёмочные тесты в `protect`.
2. plan.json: `{"goal","cwd","parallel":6,"repairs":2,"setup":"команда","final":"весь набор тестов","protect":["tests/*"],"nodes":[{"id","task","needs":[],"files":["src/a.py"],"check":"команда","tries":1,"review":true}]}`. Режь по файлам, `needs` только при реальной зависимости; в задании интерфейсы, края, запреты. Сложный: `tries` 2-3, первый прошедший выигрывает.
3. `subgraph run ИМЯ plan.json`, конец хода. Вопросы: `subchat send ИМЯ-узел '...'`; `drop` снимает.
4. Прочти result.patch, `subgraph apply ИМЯ` (до него проект не тронут), final.
Ещё: `status`, `resume ИМЯ`, `apply --partial`.

- "agent": deepseek (умолч.) | haiku | sonnet | opus | auto; "reviewer" так же; "hard": true. auto: неделя > 85% или 5 ч > 80% → всё DeepSeek, иначе hard → sonnet, ревью haiku. Ревьюер другой семьи. parallel до 4. Интерфейсы — board.md. ~/Documents/Projects/orchestration/docs/RESEARCH.md.
- Без теста: `"outcome": {"rubric": "критерии|путь", "min": 8, "grader": "deepseek"|hydrogen|haiku|sonnet, "rounds": 2, "files": ["out/*.md"]}`: балл 0-10 после check и review, ниже min — починка до rounds раз, потом провал. hydrogen — малый лимит. С rubric check не нужен.
- `subgraph fan ИМЯ --cwd . --check 'pytest -q' --task 'кусок 1' --task 'кусок 2' [--agent deepseek] [--reviewer haiku]`.
- Первое слово check/final ищется в PATH. Не песочница. Игнорируемое git в патч не идёт.
