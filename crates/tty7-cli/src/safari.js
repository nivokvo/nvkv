// Safari без курсора и без вывода окна вперёд. Вкладка T = окно:номер (из tabs).
const USAGE = `nvkv safari: tabs | open URL | snap T [макс] | text T [символов] | find T ТЕКСТ | click T ЭЛ | dblclick T ЭЛ | hover T ЭЛ | fill T ЭЛ ТЕКСТ | select T ЭЛ ПУНКТ | check T ЭЛ | uncheck T ЭЛ | upload T ЭЛ ФАЙЛ | press T КЛАВИША [ЭЛ] | scroll T [пикс|up|down|top|bottom|ЭЛ] | wait T ТЕКСТ [сек] | gone T ТЕКСТ [сек] | go T URL | back T | reload T | js T КОД | run T КОД | errors T | net T [ФИЛЬТР|N|static] | shot T ФАЙЛ | close T
ЭЛ: номер из snap, css=СЕЛЕКТОР или видимый текст. Номер живёт, пока жив элемент.
+snap в конце действия: что изменилось. run: p.click/fill/press/select/check/wait/gone/text/snap/go/js/count/sleep/net/fetch, return значение; КОД «-» читает stdin
net: запросы вкладки; первый вызов ставит перехват fetch/XHR до перехода (тела ответов), до этого только адреса. net T N: запрос целиком. net T static: адреса API из загруженных скриптов.
Ошибка «outcome: unknown»: действие могло пройти, повтор только после проверки страницы.`;

