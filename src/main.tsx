import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { applyTheme, startGlass, useUIStore } from "@/stores/uiStore";
import "./styles/globals.css";

// Apply theme and transparency BEFORE first render, not in an effect, or each launch flashes the
// wrong theme opaque.
// `getState()` is safe: `persist` rehydrates synchronously at import. This also corrects the dark
// boot default.
applyTheme(useUIStore.getState().theme);

// The window boots OPAQUE (`lib.rs`) and turns glass only once painted (gotcha #59). Two frames:
// one often fires early enough to flash.
requestAnimationFrame(() => requestAnimationFrame(startGlass));

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
