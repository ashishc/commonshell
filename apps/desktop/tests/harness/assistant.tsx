import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { AssistantPanel } from "../../src/components/AssistantPanel";

const phone = new URLSearchParams(location.search).has("phone");
const watched = (id: string) => (document.body.dataset.session = id);
createRoot(document.getElementById("root")!).render(<AssistantPanel phone={phone} onSession={watched} />);
