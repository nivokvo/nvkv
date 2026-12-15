#!/bin/bash
# Заготовка проверок веб-графа (из графа правок сайта Новиковой, 07.12). Скопируй в <папка графа>/checks/lib.sh,
# в checks/<id>.sh: source "$(dirname "$0")/lib.sh"; base; part …; has …; smoke …; feel …; finish
# Вызов: WT=<папка сайта или worktree> bash checks/<id>.sh. Сайт: index.html, style.css, app.js в корне WT (поправь H/C/J).
GD=${GD:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}
: "${WT:?нужен WT=<папка сайта или worktree>}"
H="$WT/index.html"; C="$WT/style.css"; J="$WT/app.js"
FAIL=0; TMPD=$(mktemp -d)
ok(){ echo "ok   $*"; }
bad(){ echo "FAIL $*"; FAIL=1; }
# part ИМЯ НАЧАЛО КОНЕЦ: кусок index.html от НАЧАЛО до КОНЕЦ -> $TMPD/ИМЯ.html (разметка) и .txt (текст без тегов)
part(){ python3 -I - "$H" "$2" "$3" "$TMPD/$1" <<'PY'
import sys,re,html
s=open(sys.argv[1],encoding='utf-8').read(); a=s.find(sys.argv[2])
if a<0: x=''
else:
    b=s.find(sys.argv[3],a+len(sys.argv[2])); x=s[a:b if b>0 else len(s)]
open(sys.argv[4]+'.html','w',encoding='utf-8').write(x)
t=html.unescape(re.sub(r'<[^>]+>',' ',x)).replace(' ',' ').replace(' ',' ')
t=re.sub(r'\s+',' ',t); t=re.sub(r'\s+([.,!?:;»)])',r'\1',t); t=re.sub(r'([«(])\s+',r'\1',t)
open(sys.argv[4]+'.txt','w',encoding='utf-8').write(t)
PY
[ -s "$TMPD/$1.html" ] || bad "нет куска $1 (начало: $2)"; }
has(){ grep -qF -- "$2" "$TMPD/$1.txt" && ok "$1: есть «$2»" || bad "$1: нет «$2»"; }
hasnt(){ grep -qF -- "$2" "$TMPD/$1.txt" && bad "$1: осталось «$2»" || ok "$1: нет «$2»"; }
cnt(){ local n; n=$(grep -oF -- "$2" "$TMPD/$1.txt" | wc -l | tr -d ' '); [ "$n" -ge "$3" ] && ok "$1: «$2» ×$n" || bad "$1: «$2» ×$n, нужно не меньше $3"; }
hasm(){ grep -qE -- "$2" "$TMPD/$1.html" && ok "$1: разметка $2" || bad "$1: нет разметки $2"; }
hasntm(){ grep -qE -- "$2" "$TMPD/$1.html" && bad "$1: осталась разметка $2" || ok "$1: нет разметки $2"; }
cntm(){ local n; n=$(grep -oE -- "$2" "$TMPD/$1.html" | wc -l | tr -d ' '); [ "$n" = "$3" ] && ok "$1: $2 ×$3" || bad "$1: $2 ×$n, нужно $3"; }
# imgok РЕГЭКСП: файл из index.html по регэкспу есть в WT и не больше 400 КБ
imgok(){ local f; f=$(grep -oE -- "$1" "$H" | head -1)
  if [ -n "$f" ] && [ -f "$WT/$f" ] && [ "$(stat -f%z "$WT/$f")" -le 409600 ]; then ok "фото $f ($(($(stat -f%z "$WT/$f")/1024)) КБ)"; else bad "нет фото по $1 в index.html/на диске или больше 400 КБ"; fi; }
base(){
  node --check "$J" 2>"$TMPD/js.err" && ok "app.js: синтаксис" || bad "app.js: $(head -3 "$TMPD/js.err")"
  python3 -I - "$H" <<'PY' && ok "index.html: теги парные" || bad "index.html: непарные теги"
import sys,re
s=open(sys.argv[1],encoding='utf-8').read()
b=[t for t in ['section','div','figure','ul','ol','li','details','summary','article','nav','dialog','button','a','p','span','footer','header','main','h1','h2','h3'] if len(re.findall(r'<%s[\s>]'%t,s))!=len(re.findall(r'</%s>'%t,s))]
b and print('разбаланс:',b); sys.exit(1 if b else 0)
PY
}
# smoke ИМЯ ПОРТ "СЕЛЕКТОРЫ" ["JS: выражение или промис, вернуть '' если всё хорошо"]
# сервер на WT, вкладка --isolated, 390/768/1440: прокрутка до конца, JS-проверка, снимки блоков в out/shots/ИМЯ/, консоль без ошибок
smoke(){ local ID=$1 P=$2 SELS=$3 JSC=$4 D="$GD/out/shots/$1"; mkdir -p "$D"
  python3 -m http.server "$P" -d "$WT" --bind 127.0.0.1 >/dev/null 2>&1 & local SP=$!
  sleep 1
  local T; T=$(nvkv browser open "http://127.0.0.1:$P/?r=$RANDOM" --isolated 2>/dev/null | tr -d '[:space:]')
  if [ -z "$T" ]; then bad "браузер не открылся"; kill $SP 2>/dev/null; return; fi
  local VP W HH m s f
  for VP in 390x844 768x1024 1440x900; do W=${VP%x*}; HH=${VP#*x}
    nvkv browser viewport "$T" "$W" "$HH" >/dev/null 2>&1; nvkv browser reload "$T" >/dev/null 2>&1; sleep 1.5
    # iPhone не знает -webkit-font-smoothing:antialiased и рисует текст жирнее мака: снимки 390/768 как на телефоне
    [ "$W" = 1440 ] || nvkv browser js "$T" "(()=>{const s=document.createElement('style');s.textContent='*{-webkit-font-smoothing:auto!important}';document.head.append(s)})()" >/dev/null 2>&1
    nvkv browser js "$T" "new Promise(r=>{let y=0;const i=setInterval(()=>{scrollBy(0,500);y+=500;if(y>document.documentElement.scrollHeight){clearInterval(i);setTimeout(()=>{scrollTo(0,0);r(1)},500)}},30)})" >/dev/null 2>&1; sleep 1
    if [ -n "$JSC" ]; then m=$(nvkv browser js "$T" "$JSC" 2>&1 | tr -d '\r')
      case "$m" in ''|'""'|"''"|null|undefined) ok "$W: вид";; *) bad "$W: $m";; esac; fi
    for s in $SELS; do f="$D/$W-$(printf %s "$s" | tr -c 'a-zA-Z0-9' '_').png"
      nvkv browser js "$T" "(e=>{e&&e.scrollIntoView({block:'start'})})(document.querySelector('$s'))" >/dev/null 2>&1; sleep 2.5
      { nvkv browser shot "$T" "$f" >/dev/null 2>&1 && [ -s "$f" ]; } || bad "$W: нет снимка $s"
      nvkv browser js "$T" "scrollBy(0,innerHeight*.85)" >/dev/null 2>&1; sleep 2.5
      nvkv browser shot "$T" "${f%.png}-2.png" >/dev/null 2>&1; done
  done
  local E; E=$(nvkv browser console "$T" 2>/dev/null | grep -i '^error' | head -5)
  [ -z "$E" ] && ok "консоль без ошибок (390/768/1440)" || bad "ошибки в консоли: $E"
  nvkv browser close "$T" >/dev/null 2>&1; kill $SP 2>/dev/null; wait $SP 2>/dev/null; }
