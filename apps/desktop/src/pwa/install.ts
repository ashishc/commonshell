// Imported first by main.tsx: modules read "is this the app?" as they load,
// so the stand-in for the app shell must be in place before any of them.

import { installShim } from "./shim";

installShim();
