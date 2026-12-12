import { isFatal } from "./fatal";

// A failure before React draws would leave a blank window: show it instead.
const report = (what: string): void => {
  const pre = document.createElement("pre");
  pre.className = "fatal";
  pre.textContent = what;
  document.body.prepend(pre);
};
window.addEventListener("error", (e) => {
  if (isFatal(e.message)) report(`${e.message}\n${e.filename}:${e.lineno}`);
});
window.addEventListener("unhandledrejection", (e) => {
  report(String(e.reason));
});

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@xyflow/react/dist/base.css";
import "./styles.css";
import { App } from "./App";

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root element");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
