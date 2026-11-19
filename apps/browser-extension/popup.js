// Toolbar popup: shows the active run, if any, and stops it.

const $ = (id) => document.getElementById(id);

async function render() {
  const res = await chrome.runtime.sendMessage({ type: "status" });
  const r = res?.run;
  $("idle").hidden = !!r;
  $("active").hidden = !r;
  if (r) {
    $("run").textContent = `"${r.run}"`;
    $("tab").textContent = `${r.title || "(untitled)"} (${r.url}), tab ${r.tab}`;
  }
}

$("stop").addEventListener("click", async () => {
  $("stop").disabled = true;
  await chrome.runtime.sendMessage({ type: "stop" });
  $("stop").disabled = false;
  render();
});

render();
