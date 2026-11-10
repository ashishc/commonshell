import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { PhoneApp } from "../../src/components/PhoneApp";

createRoot(document.getElementById("root")!).render(<PhoneApp />);
