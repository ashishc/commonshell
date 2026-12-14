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
  ["browser_press_key", "press a key"],
  ["browser_evaluate", "run JavaScript in the page"],
  ["browser_cdp", "any DevTools command in the tab"],
  ["browser_screenshot", "picture of the tab"],
  ["browser_record_start", "start a video of the tab"],
  ["browser_record_stop", "save the video"],
  ["browser_get_recording", "the steps you recorded (Record button)"],
  ["browser_stop", "end the session; the tab stays"],
];

// The one prompt to give an agent; {code} becomes the connection code.
export const PROMPT = "Use my Chrome through Commonshell Browser Link from a JavaScript script (Node 22+). I saved its client as ~/Downloads/commonshell-browser.mjs (ask me if it isn't there): `import { mcp } from \"<that path>\"; const b = await mcp(\"{code}\");`. Get the MCP tools and their inputs with `await b.tools()`, and perform each step with `await b.call(name, args)` (start with browser_start). Open <my site URL>, explore it, and write and run tests for its main flows.";
