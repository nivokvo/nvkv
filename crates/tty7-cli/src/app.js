// In the background the driver presses what lies UNDER a point, not the dialog
// on top of it: it once opened another chat that way.
{
  const click = app.click.bind(app);
  app.click = (t) => {
    if (Array.isArray(t) && !app.pixels) throw new Error('клик по координатам нажимает элемент под диалогом; бери имя или клавишу, либо app.pixels = true, если поверх ничего нет');
    return click(t);
  };
}
// One read of the window serves every press; a name that is missing, doubled or
// stale goes the slow way, which looks it up afresh and waits for it.
app.press = async (...names) => {
  const rows = (s) => {
    const out = {};
    for (const m of (s.tree_markdown || s.text || '').matchAll(/\[(\d+)\] AX(?:Button|Link|CheckBox|RadioButton|MenuButton|PopUpButton) (?:\((.*?)\)|"(.*?)")/g)) {
      const k = m[2] || m[3]; out[k] = k in out ? null : s.snapshot_id + ':' + m[1];
    }
    return out;
  };
  let at = rows(await app.getState({include_screenshot: false}));
  for (const name of names) {
    try {
      if (!at[name]) throw 0;
      await cua.call('click', {element_token: at[name], post_action_wait: 'none'});
    } catch (e) {
      if (e !== 0 && !/stale/.test(String(e.message))) throw e;
      await app.click({role: 'button', name});
      at = rows(await app.getState({include_screenshot: false}));
    }
  }
};
