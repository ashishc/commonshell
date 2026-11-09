import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { TeamPanel } from "../../src/components/TeamPanel";

createRoot(document.getElementById("root")!).render(<TeamPanel />);
