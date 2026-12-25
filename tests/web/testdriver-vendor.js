// Clicks and keys that tests ask for, carried out by `coggg --web-tests`.
(function () {
  const queue = [];
  const waiting = new Map();
  let number = 0;
  self.__cogggTake = () => queue.splice(0).join("\n");
  self.__cogggDone = (id) => {
    waiting.get(id)?.();
    waiting.delete(id);
  };
  const ask = (steps) =>
    new Promise((resolve) => {
      const id = ++number;
      waiting.set(id, resolve);
      steps.forEach((s, i) => queue.push((i === steps.length - 1 ? id : "") + "\t" + s));
      if (!steps.length) resolve();
    });
  const names = {
    "\uE003": "Backspace", "\uE004": "Tab", "\uE006": "Enter", "\uE007": "Enter",
    "\uE00C": "Escape", "\uE00D": " ", "\uE010": "End", "\uE011": "Home",
    "\uE012": "Left", "\uE013": "Up", "\uE014": "Right", "\uE015": "Down",
    "\uE017": "Delete",
  };
  const isShift = (k) => k === "\uE008" || k === "\uE050";
  const keys = (text) => {
    let shift = false;
    const out = [];
    for (const k of text) {
      if (isShift(k)) shift = !shift;
      else out.push("key\t" + (shift && names[k] ? "Shift+" : "") + (names[k] ?? k));
    }
    return out;
  };
  const t = window.test_driver_internal;
  t.in_automation = true;
  t.click = (element, at) => ask([`move\t${at.x},${at.y}`, "down\t", "up\t"]);
  t.send_keys = (element, text) => {
    element.focus?.();
    return ask(keys(text));
  };
  t.action_sequence = (sources) => {
    const steps = [];
    const most = Math.max(0, ...sources.map((s) => s.actions.length));
    let shift = false;
    for (let i = 0; i < most; i++) {
      for (const s of sources) {
        const a = s.actions[i];
        if (!a) continue;
        if (a.type === "pointerMove") {
          let { x, y } = a;
          if (a.origin && a.origin.getBoundingClientRect) {
            const r = a.origin.getBoundingClientRect();
            x += r.x + r.width / 2;
            y += r.y + r.height / 2;
          }
          steps.push(`move\t${x},${y}`);
        } else if (a.type === "pointerDown") steps.push("down\t");
        else if (a.type === "pointerUp") steps.push("up\t");
        else if (a.type === "keyDown" && isShift(a.value)) shift = true;
        else if (a.type === "keyUp" && isShift(a.value)) shift = false;
        else if (a.type === "keyDown") {
          steps.push("key\t" + (shift && names[a.value] ? "Shift+" : "") + (names[a.value] ?? a.value));
        }
      }
    }
    return ask(steps);
  };
})();
