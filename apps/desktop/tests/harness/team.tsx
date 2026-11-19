import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { PhoneTeam } from "../../src/components/PhoneTeam";
import { TeamPanel } from "../../src/components/TeamPanel";

// ?phone=1: the phone's Team screen (PhoneTeam), in a `width` column (default 390).
const params = new URLSearchParams(location.search);
const root = document.getElementById("root")!;
if (params.get("phone") === "1") {
  root.style.cssText = `width:${Number(params.get("width") ?? 390)}px;max-width:none;padding:0;margin:0`;
  createRoot(root).render(<PhoneTeam />);
} else {
  createRoot(root).render(<TeamPanel />);
}