// Выполняется в странице.
const PAGE = function (op, a, b) {
  var G = window.__nvkv;
  if (!G) {
    G = window.__nvkv = { n: 0, ids: new WeakMap(), els: {}, last: null, errs: [], moved: Date.now() };
    new MutationObserver(function () { G.moved = Date.now(); }).observe(document, { childList: true, subtree: true, attributes: true, characterData: true });
    window.addEventListener('error', function (e) { G.errs.push(String(e.message).slice(0, 200)); G.errs = G.errs.slice(-30); });
    window.addEventListener('unhandledrejection', function (e) { G.errs.push('promise: ' + String(e.reason).slice(0, 200)); G.errs = G.errs.slice(-30); });
  }
  var SEL = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch],[role=combobox],[role=textbox],[contenteditable=""],[contenteditable=true],[onclick]';
  function vis(e) { var r = e.getBoundingClientRect(), s = e.ownerDocument.defaultView.getComputedStyle(e); return r.width > 1 && r.height > 1 && s.visibility !== 'hidden' && s.display !== 'none'; }
  function flat(s) { return (s || '').trim().replace(/\s+/g, ' '); }
  function name(e) { return flat(e.getAttribute('aria-label') || (e.labels && e.labels[0] && e.labels[0].innerText) || e.placeholder || e.innerText || e.title || e.alt || e.name || (e.querySelector && e.querySelector('img[alt]') || {}).alt || '').slice(0, 80); }
  // Внутренности самих полей (шестерни даты, кнопка файла) не элементы страницы.
  var OWN = /^(INPUT|TEXTAREA|SELECT|VIDEO|AUDIO|DETAILS|METER|PROGRESS)$/;
  // Открытые shadow root и фреймы своего сайта видны вместе со страницей.
  function roots(r, out) {
    out.push(r);
    r.querySelectorAll('*').forEach(function (e) {
      if (e.shadowRoot && !OWN.test(e.tagName)) roots(e.shadowRoot, out);
      if (e.tagName === 'IFRAME' && vis(e)) { try { if (e.contentDocument) roots(e.contentDocument, out); } catch (x) {} }
    });
    return out;
  }
  function all(sel) { var o = []; roots(document, []).forEach(function (r) { r.querySelectorAll(sel).forEach(function (e) { o.push(e); }); }); return o; }
  function id(e) { var n = G.ids.get(e); if (!n) { n = ++G.n; G.ids.set(e, n); G.els[n] = e; } return n; }
  function secret(e) { return e.type === 'password' || /^cc-|one-time-code/.test(e.autocomplete || ''); }
  function line(e) {
    var t = e.getAttribute('role') || (e.tagName === 'INPUT' ? e.type : e.tagName.toLowerCase()), v = '';
    if (e.tagName === 'SELECT') v = ' =' + flat((e.selectedOptions[0] || {}).text).slice(0, 60);
    else if ('value' in e && e.value && e.tagName !== 'BUTTON') v = secret(e) ? ' =***' : ' =' + String(e.value).slice(0, 60);
    if (e.checked || e.getAttribute('aria-checked') === 'true') v += ' [x]';
    if (e.getAttribute('aria-expanded') === 'true') v += ' [open]';
    if (e.getAttribute('aria-selected') === 'true') v += ' [sel]';
    if (e.disabled) v += ' off';
    return id(e) + ' ' + t + ' ' + name(e) + v;
  }
  function body() { return document.querySelector('main,article,[role=main]') || document.body; }
  function lines() {
    var o = [];
    document.querySelectorAll('h1,h2,h3,[role=alert],[role=status],dialog[open],[role=dialog]').forEach(function (e) { if (vis(e)) { var s = flat(e.innerText).slice(0, 120); if (s) o.push('# ' + s); } });
    all(SEL).forEach(function (e) { if (vis(e)) o.push(line(e)); });
    return o;
  }
  if (op === 'snap') {
    var now = lines(), max = +a || 150, head = document.title + '\n' + location.href, was = G.last;
    G.last = now;
    if (b === 'diff' && was) {
      var A = new Set(was), B = new Set(now);
      var d = now.filter(function (x) { return !A.has(x); }).map(function (x) { return '+ ' + x; }).concat(was.filter(function (x) { return !B.has(x); }).map(function (x) { return '- ' + x; }));
      if (d.length < now.length * 0.7) return d.length ? location.href + '\n' + d.slice(0, max).join('\n') + (d.length > max ? '\n… ещё ' + (d.length - max) : '') : 'без изменений';
    }
    return head + '\n' + now.slice(0, max).join('\n') + (now.length > max ? '\n… ещё ' + (now.length - max) + ': find T ТЕКСТ или snap T ' + now.length : '');
  }
  if (op === 'quiet') return document.readyState === 'complete' && (a === 'load' || Date.now() - G.moved > 250) ? '1' : '0';
  if (op === 'errors') return G.errs.join('\n') || 'нет';
  if (op === 'text') return body().innerText.replace(/\n\s*\n+/g, '\n').slice(0, +a || 4000);
  if (op === 'has') return document.readyState !== 'loading' && roots(document, []).some(function (r) { return flat((r.body || r).innerText || r.textContent).toLowerCase().indexOf(flat(a).toLowerCase()) >= 0; }) ? '1' : '0';
  if (op === 'find') {
    var q = flat(a).toLowerCase();
    var f = all(SEL).filter(function (e) { return vis(e) && (name(e) + ' ' + (secret(e) ? '' : e.value || '')).toLowerCase().indexOf(q) >= 0; });
    var ctx = [], txt = body().innerText, at = txt.toLowerCase().indexOf(String(a).toLowerCase());
    if (at >= 0) ctx.push('… ' + flat(txt.slice(Math.max(0, at - 120), at + 200)) + ' …');
    return f.slice(0, 20).map(line).concat(ctx).join('\n') || 'не найдено';
  }
  if (op === 'count') {
    // Как у остальных: css=… это селектор, простое слово сначала тоже (a, li), иначе видимый текст.
    var n = 0; try { n = all(a.replace(/^css=/, '')).filter(vis).length; } catch (x) { if (/^css=/.test(a)) throw x; }
    if (!n && !/^css=/.test(a)) n = all(SEL).filter(function (e) { return vis(e) && name(e).toLowerCase().indexOf(flat(a).toLowerCase()) >= 0; }).length;
    return String(n);
  }
  if (op === 'scroll' && /^(up|down|top|bottom)$/.test(a || '')) a = String({ up: -1, down: 1, top: -1e6, bottom: 1e6 }[a] * (/up|down/.test(a) ? Math.max(100, Math.round(innerHeight * 0.85)) : 1));
  if (op === 'scroll' && (!a || /^-?\d{3,}$/.test(a))) { window.scrollBy(0, +a || innerHeight * 0.85); return 'ok ' + Math.round(scrollY) + '/' + document.documentElement.scrollHeight; }
  function pick(q) {
    q = String(q);
    if (q === 'active') { var ac = document.activeElement; for (var nx = ac; nx && !OWN.test(nx.tagName); ) { ac = nx; nx = null; try { nx = ac.shadowRoot && ac.shadowRoot.activeElement || ac.contentDocument && ac.contentDocument.activeElement; } catch (x2) {} if (nx && OWN.test(nx.tagName)) ac = nx; } return ac; }
    if (/^\d+$/.test(q)) { var e = G.els[q]; if (!e || !e.isConnected) throw 'элемента ' + q + ' больше нет, нужен snap'; return e; }
    var c, css = /^css=/.test(q);
    if (css) c = all(q.slice(4)).filter(vis);
    else {
      var want = flat(q.replace(/^text=/, '')).toLowerCase(), v = all(SEL).filter(vis);
      c = v.filter(function (e) { return name(e).toLowerCase() === want; });
      if (!want) throw 'пустой элемент: нужен номер, текст или css=…';
      // Часть текста: с начала или целыми словами. «Опыт» не должен нажать «Нет опыта».
      if (!c.length) c = v.filter(function (e) { return name(e).toLowerCase().indexOf(want) === 0; });
      if (!c.length) c = v.filter(function (e) { return (' ' + name(e).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ') + ' ').indexOf(' ' + want.replace(/[^\p{L}\p{N}]+/gu, ' ').trim() + ' ') >= 0; });
      if (!c.length) { var near = v.filter(function (e) { return name(e).toLowerCase().indexOf(want) >= 0; }); if (near.length) throw 'не нашёл: ' + q + '. Похоже, нажми номером:\n' + near.slice(0, 5).map(line).join('\n'); }
    }
    // Один и тот же пункт часто вложен сам в себя: берём внутренний.
    c = c.filter(function (e) { return !c.some(function (o) { return o !== e && e.contains(o); }); });
    if (!c.length) throw 'не нашёл: ' + q;
    if (c.length > 1) throw 'подходит ' + c.length + ', уточни номером:\n' + c.slice(0, 8).map(line).join('\n');
    return c[0];
  }
  function key(e, k) {
    var m = k.split('+'), kk = m.pop(), o = { key: kk, code: kk.length === 1 ? 'Key' + kk.toUpperCase() : kk, bubbles: true, cancelable: true, composed: true, metaKey: m.indexOf('cmd') >= 0, ctrlKey: m.indexOf('ctrl') >= 0, altKey: m.indexOf('alt') >= 0, shiftKey: m.indexOf('shift') >= 0 };
    var go = e.dispatchEvent(new KeyboardEvent('keydown', o));
    e.dispatchEvent(new KeyboardEvent('keyup', o));
    if (go && kk === 'Enter' && e.form && e.tagName !== 'TEXTAREA') e.form.requestSubmit();
    return 'ok';
  }
  function mouse(e, types) { var r = e.getBoundingClientRect(), o = { bubbles: true, cancelable: true, composed: true, view: e.ownerDocument.defaultView, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0 }; types.forEach(function (t) { e.dispatchEvent(new (/^pointer/.test(t) ? PointerEvent : MouseEvent)(t, o)); }); }
  function set(e, v) {
    e.focus();
    if (e.isContentEditable) { var d = e.ownerDocument; d.execCommand('selectAll'); d.execCommand('insertText', false, v); return; }
    var w = e.ownerDocument.defaultView, p = e.tagName === 'TEXTAREA' ? w.HTMLTextAreaElement : e.tagName === 'SELECT' ? w.HTMLSelectElement : w.HTMLInputElement;
    if (!(e instanceof p)) throw 'это не поле ввода: ' + line(e);
    Object.getOwnPropertyDescriptor(p.prototype, 'value').set.call(e, v);
    e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true }));
  }
  // Дальше ходы для nvkv browser: он сам шлёт настоящие события, страница только говорит куда и подтверждает.
  function arm(w, t) { G.got = !t; if (t) w.addEventListener(t, function () { G.got = true; }, { capture: true, once: true }); }
  function where(e) {
    var r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, w = e.ownerDocument.defaultView;
    try { while (w !== window && w.frameElement) { var f = w.frameElement.getBoundingClientRect(); x += f.left + w.frameElement.clientLeft; y += f.top + w.frameElement.clientTop; w = w.parent; } } catch (x1) {}
    return [x, y, r.width, r.height];
  }
  try {
    if (op === 'got') return G.got ? '1' : '0';
    if (op === 'arm') { var aw = pick('active'); arm(aw ? aw.ownerDocument.defaultView : window, a); return 'ok'; }
    if (op === 'value') { var ve = pick(a === 'active' ? a : 'active'); return flat(ve.isContentEditable ? ve.innerText : ve.value) === flat(b) ? '1' : '0'; }
    if (op === 'press') return key(b ? pick(b) : document.activeElement || document.body, a);
    var e = pick(a);
    e.scrollIntoView({ block: 'center' });
    if (op === 'scroll') return 'ok';
    if (op === 'hovered') return e.matches(':hover') ? '1' : '0';
    if (op === 'box') { var bx = where(e); return JSON.stringify([bx[0] - bx[2] / 2, bx[1] - bx[3] / 2, bx[2], bx[3]]); }
    if (op === 'ready') {
      if (e.disabled || e.readOnly && b !== 'keep') throw 'элемент выключен: ' + line(e);
      e.focus();
      var tx = e.isContentEditable || e.tagName === 'TEXTAREA' || e.tagName === 'INPUT' && /^(text|search|email|url|tel|password)$/.test(e.type);
      if (tx && b !== 'keep') { if (e.select) e.select(); else e.ownerDocument.execCommand('selectAll'); }
      var wr = where(e);
      return (tx ? 'text ' : 'set ') + wr[0] + ' ' + wr[1];
    }
    if (op === 'point') {
      if (e.disabled) throw 'элемент выключен: ' + line(e);
      var wh = where(e), kind = e.tagName === 'SELECT' && !e.multiple ? 'select' : e.draggable && e.tagName !== 'A' && e.tagName !== 'IMG' ? 'draggable' : '';
      var br = e.getBoundingClientRect(), hit = e.getRootNode().elementFromPoint(br.left + br.width / 2, br.top + br.height / 2);
      // Поверх заголовка часто лежит такая же ссылка: нажатие на неё ведёт туда же.
      var la = e.closest('a[href]'), lh = hit && hit.closest && hit.closest('a[href]'), same = la && lh && la.href === lh.href;
      if (b !== 'mousemove' && hit && hit !== e && !e.contains(hit) && !hit.contains(e) && !same && !(hit.closest && hit.closest('label') && e.labels)) throw 'закрыт другим элементом: ' + line(e);
      arm(e.ownerDocument.defaultView, b);
      return JSON.stringify({ x: wh[0], y: wh[1], kind: kind });
    }
    if (op === 'dnd') {
      var to = pick(b), dd = new DataTransfer();
      [[e, 'dragstart'], [to, 'dragenter'], [to, 'dragover'], [to, 'drop'], [e, 'dragend']].forEach(function (s) { s[0].dispatchEvent(new DragEvent(s[1], { bubbles: true, cancelable: true, composed: true, dataTransfer: dd })); });
      return 'ok';
    }
    if (op === 'hover') { mouse(e, ['pointerover', 'pointerenter', 'mouseover', 'mouseenter', 'mousemove']); return 'ok'; }
    if (e.disabled) throw 'элемент выключен: ' + line(e);
    if (op === 'click' || op === 'dblclick') {
      var l = e.closest('a[href]'), nav = l && l.target !== '_blank' && l.href.split('#')[0] !== location.href.split('#')[0];
      if (e.focus) e.focus();
      mouse(e, ['pointerdown', 'mousedown', 'pointerup', 'mouseup']);
      if (e.click) e.click(); else mouse(e, ['click']);
      if (op === 'dblclick') { mouse(e, ['pointerdown', 'mousedown', 'pointerup', 'mouseup']); e.click(); mouse(e, ['dblclick']); }
      return nav ? 'ok nav' : 'ok';
    }
    if (op === 'fill') {
      set(e, b);
      var got = flat(e.isContentEditable ? e.innerText : e.value);
      return got === flat(b) ? 'ok' : 'ok, но в поле стоит «' + got.slice(0, 80) + '» (маска или поле переписало значение)';
    }
    if (op === 'select') {
      if (e.tagName !== 'SELECT') throw 'это не список: ' + line(e);
      var opt = Array.prototype.filter.call(e.options, function (o) { return o.value === b || flat(o.text) === flat(b); })[0];
      if (!opt) throw 'нет пункта, есть: ' + Array.prototype.map.call(e.options, function (o) { return flat(o.text); }).slice(0, 30).join(' | ');
      set(e, opt.value); return 'ok';
    }
    if (op === 'check' || op === 'uncheck') { var on = e.checked || e.getAttribute('aria-checked') === 'true'; if (on !== (op === 'check')) e.click(); return 'ok'; }
    if (op === 'upload') {
      if (e.type !== 'file') throw 'это не выбор файла: ' + line(e);
      var bin = atob(b.data), u = new Uint8Array(bin.length); for (var i = 0; i < u.length; i++) u[i] = bin.charCodeAt(i);
      var dt = new DataTransfer(); dt.items.add(new File([u], b.name)); e.files = dt.files;
      e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true })); return 'ok';
    }
    return 'ERR: ' + op;
  } catch (x) { return 'ERR: ' + (x.message || x); }
};


