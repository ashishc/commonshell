import { useEffect, useState } from "react";
import { PrimaryButton, Sheet } from "../components/PhoneUi";
import { track } from "./track";

// The web app asks to be installed every time it opens in a browser, until it
// runs from the home screen. Chrome-style browsers hand over an install prompt,
// which is kept from the first moment the page loads so it is not missed. iPhone
// has no such prompt, so the popup shows how to add the app by hand.

type InstallEvent = Event & { prompt: () => Promise<void>; userChoice: Promise<{ outcome: string }> };

let deferred: InstallEvent | null = null;

/** Keep the browser's install prompt. Call once, before the app renders. */
export function captureInstallPrompt(): void {
  window.addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    deferred = e as InstallEvent;
    window.dispatchEvent(new Event("pf-install-ready"));
  });
}

const isInstalled = (): boolean =>
  window.matchMedia("(display-mode: standalone)").matches || (navigator as { standalone?: boolean }).standalone === true;

const isIphone = (): boolean => /iPhone|iPad|iPod/.test(navigator.userAgent);

/** The install popup: shown each time the page opens in a browser, not on the home screen. */
export function InstallPrompt(): React.JSX.Element | null {
  const [open, setOpen] = useState(() => !isInstalled());
  const [ready, setReady] = useState(() => deferred !== null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open) track("install_prompt_shown", { platform: isIphone() ? "iphone" : "other" });
  }, [open]);

  useEffect(() => {
    const onReady = () => setReady(true);
    const onInstalled = () => setOpen(false);
    window.addEventListener("pf-install-ready", onReady);
    window.addEventListener("appinstalled", onInstalled);
    return () => {
      window.removeEventListener("pf-install-ready", onReady);
      window.removeEventListener("appinstalled", onInstalled);
    };
  }, []);

  if (!open || isInstalled()) return null;

  const install = async () => {
    const prompt = deferred;
    if (!prompt) return;
    setBusy(true);
    try {
      await prompt.prompt();
      const choice = await prompt.userChoice;
      if (choice.outcome === "accepted") {
        track("install_accepted");
        setOpen(false);
      }
    } finally {
      deferred = null;
      setReady(false);
      setBusy(false);
    }
  };

  return (
    <Sheet
      title="Install Commonshell"
      onClose={() => setOpen(false)}
      footer={
        ready ? (
          <PrimaryButton testid="install-app" disabled={busy} onClick={() => void install()}>
            {busy ? "Installing…" : "Install app"}
          </PrimaryButton>
        ) : undefined
      }
    >
      <div data-testid="install-prompt" className="flex flex-col gap-4 pb-2 text-[length:calc(15px*var(--pf-text,1))] leading-relaxed text-dim">
        <p>Install Commonshell to open it from your home screen, full screen, like any other app.</p>
        {!ready && (
          <p data-testid="install-steps" className="rounded-xl bg-raised px-4 py-3 text-[length:calc(14px*var(--pf-text,1))] text-fg">
            {isIphone()
              ? "Tap Share, then Add to Home Screen. Open Commonshell from the home screen to pair your Mac."
              : "Open your browser's menu and choose Install app, or Add to Home screen."}
          </p>
        )}
        <button
          type="button"
          data-testid="install-dismiss"
          onClick={() => setOpen(false)}
          className="self-center py-1 text-[length:calc(14px*var(--pf-text,1))] font-medium text-subtle active:text-fg"
        >
          Not now
        </button>
      </div>
    </Sheet>
  );
}
