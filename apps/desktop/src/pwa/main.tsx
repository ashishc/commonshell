// The phone web app: the phone UI, with the browser standing in for the
// Android shell (shim.ts). Installable (manifest, service worker), and works
// on iPhone and Android.

// First: storage from before the rename is copied before anything reads it.
import { pairCode } from "../legacyStorage";
import "./install";
import { link } from "./shim";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../index.css";
import { PhoneApp } from "../components/PhoneApp";
import { InstallPrompt, captureInstallPrompt } from "./InstallPrompt";
import { setSurface, track } from "./track";
import { watchForUpdates } from "./update";

setSurface("pwa");
captureInstallPrompt();

if ("serviceWorker" in navigator) {
  void navigator.serviceWorker.register("/sw.js").catch(() => {});
}
watchForUpdates();

// A notification tapped while the app is open only changes the address: start
// again there, so it opens what was tapped.
window.addEventListener("hashchange", () => {
  if (/^#(session|assistant)=/.test(location.hash)) location.reload();
});

async function start(): Promise<void> {
  const installed = window.matchMedia("(display-mode: standalone)").matches || (navigator as { standalone?: boolean }).standalone === true;
  track("pwa_opened", { display: installed ? "installed" : "browser" });
  const hash = new URLSearchParams(location.hash.slice(1));
  // A tapped notification opens its session.
  const session = hash.get("session");
  if (session) {
    try {
      localStorage.setItem("cs.phone.active", JSON.stringify(session));
      localStorage.setItem("cs.phone.tab", JSON.stringify("session"));
    } catch {
      /* storage unavailable */
    }
  }
  // Or the assistant, on its card.
  const card = hash.get("assistant");
  if (card) {
    try {
      localStorage.setItem("cs.assistant.card", card);
      localStorage.setItem("cs.phone.tab", "assistant");
    } catch {
      /* storage unavailable */
    }
  }
  // A pairing link (the Mac's code, opened from the phone's camera).
  const code = hash.get("pair");
  if (session || card || code) history.replaceState(null, "", location.pathname);
  // iPhone keeps a home-screen app's storage apart from Safari's, so pairing
  // Safari here would use up the code the home-screen app needs. Keep the code
  // for the pair screen, which offers to copy it or pair in Safari.
  const iphone = /iPhone|iPad|iPod/.test(navigator.userAgent);
  if (code && iphone && !installed) {
    try {
      sessionStorage.setItem("cs.phone.pairCode", pairCode(code));
    } catch {
      /* storage unavailable */
    }
  } else if (code) {
    track("pair_attempted");
    try {
      await link.run("pair", { code: pairCode(code) });
      track("pair_succeeded");
    } catch (e) {
      track("pair_failed");
      alert(e instanceof Error ? e.message : String(e));
    }
  }
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <PhoneApp />
      <InstallPrompt />
    </StrictMode>,
  );
}

void start();