// Сеть вкладки. Safari не даёт смотреть сеть снаружи, поэтому перехват fetch/XHR ставим в саму страницу:
// он живёт до перехода. Что было раньше, видно только адресами из performance.
// Ошибки, после которых действие точно не ушло в страницу.
const PRE = /не нашёл|подходит \d|выключен|закрыт другим|это не |пустой элемент|нет пункта|больше нет|нужен URL/;
const NET = function (cmd, arg) {
  var W = window, L = W.__nvkvNet;
  if (!L) {
    L = W.__nvkvNet = [];
    var cut = function (s, n) { s = s == null ? '' : String(s); return s.length > n ? s.slice(0, n) + '…[' + s.length + ']' : s; };
    var add = function (r) { L.push(r); if (L.length > 300) L.shift(); };
    var of = W.fetch;
    W.fetch = function (inp, init) {
      var r = { m: (init && init.method) || (inp && inp.method) || 'GET', u: String(inp && inp.url || inp), q: cut(init && init.body, 2000), s: 0, t: Date.now() };
      add(r);
      return of.apply(this, arguments).then(function (res) {
        r.s = res.status; r.ct = res.headers.get('content-type') || '';
        res.clone().text().then(function (b) { r.b = cut(b, 20000); }, function () {});
        return res;
      }, function (e) { r.s = -1; r.b = String(e); throw e; });
    };
    var X = W.XMLHttpRequest.prototype, oo = X.open, os = X.send;
    X.open = function (m, u) { this.__n = { m: m, u: String(u), s: 0, t: Date.now() }; return oo.apply(this, arguments); };
    X.send = function (body) {
      var x = this, r = x.__n;
      if (r) { r.q = cut(body, 2000); add(r); x.addEventListener('loadend', function () { r.s = x.status; r.ct = x.getResponseHeader('content-type') || ''; try { r.b = cut(x.responseType && x.responseType !== 'text' ? '[' + x.responseType + ']' : x.responseText, 20000); } catch (e) {} }); }
      return os.apply(this, arguments);
    };
  }
  var abs = function (u) { try { return new URL(u, location.href).href; } catch (e) { return u; } };
  if (/^\d+$/.test(cmd || '')) {
    var r = L[+cmd - 1]; if (!r) throw 'нет запроса ' + cmd;
    return JSON.stringify({ method: r.m, url: abs(r.u), status: r.s, type: r.ct, request: r.q || undefined, body: r.b }, null, 1);
  }
  if (cmd === 'static') {
    var seen = {}, out = [], srcs = [];
    performance.getEntriesByType('resource').forEach(function (e) { if (e.initiatorType === 'script') srcs.push(e.name); });
    var texts = Array.prototype.map.call(document.scripts, function (s) { return s.src ? '' : s.textContent; });
    srcs.slice(0, 40).forEach(function (u) { try { var x = new XMLHttpRequest(); x.open('GET', u, false); x.send(); if (x.status === 200) texts.push(x.responseText); } catch (e) {} });
    var re = /["'`]((?:https?:\/\/[^"'`\s]*?)?\/(?:api|graphql|gql|v\d+|rest|ajax|rpc|_next\/data|search|xhr)\b[^"'`\s<>{}]{0,160})["'`]/g, m;
    texts.forEach(function (s) { while ((m = re.exec(s))) { var k = m[1]; if (!seen[k] && !/\.(js|css|png|svg|jpg|woff2?)(\?|$)|github\.com|sentry/.test(k)) { seen[k] = 1; out.push(k); } } });
    return (out.slice(0, 150).join('\n') || 'адресов API в скриптах не нашёл') + '\n(' + texts.length + ' скриптов)';
  }
  var f = (cmd || '').toLowerCase(), lines = [];
  var junk = /sentry|metrika|mc\.yandex|google-analytics|googletagmanager|doubleclick|targetads|hybrid\.ai|appsflyer|analytics|anatskytics|tracker|\/collect\b|facebook\.com\/tr|top-fwz|vk\.com\/rtrg/i;
  L.forEach(function (r, i) { if (!f && (junk.test(r.u) || /\.(js|css|png|svg|jpe?g|webp|woff2?)(\?|$)/.test(r.u))) return; if (!f || abs(r.u).toLowerCase().indexOf(f) >= 0) lines.push((i + 1) + ' ' + r.m + ' ' + (r.s || '…') + ' ' + abs(r.u).slice(0, 200) + (r.b ? '  ' + r.b.length + ' симв.' : '')); });
  var old = performance.getEntriesByType('resource').filter(function (e) { return /fetch|xmlhttprequest|beacon|other/.test(e.initiatorType) && (f || !junk.test(e.name)) && (!f || e.name.toLowerCase().indexOf(f) >= 0); });
  var mine = {}; L.forEach(function (r) { mine[abs(r.u)] = 1; });
  old = old.filter(function (e) { return !mine[e.name]; }).map(function (e) { return '- ' + e.initiatorType + ' ' + e.name.slice(0, 200); });
  return (lines.length ? lines.join('\n') : 'перехват стоит, новых запросов пока нет') +
    (old.length ? '\nдо перехвата (только адреса, повтори действие, чтобы увидеть тело):\n' + old.slice(-60).join('\n') : '');
};

