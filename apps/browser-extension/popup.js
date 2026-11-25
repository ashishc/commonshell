// Toolbar popup: pair with a Mac, see paired Macs, stop the running test.

const $ = (id) => document.getElementById(id);
const send = (msg) => chrome.runtime.sendMessage(msg).catch((e) => ({ ok: false, error: String(e) }));

async function render() {
  const s = await send({ type: "status" });
  $("active").hidden = !s?.run;
  if (s?.run) {
    $("run").textContent = `"${s.run.run}"`;
    $("run-mac").textContent = s.run.mac;
  }
  $("macs").textContent = "";
  for (const m of s?.macs ?? []) {
    const li = document.createElement("li");
    li.innerHTML = `<span></span><span class="muted"></span><button>Remove</button>`;
    li.children[0].textContent = m.name;
    li.children[1].textContent = m.online ? "online" : "offline";
    li.children[1].className = m.online ? "state-online" : "state-offline";
    li.children[2].addEventListener("click", async () => { await send({ type: "unpair", id: m.id }); render(); });
    $("macs").append(li);
  }
}

$("stop").addEventListener("click", async () => { await send({ type: "stop" }); render(); });

$("pair-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("pair").disabled = true;
  $("pair-status").textContent = "Pairing…";
  const res = await send({ type: "pair", code: $("pair-code").value });
  $("pair").disabled = false;
  $("pair-status").textContent = res?.ok ? `Paired with "${res.name}".` : `Could not pair: ${res?.error}`;
  if (res?.ok) $("pair-code").value = "";
  render();
});

render();
setInterval(render, 2000);
