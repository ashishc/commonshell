// First: storage from before the rename is copied before anything reads it.
import "./legacyStorage";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { MicrobrowserWindow } from "./components/Microbrowser";
import { applyTheme } from "./theme";
import "./index.css";

// Until the saved setting loads, use the last theme seen (no flash on start).
let cached: string | null = null;
try {
  cached = localStorage.getItem("cs.theme");
} catch {
  // private storage unavailable
}
// With nothing cached, index.html already painted the system theme, and the
// window keeps the theme the app set from the saved setting.
if (cached === "light" || cached === "dark" || cached === "system") applyTheme(cached);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {location.hash === "#microbrowser" ? <MicrobrowserWindow /> : <App />}
  </StrictMode>,
);
