import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { SetupCard } from "../../src/components/SetupCard";

createRoot(document.getElementById("root")!).render(<SetupCard claudePath={null} />);
