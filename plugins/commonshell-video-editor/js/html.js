// HTML scenes: an .html file with CSS animations (@keyframes) is a scene. It is
// laid out at the video's own size (1920×1080 for 16:9) in a hidden, scoped
// copy, and every frame is drawn at an exact time: each animation is paused at
// (its own delay − t), then the page is drawn through an SVG foreignObject. So
// the preview and the MP4 show the same frames. Scripts don't run, and only
// what is inside the file (styles, inline SVG, data: images, system fonts) shows.

import { ASPECTS } from "./model.js";

/** Layout size of an HTML scene for a shape: 1080 on the short side. */
export function htmlSize(aspect) {
  const [w, h] = ASPECTS[aspect] ?? ASPECTS["16:9"];
  const k = 1080 / Math.min(w, h);
  return [Math.round(w * k), Math.round(h * k)];
}

const parseTimes = (s) => s.split(",").map((x) => {
  x = x.trim();
  return x.endsWith("ms") ? parseFloat(x) / 1000 : parseFloat(x) || 0;
});

/** What the file says, without anything that could run or reach out. */
function sanitize(text) {
  const doc = new DOMParser().parseFromString(text, "text/html");
  doc.querySelectorAll("script, noscript, iframe, frame, object, embed, base, meta, link, template").forEach((e) => e.remove());
  for (const el of doc.querySelectorAll("*")) {
    for (const a of [...el.attributes]) {
      if (/^on/i.test(a.name) || /^\s*javascript:/i.test(a.value)) el.removeAttribute(a.name);
    }
  }
  const css = [...doc.querySelectorAll("style")].map((s) => { const t = s.textContent; s.remove(); return t; }).join("\n");
  const bodyStyle = doc.body.getAttribute("style") || "";
  return { css, body: doc.body.innerHTML, bodyStyle, title: doc.title.trim() };
}

/** `html`, `body` and `:root` in the file's CSS mean the scene's own root here. */
const scopeCss = (css) => css.replace(/(^|[\s,>+~}(])(html|body|:root)(?=[\s,.:#\[>+~{)])/g, "$1.cs-root");

const xml = new XMLSerializer();
const cache = new Map(); // "file|WxH" -> Promise<scene>

/**
 * A drawable HTML scene from `url`, laid out at W×H.
 * @returns { width, height, duration (the longest finite animation, or null), title, draw(ctx, t, dw, dh) }
 */
export function htmlScene(url, W, H) {
  const key = `${url}|${W}x${H}`;
  if (!cache.has(key)) {
    const job = load(url, W, H);
    cache.set(key, job);
    job.catch(() => cache.delete(key));
  }
  return cache.get(key);
}

async function load(url, W, H) {
  const res = await fetch(url);
  if (!res.ok) throw new Error("can't read the HTML file");
  const { css, body, bodyStyle, title } = sanitize(await res.text());
  // A hidden, scoped copy: its computed styles tell each animation's own delay.
  const host = document.createElement("div");
  host.setAttribute("aria-hidden", "true");
  host.style.cssText = `position:fixed;left:-100000px;top:0;width:${W}px;height:${H}px;overflow:hidden;pointer-events:none;contain:strict`;
  const shadow = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = `.cs-root{position:relative;width:${W}px;height:${H}px;overflow:hidden;margin:0;background:#fff;color:#000;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif}\n${scopeCss(css)}`;
  const root = document.createElement("div");
  root.className = "cs-root";
  root.setAttribute("style", `${bodyStyle};width:${W}px;height:${H}px`);
  root.innerHTML = body;
  shadow.append(style, root);
  document.body.append(host);
  await Promise.all([...root.querySelectorAll("img")].map((i) => i.decode().catch(() => {})));
  await document.fonts?.ready;
  // Every animated element, with its delays, durations and iteration counts.
  const anims = [];
  let duration = 0;
  let finite = false;
  for (const el of [root, ...root.querySelectorAll("*")]) {
    const cs = getComputedStyle(el);
    if (!cs.animationName || cs.animationName === "none") continue;
    const delays = parseTimes(cs.animationDelay);
    const durs = parseTimes(cs.animationDuration);
    const counts = cs.animationIterationCount.split(",").map((x) => (x.trim() === "infinite" ? Infinity : parseFloat(x) || 1));
    anims.push({ el, delays });
    durs.forEach((d, i) => {
      const end = (delays[i % delays.length] || 0) + d * (counts[i % counts.length] ?? 1);
      if (Number.isFinite(end)) { duration = Math.max(duration, end); finite = true; }
    });
  }
  const pose = (t) => {
    for (const { el, delays } of anims) {
      el.style.setProperty("animation-delay", delays.map((d) => `${(d - t).toFixed(4)}s`).join(","), "important");
      el.style.setProperty("animation-play-state", "paused", "important");
    }
  };
  const draw = async (ctx, t, dw = W, dh = H) => {
    pose(Math.max(0, t));
    const content = xml.serializeToString(style) + xml.serializeToString(root);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}"><foreignObject x="0" y="0" width="${W}" height="${H}"><div xmlns="http://www.w3.org/1999/xhtml">${content}</div></foreignObject></svg>`;
    const img = new Image();
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    await img.decode();
    ctx.drawImage(img, 0, 0, dw, dh);
  };
  return { width: W, height: H, duration: finite ? Math.min(60, duration) : null, title, draw };
}
