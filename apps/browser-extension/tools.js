// The tools of the MCP server (apps/browser-mcp), shown in the popup.
// tests/tools.test.mjs checks this list matches the server.
export const TOOLS = [
  ["browser_connect", "connect with this code (when not set in the config)"],
  ["browser_start", "ask you for a tab; you pick one and click Allow"],
  ["browser_navigate", "go to a URL"],
  ["browser_snapshot", "page text and elements, each with its .side locator (no picture)"],
  ["browser_locate", "check a .side locator matches exactly one element"],
  ["browser_click", "click an element"],
  ["browser_type", "type into a field"],
  ["browser_press_key", "press a key"],
  ["browser_evaluate", "run JavaScript in the page"],
  ["browser_cdp", "any DevTools command (beyond the safe ones: Full access)"],
  ["browser_screenshot", "picture of the tab"],
  ["browser_record_start", "start a video of the tab"],
  ["browser_record_stop", "save the video"],
  ["browser_get_recording", "the steps you recorded (Record button)"],
  ["browser_stop", "end the session; the tab stays"],
];

// The one prompt to give an agent; {code} becomes the connection code.
export const PROMPT = "Use my Chrome through Commonshell Browser Link. Add the MCP server `npx -y commonshell-browser-mcp` with env COMMONSHELL_BROWSER_CODE={code}, then open <my site URL>, explore it, and write and run tests for its main flows. I'll click Allow in Chrome.";
