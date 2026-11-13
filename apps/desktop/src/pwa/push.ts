// Web push from the Mac: once notifications are allowed, the browser
// subscribes with the picked Mac's key and hands the subscription to that Mac
// over the link (`push_subscribe`). A browser holds one subscription per app,
// so only the picked Mac sends; picking another moves it there.

import type { Link } from "./link";

function bytes(base64url: string): Uint8Array<ArrayBuffer> {
  const b64 = base64url.replace(/-/g, "+").replace(/_/g, "/");
  const raw = atob(b64 + "=".repeat((4 - (b64.length % 4)) % 4));
  return Uint8Array.from(raw, (c) => c.charCodeAt(0));
}

function same(a: ArrayBuffer | null, b: Uint8Array): boolean {
  if (!a || a.byteLength !== b.byteLength) return false;
  const x = new Uint8Array(a);
  return x.every((v, i) => v === b[i]);
}

/** Subscribe (or move the subscription) to the picked Mac. True when pushes will come. */
export async function subscribePush(link: Link): Promise<boolean> {
  if (!("serviceWorker" in navigator) || !("PushManager" in window) || Notification.permission !== "granted") return false;
  const reg = await navigator.serviceWorker.ready;
  const { key } = (await link.run("push_key", {})) as { key: string };
  const serverKey = bytes(key);
  let sub = await reg.pushManager.getSubscription();
  if (sub && !same(sub.options.applicationServerKey, serverKey)) {
    await sub.unsubscribe();
    sub = null;
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: serverKey });
  await link.run("push_subscribe", { subscription: sub.toJSON() });
  return true;
}