# Метрики вида для 4-го аргумента smoke (выражение JS: '' — хорошо, иначе строка с бедой), склеиваются так:
#   smoke hero 8801 "#hero" "[$JS_IMG, $(js_gaps '.tariff')].filter(Boolean).join('; ')"
# Фото: отрисовано не крупнее натурального (мыло) и при object-fit:cover видно не меньше половины кадра.
JS_IMG='[...document.images].filter(i=>i.complete&&i.naturalWidth&&i.getBoundingClientRect().width>120).map(i=>{const r=i.getBoundingClientRect(),k=Math.max(r.width/i.naturalWidth,r.height/i.naturalHeight),v=getComputedStyle(i).objectFit=="cover"?(r.width*r.height)/(i.naturalWidth*i.naturalHeight*k*k):1,n=i.currentSrc.split("/").pop();return (k>1.05?n+" растянуто x"+k.toFixed(1)+" ":"")+(v<.5?n+" видно "+Math.round(v*100)+"% кадра":"")}).filter(Boolean).join("; ")'
# Пустота: в каждой карточке по селектору нет дыры больше 200 px между соседними блоками и до низа карточки.
js_gaps(){ echo "[...document.querySelectorAll('$1')].map((c,ci)=>{const R=c.getBoundingClientRect(),b=[...c.querySelectorAll('h1,h2,h3,h4,p,li,a,button,img,figure')].map(e=>e.getBoundingClientRect()).filter(r=>r.height>0).sort((a,b)=>a.top-b.top);if(!b.length)return '';let g=0,y=b[0].bottom;for(const r of b){g=Math.max(g,r.top-y);y=Math.max(y,r.bottom)}g=Math.max(g,R.bottom-y-48);return g>200?'$1 #'+(ci+1)+': пусто '+Math.round(g)+' px':''}).filter(Boolean).join('; ')"; }
# Счёт по вёрстке — в браузере (querySelectorAll), не grep по разметке: .rq.tall и class="rq" grep считает по-разному.
js_count(){ echo "document.querySelectorAll('$1').length==$2?'':'$1: '+document.querySelectorAll('$1').length+' вместо $2'"; }
# feel ПОРТ [CSS…]: на 1440 настоящим колесом по всей странице и клики в связке по очереди (web-feel: рывки, дёрганье
# скролла, колесо мимо плавной прокрутки). Для integrate и accept; клики — открыть один блок, потом соседний ниже.
feel(){ local P=$1; shift
  python3 -m http.server "$P" -d "$WT" --bind 127.0.0.1 >/dev/null 2>&1 & local SP=$!
  sleep 1
  local T o; T=$(nvkv browser open "http://127.0.0.1:$P/?r=$RANDOM" --isolated 2>/dev/null | tr -d '[:space:]')
  if [ -z "$T" ]; then bad "браузер не открылся"; kill $SP 2>/dev/null; return; fi
  nvkv browser viewport "$T" 1440 900 >/dev/null 2>&1; nvkv browser reload "$T" >/dev/null 2>&1; sleep 2
  o=$("$HOME/bin/web-feel" wheel "$T" 2>&1) && ok "1440: колесо по всей странице" || bad "1440: колесо: $(printf %s "$o" | grep -E 'FAIL|web-feel:' | head -4 | tr '\n' ' ')"
  if [ $# -gt 0 ]; then
    o=$("$HOME/bin/web-feel" clicks "$T" "$@" 2>&1) && ok "1440: клики в связке ($#)" || bad "1440: клики: $(printf %s "$o" | grep -E 'FAIL|web-feel:' | head -4 | tr '\n' ' ')"
  fi
  nvkv browser close "$T" >/dev/null 2>&1; kill $SP 2>/dev/null; wait $SP 2>/dev/null; }
finish(){ rm -rf "$TMPD"; [ $FAIL = 0 ] && echo "ИТОГ: зелёный" || echo "ИТОГ: красный"; exit $FAIL; }