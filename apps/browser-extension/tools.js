// The tools of the MCP server (apps/browser-mcp), shown in the popup.
// tests/tools.test.mjs checks this list matches the server.
export const TOOLS = [
  ["browser_connect", "connect with this code (when not set in the config)"],
  ["browser_start", "start a session in a new tab (or your active one)"],
  ["browser_navigate", "go to a URL"],
  ["browser_snapshot", "page text and elements, each with its .side locator (no picture)"],
  ["browser_locate", "check a .side locator matches exactly one element"],
  ["browser_click", "click an element"],
  ["browser_type", "type into a field"],
  ["browser_select", "pick an option of a dropdown"],
  ["browser_hover", "point at an element (menus, tooltips)"],
  ["browser_upload", "put files in a file field"],
  ["browser_handle_dialog", "answer an alert, confirm or prompt"],
  ["browser_wait", "wait for a text, element or URL"],
  ["browser_tabs", "tabs that the page opened: list, switch"],
  ["browser_console", "console errors and warnings"],
  ["browser_network", "requests, with status and time"],
  ["browser_resize", "phone or other screen size"],
  ["browser_press_key", "press a key"],
  ["browser_evaluate", "run JavaScript in the page"],
  ["browser_cdp", "any DevTools command in the tab"],
  ["browser_screenshot", "picture of the tab"],
  ["browser_record_start", "start a video of the tab"],
  ["browser_record_stop", "save the video"],
  ["browser_get_recording", "the steps you recorded (Record button)"],
  ["browser_stop", "end the session; the tab stays"],
  ["browser_help", "the full guide for agents: how to work here, and when to ask you"],
];

// What the person wants done: the last part of the prompt. `what` is what they
// typed (a site, a task, …); without it the agent asks.
export const TASKS = {
  test: { label: "Test my site", hint: "Your site's URL, and what to test", ask: (w) => `${w ? `Open my site: ${w}\nExplore it` : "Ask me for my site's URL, open it, explore it"}, and write and run tests for its main flows.` },
  task: { label: "Do something for me", hint: "What to do, and on which site", ask: (w) => (w ? `Do this in my browser: ${w}` : "Ask me what to do in my browser, then do it.") },
  open: { label: "Work in a tab I have open", hint: "Part of its URL, and what to do there", ask: (w) => `Work in a tab I already have open, not a new one (browser_start with urlContains, or tab: "active"). ${w ? `The tab and the task: ${w}` : "Ask me which tab, and what to do there."}` },
  bug: { label: "Find and fix a bug", hint: "The page, what happens, what should happen", ask: (w) => `${w ? `Reproduce this bug in my browser: ${w}\nFind` : "Ask me about the bug, reproduce it in my browser, find"} its cause, fix it in the code, and show me that it works now.` },
  record: { label: "Learn from my recording", hint: "The page to start on", ask: (w) => `I'll show you the steps. Start a session${w ? ` on ${w}` : " (ask me on which page)"} and tell me when the tab is open. I'll press Record in the Browser Link popup and do them; when I say I'm done, read them with browser_get_recording, repeat them yourself, and save them as a test.` },
};

// The one prompt to give an agent. The full guide comes from browser_help.
export function promptFor(code, task = "test", what = "") {
  return `${(TASKS[task] ?? TASKS.test).ask(String(what).trim())}

Use my Chrome for this, through Commonshell Browser Link, from a JavaScript script (Node 22+). I saved its client as ~/Downloads/commonshell-browser.mjs (ask me if it isn't there): \`import { mcp } from "<that path>"; const b = await mcp("${code}");\`. First read the guide with \`await b.call("browser_help")\` and follow it. Get the tools and their inputs with \`await b.tools()\`, and perform each step with \`await b.call(name, args)\` (start with browser_start). Keep the code private.`;
}
