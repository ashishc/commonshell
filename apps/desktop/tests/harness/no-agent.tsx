import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { NoAgentBanner } from "../../src/components/NoAgentBanner";

const onSetUp = () => {
  document.body.dataset.setup = String(Number(document.body.dataset.setup ?? 0) + 1);
};
createRoot(document.getElementById("root")!).render(<NoAgentBanner claudePath={null} onSetUp={onSetUp} />);
