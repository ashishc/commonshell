import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { PhonePairing } from "../../src/components/PhonePairing";

createRoot(document.getElementById("root")!).render(
  <PhonePairing
    webUrl="https://app.commonshell.com"
    onWebUrl={() => {}}
    keepAwake={false}
    onKeepAwake={() => {}}
    openAtLogin={false}
    onOpenAtLogin={() => {}}
  />,
);
