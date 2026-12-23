export interface Tab {
  /** The Chrome tab id in the browser. */
  tab: number;
  /** Any Chrome DevTools Protocol command in the tab. */
  cdp(method: string, params?: Record<string, unknown>): Promise<any>;
  /** Goes to url and waits until it has loaded (redirects included). */
  navigate(url: string, opts?: { timeout?: number }): Promise<{ url: string; title?: string }>;
  /** Until the tab has loaded a page (after a click or location.reload()). */
  waitLoad(opts?: { before?: string | null; timeout?: number }): Promise<{ url: string; title: string; status: string; timedOut: boolean }>;
  /** Runs JavaScript in the page and returns its value. */
  evaluate(expression: string): Promise<any>;
  /** A PNG of the tab, base64. */
  screenshot(): Promise<string>;
  info(): Promise<any>;
  /** Ends the session; the tab stays open. */
  stop(): Promise<any>;
}

export interface Browser {
  /** The browser's name, as its popup shows it. */
  name: string;
  /** Starts a session in a new tab, or the active one with { tab: "active" }. */
  start(runName?: string, opts?: { tab?: "new" | "active"; urlContains?: string }): Promise<Tab>;
  close(): void;
}

/** Dials the browser that shows `code` (csb1.…, from the extension's popup). */
export function connect(code?: string, opts?: { name?: string }): Promise<Browser>;

export interface McpTool { name: string; description: string; inputSchema: Record<string, unknown>; }

export interface McpBrowser {
  /** The MCP tools: names, descriptions and input schemas. */
  tools(): Promise<McpTool[]>;
  /** Performs a tool. Returns its JSON (or text), or {image, text} for a screenshot. */
  call(tool: string, args?: Record<string, unknown>): Promise<any>;
  close(): void;
}

/** The same tools an MCP agent gets, from a script (runs commonshell-browser-mcp). */
export function mcp(code?: string, opts?: { name?: string; server?: string }): Promise<McpBrowser>;
