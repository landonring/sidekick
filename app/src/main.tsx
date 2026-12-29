import React from "react";
import { createRoot } from "react-dom/client";
import App, { detectWin } from "./App";
import "./styles.css";

const win = detectWin();
document.documentElement.dataset.win = win;

const container = document.getElementById("root");
if (container) {
  createRoot(container).render(
    <React.StrictMode>
      <App win={win} />
    </React.StrictMode>,
  );
}
