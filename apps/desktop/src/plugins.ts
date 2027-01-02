// Plugins: optional add-ons (such as the Video Editor). They open as a panel in the
// main window (or in their own window). See `cs_core::plugins` and the desktop's `plugins.rs`.

import { useCallback, useEffect, useState } from "react";
import { currentTheme, onThemeChange } from "./theme";

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  description: string;
  /** The installed version, or null. */
  installed: string | null;
  inCatalog: boolean;
  update: boolean;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const pluginsApi = {
  list: () => call<PluginInfo[]>("plugins_list"),
  install: (source: string) => call<unknown>("plugin_install", { source }),
  remove: (id: string, purge = false) => call<void>("plugin_remove", { id, purge }),
  /** In its own window. */
  open: (id: string) => call<void>("plugin_open", { id, theme: currentTheme() }),
  /** As a panel at `bounds` in the main window: "panel", or "window" when it's open in its own window. */
  embed: (id: string, bounds: PanelBounds, take = false) =>
    call<"panel" | "window">("plugin_embed", { id, theme: currentTheme(), bounds, take }),
  hide: (id: string) => call<void>("plugin_embed_hide", { id }),
  close: (id: string) => call<void>("plugin_embed_close", { id }),
};

export interface PanelBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

const SHOW = "cs-show-plugin";

/** Show a plugin inside Commonshell (the main window shows it as a view). */
export function showPlugin(id: string): void {
  window.dispatchEvent(new CustomEvent(SHOW, { detail: id }));
}

/** Calls `fn` with the plugin id whenever something asks to show a plugin. */
export function onShowPlugin(fn: (id: string) => void): () => void {
  const h = (e: Event) => fn((e as CustomEvent<string>).detail);
  window.addEventListener(SHOW, h);
  return () => window.removeEventListener(SHOW, h);
}

const listeners = new Set<() => void>();

/** The catalog and installed plugins; `reload` refreshes every user of the hook. */
export function usePlugins(): { plugins: PluginInfo[]; reload: () => void } {
  const [plugins, setPlugins] = useState<PluginInfo[]>([]);
  const load = useCallback(() => {
    pluginsApi
      .list()
      .then(setPlugins)
      .catch(() => setPlugins([])); // not in the desktop app
  }, []);
  useEffect(() => {
    load();
    listeners.add(load);
    return () => void listeners.delete(load);
  }, [load]);
  return { plugins, reload: () => listeners.forEach((l) => l()) };
}

// Open plugins follow the app's theme as it changes (light, dark, or the system's).
onThemeChange((theme) => void call<void>("plugin_theme", { theme }).catch(() => {}));
