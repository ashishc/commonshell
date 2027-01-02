// The toolbar icon while an agent has a tab: it pulses amber, with a USE badge
// and "In use by ..." on hover. Nothing blinks on the page itself.

const TITLE = "Commonshell Browser Link";
const PATHS = { 16: "icons/icon-16.png", 32: "icons/icon-32.png" };
const FRAMES = 8;
export const FRAME_MS = 180; // about 1.4 s a pulse

let timer = null;
let turn = 0; // the latest inUse call: an older one still loading stops
let frames = null;

// One frame per step of the pulse, as setIcon's imageData: {16, 32}.
async function draw() {
  const out = Array.from({ length: FRAMES }, () => ({}));
  for (const size of [16, 32]) {
    const img = await createImageBitmap(await (await fetch(chrome.runtime.getURL(PATHS[size]))).blob());
    const ctx = new OffscreenCanvas(size, size).getContext("2d", { willReadFrequently: true });
    const line = size / 8;
    for (let i = 0; i < FRAMES; i++) {
      const glow = (1 + Math.cos((2 * Math.PI * i) / FRAMES)) / 2; // 1 to 0 and back
      ctx.clearRect(0, 0, size, size);
      ctx.drawImage(img, 0, 0, size, size);
      ctx.fillStyle = ctx.strokeStyle = "#ffb300";
      ctx.beginPath();
      ctx.roundRect(line / 2, line / 2, size - line, size - line, size / 5);
      ctx.globalAlpha = 0.45 * glow;
      ctx.fill();
      ctx.globalAlpha = glow;
      ctx.lineWidth = line;
      ctx.stroke();
      ctx.globalAlpha = 1;
      out[i][size] = ctx.getImageData(0, 0, size, size);
    }
  }
  return out;
}

// from: who uses the browser, or null when nobody does. Chrome cuts badges at
// 23px, so "In use" doesn't fit: the badge says USE and the tooltip the rest.
export async function inUse(from) {
  const mine = ++turn;
  clearInterval(timer);
  timer = null;
  chrome.action.setBadgeText({ text: from ? "USE" : "" });
  chrome.action.setBadgeBackgroundColor({ color: "#b97f05" });
  chrome.action.setTitle({ title: from ? `In use by ${from}` : TITLE });
  if (!from) return chrome.action.setIcon({ path: PATHS });
  try { frames ??= await draw(); } catch { return; } // the badge still says it
  if (mine !== turn) return;
  let i = 0;
  timer = setInterval(() => chrome.action.setIcon({ imageData: frames[i++ % FRAMES] }).catch(() => {}), FRAME_MS);
}
