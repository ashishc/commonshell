// Scanning the Mac's pairing QR code in the web app: the camera full screen,
// read with the browser's barcode detector where there is one (Android
// Chrome), else jsQR (iPhone Safari). Resolves with the code, or rejects when
// cancelled or the camera can't be used.

import jsQR from "jsqr";

interface Detector {
  detect(source: CanvasImageSource): Promise<{ rawValue: string }[]>;
}

declare global {
  interface Window {
    BarcodeDetector?: new (opts: { formats: string[] }) => Detector;
  }
}

export function scanQr(): Promise<string> {
  return new Promise((resolve, reject) => {
    const overlay = document.createElement("div");
    overlay.setAttribute("data-testid", "pwa-scanner");
    overlay.style.cssText = "position:fixed;inset:0;z-index:100;background:#000;display:flex;flex-direction:column";
    const video = document.createElement("video");
    video.setAttribute("playsinline", "");
    video.muted = true;
    video.style.cssText = "flex:1;min-height:0;width:100%;object-fit:cover";
    const bar = document.createElement("div");
    bar.style.cssText =
      "display:flex;align-items:center;justify-content:space-between;gap:12px;padding:16px 20px calc(16px + env(safe-area-inset-bottom));color:#fff;font:15px -apple-system,system-ui,sans-serif";
    const hint = document.createElement("span");
    hint.textContent = "Point at the code on your Mac";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.style.cssText = "background:rgba(255,255,255,.18);color:#fff;border:0;border-radius:10px;padding:10px 16px;font:inherit";
    bar.append(hint, cancel);
    overlay.append(video, bar);
    document.body.append(overlay);

    let stream: MediaStream | null = null;
    let done = false;
    const finish = (value: string | null, error?: unknown) => {
      if (done) return;
      done = true;
      stream?.getTracks().forEach((t) => t.stop());
      overlay.remove();
      if (value !== null) resolve(value);
      else reject(error ?? new Error("cancelled"));
    };
    cancel.onclick = () => finish(null);

    const canvas = document.createElement("canvas");
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    const detector = window.BarcodeDetector ? new window.BarcodeDetector({ formats: ["qr_code"] }) : null;

    const tick = async () => {
      if (done) return;
      if (video.readyState >= 2 && video.videoWidth) {
        try {
          if (detector) {
            const found = await detector.detect(video);
            if (found[0]?.rawValue) return finish(found[0].rawValue);
          } else if (ctx) {
            // Decode a centred square, scaled down: fast enough on a phone.
            const side = Math.min(video.videoWidth, video.videoHeight);
            const size = Math.min(side, 720);
            canvas.width = canvas.height = size;
            ctx.drawImage(video, (video.videoWidth - side) / 2, (video.videoHeight - side) / 2, side, side, 0, 0, size, size);
            const code = jsQR(ctx.getImageData(0, 0, size, size).data, size, size, { inversionAttempts: "dontInvert" });
            if (code?.data) return finish(code.data);
          }
        } catch {
          /* a frame that couldn't be read; try the next */
        }
      }
      requestAnimationFrame(() => void tick());
    };

    navigator.mediaDevices
      ?.getUserMedia({ video: { facingMode: "environment" }, audio: false })
      .then(async (s) => {
        stream = s;
        if (done) return s.getTracks().forEach((t) => t.stop());
        video.srcObject = s;
        await video.play();
        void tick();
      })
      .catch((e) =>
        finish(
          null,
          new Error(
            String(e).includes("NotAllowed")
              ? "Commonshell needs the camera to scan the code. Allow it in the browser's settings, or paste the code below."
              : "The camera isn't available. Paste the code below instead.",
          ),
        ),
      ) ?? finish(null, new Error("The camera isn't available. Paste the code below instead."));
  });
}
