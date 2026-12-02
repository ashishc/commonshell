// Record: the person shows the agent how, by doing it in the allowed tab.
// The page script below reports clicks, typing, selects and Enter as
// Selenium IDE commands (the .side format Commonshell runs) through a
// DevTools binding; the agent reads them with browser_get_recording.

export const BINDING = "__csRecord";

// Runs in the page (each new document too). Never sends password values.
function recorder() {
  if (window.__csRecorder) return;
  window.__csRecorder = true;
  const send = (command, target, value = "") => {
    if (window.__csRecordOff || typeof window.__csRecord !== "function") return;
    try { window.__csRecord(JSON.stringify({ command, target, value })); } catch {}
  };
  const css = (s) => (window.CSS && CSS.escape ? CSS.escape(s) : s);
  const unique = (sel) => { try { return document.querySelectorAll(sel).length === 1; } catch { return false; } };
  const text = (e) => (e.innerText || e.value || "").trim().replace(/\s+/g, " ");
  const quote = (s) => (s.includes("'") ? `"${s}"` : `'${s}'`);
  function locate(e) {
    if (e.id && !/\d{3,}|^[0-9]/.test(e.id) && unique(`#${css(e.id)}`)) return `id=${e.id}`;
    const name = e.getAttribute("name");
    if (name && unique(`${e.tagName.toLowerCase()}[name="${name.replace(/"/g, '\\"')}"]`)) return `name=${name}`;
    const t = text(e);
    if (e.tagName === "A" && t && t.length <= 60) return `linkText=${t}`;
    if (e.tagName === "BUTTON" && t && t.length <= 60 && !t.includes("'") ) return `xpath=//button[normalize-space()=${quote(t)}]`;
    for (const a of ["data-testid", "data-test", "aria-label", "placeholder"]) {
      const v = e.getAttribute(a);
      const sel = v && `${e.tagName.toLowerCase()}[${a}="${v.replace(/"/g, '\\"')}"]`;
      if (sel && unique(sel)) return `css=${sel}`;
    }
    const path = [];
    for (let n = e; n && n.nodeType === 1 && n !== document.documentElement; n = n.parentElement) {
      if (n.id && unique(`#${css(n.id)}`)) { path.unshift(`#${css(n.id)}`); break; }
      let i = 1;
      for (let s = n.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === n.tagName) i++;
      path.unshift(`${n.tagName.toLowerCase()}:nth-of-type(${i})`);
    }
    return `css=${path.join(" > ")}`;
  }
  const typing = (e) => e.isContentEditable || e.tagName === "TEXTAREA" || (e.tagName === "INPUT" && !/^(checkbox|radio|button|submit|reset|file|image|range|color)$/i.test(e.type));
  const clickable = 'a,button,input,select,textarea,label,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[onclick]';
  addEventListener("click", (ev) => {
    const e = ev.target instanceof Element ? (ev.target.closest(clickable) || ev.target) : null;
    if (!e || typing(e) || e.tagName === "SELECT" || e.tagName === "OPTION") return;
    send("click", locate(e));
  }, true);
  addEventListener("change", (ev) => {
    const e = ev.target;
    if (!(e instanceof Element)) return;
    if (e.tagName === "SELECT") send("select", locate(e), `label=${e.selectedOptions[0]?.text.trim() ?? ""}`);
    else if (typing(e)) send("type", locate(e), e.type === "password" ? "${PASSWORD}" : e.value);
  }, true);
  addEventListener("keydown", (ev) => {
    const e = ev.target;
    if (ev.key !== "Enter" || !(e instanceof Element) || !typing(e) || e.tagName === "TEXTAREA") return;
    if (e.type !== "password") send("type", locate(e), e.value);
    send("sendKeys", locate(e), "${KEY_ENTER}");
  }, true);
}

export const RECORDER = `(${recorder})()`;
export const RECORDER_OFF = "window.__csRecordOff = true";
export const RECORDER_ON = "window.__csRecordOff = false";

// Add a step, merging what Selenium IDE would: typing into the same field
// again replaces the earlier value; the same step twice in a row is once.
export function addStep(steps, step) {
  const last = steps[steps.length - 1];
  if (last && last.command === step.command && last.target === step.target && (step.command === "type" || last.value === step.value)) {
    last.value = step.value;
    return steps;
  }
  // Enter right after typing the same text: drop the repeat type.
  if (step.command === "type" && last?.command === "sendKeys" && last.target === step.target) {
    const before = steps[steps.length - 2];
    if (before?.command === "type" && before.target === step.target && before.value === step.value) return steps;
  }
  steps.push({ command: String(step.command), target: String(step.target), value: String(step.value ?? "") });
  if (steps.length > 500) steps.shift();
  return steps;
}

// The recording as a .side project Commonshell (cs test --side) runs.
export function toSide(rec, name = "Recorded") {
  const url = rec.url ?? "";
  let origin = "", path = url;
  try { const u = new URL(url); origin = u.origin; path = u.pathname + u.search + u.hash; } catch {}
  return {
    version: "2.0",
    name,
    url: origin,
    tests: [{ name, commands: [{ command: "open", target: path || "/", value: "" }, ...rec.steps] }],
  };
}