function run(argv) {
  const more = argv[argv.length - 1] === '+snap';
  if (more) argv.pop();
  const [op, t, a, b] = argv;
  if (!op || op === 'help') return USAGE;
  const S = Application('Safari');
  if (op === 'tabs') {
    if (!S.running()) return '';
    return S.windows().flatMap(w => (w.tabs() || []).map((x, i) => w.id() + ':' + (i + 1) + ' ' + (x.name() || '') + ' ' + (x.url() || ''))).join('\n');
  }
  if (op === 'shown') {
    // Видна ли вкладка T в своём окне (текущая ли она): снимок окна покажет только текущую.
    const m = /^(\d+):(\d+)$/.exec(t || '');
    if (!m || !S.running()) return 'no';
    try { return S.windows.byId(+m[1]).currentTab.index() === +m[2] ? 'yes' : 'no'; } catch (e) { return 'no'; }
  }
  let at = t;
  // Вкладку можно назвать сайтом: example.com — первая вкладка с этим хостом; https://example.com/… — она же, а нет такой, откроется.
  if (op !== 'open' && at && !/^\d+:\d+$/.test(at) && /^(https?:\/\/)?[\w.-]+\.[a-z]{2,}(\/|$)/i.test(at)) {
    const host = at.replace(/^https?:\/\//, '').split('/')[0].replace(/^www\./, '').toLowerCase();
    const hit = (S.running() ? S.windows() : []).flatMap(w => (w.tabs() || []).map((x, i) => [w.id() + ':' + (i + 1), x.url() || '']))
      .find(([, u]) => { const h = (u.split('/')[2] || '').replace(/^www\./, '').toLowerCase(); return h === host || h.endsWith('.' + host); });
    if (hit) at = hit[0];
    else if (/^https?:/.test(at)) { at = run(['open', at]); const o = /^(\d+):(\d+)$/.exec(at); const tb = S.windows.byId(+o[1]).tabs[+o[2] - 1]; const end = Date.now() + 15000;
      while (Date.now() < end) { try { if (S.doJavaScript('document.readyState', { in: tb }) === 'complete') break; } catch (e) {} delay(0.1); } }
    else throw new Error('нет вкладки с ' + host + '; открой: nvkv safari open https://' + host + '\noutcome: not_done');
  }
  if (op === 'open') {
    if (!/^(https?:|file:|about:|data:)/.test(t || '')) throw new Error('нужен URL');
    // Новая вкладка выбила бы видео из полноэкранного режима.
    const film = w => { try { return S.doJavaScript('(document.fullscreenElement||document.webkitFullscreenElement)?"1":"0"', { in: w.currentTab() }) === '1'; } catch (e) { return false; } };
    const open = S.running() ? S.windows().filter(w => w.tabs.length > 0) : [];
    const w = open.find(w => !film(w));
    if (open.length && !w) throw new Error('во всех окнах Safari полноэкранное видео');
    if (w) { w.tabs.push(S.Tab({ url: t })); at = w.id() + ':' + w.tabs.length; }
    else { S.Document({ url: t }).make(); delay(0.5); at = S.windows[0].id() + ':1'; }
    if (!more) return at;
  }
  const m = /^(\d+):(\d+)$/.exec(at || '');
  if (!m) throw new Error(USAGE);
  const w = S.windows.byId(+m[1]);
  let count = 0;
  try { count = w.tabs.length; } catch (e) { /* окна нет */ }
  if (+m[2] < 1 || +m[2] > count) throw new Error('нет вкладки ' + at + ', смотри nvkv safari tabs');
  const tab = w.tabs[+m[2] - 1];
  const js = c => S.doJavaScript(c, { in: tab });
  // Код страницы шлём один раз на страницу; длина в имени отличает версии.
  const SRC = PAGE.toString(), FN = '__nvkvP' + SRC.length;
  const page = (...x) => {
    const args = '(' + x.map(v => JSON.stringify(v === undefined ? null : v)).join(',') + ')';
    let r = js('window.' + FN + '?' + FN + args + ':"__nvkv0"');
    if (r === '__nvkv0') r = js('(window.' + FN + '=' + SRC + ')' + args);
    if (r === null || r === undefined) throw new Error('страница не ответила');
    if (String(r).startsWith('ERR: ')) throw new Error(String(r).slice(5));
    return r;
  };
  const tryjs = f => { try { return f(); } catch (e) { return null; } };
  const net = c => {
    const r = js('(function(){try{return (' + NET.toString() + ')(' + JSON.stringify(c == null ? '' : String(c)) + ')}catch(e){return "ERR: "+(e&&e.message||e)}})()');
    if (r === null || r === undefined) throw new Error('страница не ответила');
    if (String(r).startsWith('ERR: ')) throw new Error(String(r).slice(5));
    return String(r);
  };
  // Ждём, пока страница загрузится и перестанет меняться.
  // Страница из кэша «назад» приходит со старой меткой, её выдаёт только адрес.
  const settle = (s, left, from, how) => {
    const end = Date.now() + s * 1000;
    from = from || (left && tryjs(() => js('location.href')));
    if (left) while (Date.now() < Math.min(end, left + 4000) && tryjs(() => js('window.__nvkv?location.href:""')) === from) delay(0.02);
    while (Date.now() < end) { if (tryjs(() => page('quiet', how)) === '1') return; delay(0.02); }
  };
  const after = r => {
    if (r === 'ok nav') settle(10, Date.now()); else if (more) { delay(0.1); settle(3); }
    return more ? page('snap', null, 'diff') : r;
  };
  const until = (want, text, s) => {
    const end = Date.now() + (+s || 10) * 1000;
    while (Date.now() < end) { if (tryjs(() => page('has', text)) === want) return 'ok'; delay(0.02); }
    throw new Error((want === '1' ? 'не дождался: ' : 'не исчезло: ') + text);
  };
  const go = (u, how) => {
    if (!/^(https?:|file:|about:|data:)/.test(u || '')) throw new Error('нужен URL');
    const was = tryjs(() => { page('quiet'); return js('location.href'); });
    tab.url = u; settle(15, was ? Date.now() : 0, was, how); return 'ok';
  };
  const upload = (el, path) => {
    ObjC.import('Foundation');
    const d = $.NSData.dataWithContentsOfFile($(path).stringByExpandingTildeInPath);
    if (d.isNil()) throw new Error('нет файла ' + path);
    if (d.length > 8e6) throw new Error('файл больше 8 МБ');
    return page('upload', el, { name: path.split('/').pop(), data: ObjC.unwrap(d.base64EncodedStringWithOptions(0)) });
  };
  if (op === 'open') { settle(15); return at + '\n' + page('snap'); }
  if (op === 'go') { go(a); return more ? page('snap') : 'ok'; }
  if (op === 'back' || op === 'reload') { const was = tryjs(() => { page('quiet'); return js('location.href'); }); const s = Date.now(); js(op === 'back' ? 'history.back()' : 'location.reload()'); settle(10, s, was); return more ? page('snap') : 'ok'; }
  if (op === 'wait') return until('1', a, b);
  if (op === 'gone') return until('0', a, b);
  if (op === 'close') { tab.close(); return 'ok'; }
  if (op === 'js') return String(js(a));
  if (op === 'net') return net(a);
  if (op === 'upload') return after(upload(a, b));
  if (op === 'run') {
    // Действие внутри run само ждёт элемент до 5 секунд.
    const soon = (...x) => {
      const end = Date.now() + 5000;
      for (;;) {
        try { const r = page(...x); if (r === 'ok nav') settle(10, Date.now(), null, 'load'); return r; }
        catch (e) { if (Date.now() > end || !/не нашёл|не ответила/.test(e.message)) throw e; delay(0.03); }
      }
    };
    // Переход ждёт загрузку, действие ждёт свой элемент, а чтение всей страницы ждёт покоя.
    const read = (...x) => { settle(2); return page(...x); };
    const p = { go: u => go(u, 'load'), js: c => js(c), text: n => read('text', n), snap: n => read('snap', n), find: q => read('find', q), count: q => +read('count', q),
      wait: (x, s) => until('1', x, s), gone: (x, s) => until('0', x, s), press: (k, q) => soon('press', k, q), upload: upload,
      sleep: s => delay(s), url: () => tab.url(), has: x => page('has', x) === '1' };
    ['click', 'dblclick', 'hover', 'check', 'uncheck'].forEach(k => { p[k] = q => soon(k, q); });
    ['fill', 'select'].forEach(k => { p[k] = (q, v) => soon(k, q, String(v)); });
    p.scroll = q => page('scroll', q === undefined ? null : String(q));
    p.net = c => net(c);
    // fetch из вкладки с её входом: синхронный XHR, чтобы вернуть ответ этим же вызовом.
    p.fetch = (u, o) => JSON.parse(js('(function(){var o=' + JSON.stringify(o || {}) + ',x=new XMLHttpRequest();x.open(o.method||"GET",' + JSON.stringify(String(u)) +
      ',false);x.withCredentials=true;for(var k in o.headers||{})x.setRequestHeader(k,o.headers[k]);x.send(o.body==null?null:typeof o.body==="string"?o.body:JSON.stringify(o.body));' +
      'var b=x.responseText,j=null;try{j=JSON.parse(b)}catch(e){}return JSON.stringify({status:x.status,json:j,text:j?undefined:b.slice(0,20000)})})()') || '{"status":0,"text":"страница не ответила"}');
    // Сколько действий уже ушло в страницу: ошибка после них значит «могло пройти».
    let done = 0;
    ['go', 'click', 'dblclick', 'press', 'fill', 'select', 'check', 'uncheck', 'upload', 'js'].forEach(k => { const f = p[k]; p[k] = (...x) => { try { const r = f(...x); done++; return r; } catch (e) { if (!PRE.test(e.message)) done++; throw e; } }; });
    let r;
    // Вместе с ошибкой отдаём страницу, чтобы не спрашивать её вторым вызовом.
    try { r = new Function('p', a)(p); }
    catch (e) { throw new Error((e.message || e) + '\noutcome: ' + (done ? 'unknown (до ошибки прошло действий: ' + done + ', проверь страницу до повтора)' : 'not_done') + '\n' + (tryjs(() => page('snap', 40)) || 'страница не ответила')); }
    const out = r === undefined ? '' : typeof r === 'string' ? r : JSON.stringify(r);
    return more ? (out ? out + '\n' : '') + after('ok') : out || 'ok';
  }
  if (!['snap', 'text', 'find', 'errors', 'click', 'dblclick', 'hover', 'fill', 'select', 'check', 'uncheck', 'press', 'scroll'].includes(op)) throw new Error(USAGE);
  if (['find', 'click', 'dblclick', 'hover', 'fill', 'select', 'check', 'uncheck', 'press'].includes(op) && !a) throw new Error(USAGE);
  let r;
  try { r = page(op, a || null, b === undefined ? '' : b); }
  catch (e) {
    const read = ['snap', 'text', 'find', 'errors', 'scroll'].includes(op), before = PRE.test(e.message);
    throw new Error(e.message + '\noutcome: ' + (read || before ? 'not_done' : 'unknown (действие могло пройти, проверь страницу до повтора)'));
  }
  return ['snap', 'text', 'find', 'errors'].includes(op) ? r : after(r);
}
