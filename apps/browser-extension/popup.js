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
  renderRelay(s?.relay);
}

// ------------------------------------------------------------------ relay

let tabsSet = false;
function showTab(own) {
  $("tab-n0").setAttribute("aria-selected", String(!own));
  $("tab-own").setAttribute("aria-selected", String(own));
  $("panel-n0").hidden = own;
  $("panel-own").hidden = !own;
}

function renderRelay(relay) {
  if (!relay) return;
  const own = relay.mode === "own";
  $("relay-status").textContent = own
    ? `Using your relay ${relay.urls[0] ?? ""}${relay.hasToken ? " (with a token)" : ""}.`
    : "Using n0's public relays.";
  if (!tabsSet) {
    tabsSet = true;
    showTab(own);
    if (own) $("relay-url").value = relay.urls[0] ?? "";
    macCommand();
  }
}

function macCommand() {
  const url = $("relay-url").value.trim() || "https://relay.example.com";
  $("cmd-mac").textContent = `cs relay set ${url} --token <token>`;
}

$("tab-n0").addEventListener("click", () => showTab(false));
$("tab-own").addEventListener("click", () => showTab(true));
$("relay-url").addEventListener("input", macCommand);
for (const b of document.querySelectorAll("button.copy")) {
  b.addEventListener("click", async () => {
    await navigator.clipboard.writeText($(b.dataset.copy).textContent);
    b.textContent = "Copied";
    setTimeout(() => (b.textContent = "Copy"), 1200);
  });
}

$("use-n0").addEventListener("click", async () => {
  const res = await send({ type: "set_relay", mode: "n0" });
  $("relay-status").textContent = res?.ok ? "Using n0's public relays." : `Could not switch: ${res?.error}`;
});

$("own-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("use-own").disabled = true;
  const res = await send({ type: "set_relay", mode: "own", url: $("relay-url").value, token: $("relay-token").value });
  $("use-own").disabled = false;
  $("relay-token").value = "";
  if (!res?.ok) $("relay-status").textContent = `Could not switch: ${res?.error}`;
  else render();
});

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
