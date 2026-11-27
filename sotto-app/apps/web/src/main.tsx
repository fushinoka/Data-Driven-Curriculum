import "@fontsource-variable/inter";
import "@fontsource-variable/fraunces";
import "@fontsource/jetbrains-mono/400.css";
import "./styles.css";

import { createClient } from "@sotto/client";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

const client = createClient();
if (location.hash.startsWith("#/hud")) {
  document.documentElement.classList.add("hud-root");
  if (location.hash.includes("transparent=1")) document.documentElement.classList.add("hud-transparent");
}
if (client.kind === "mock") console.info("Sotto web: running with the in-browser demo client (no desktop app detected).");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App client={client} />
  </StrictMode>,
);
