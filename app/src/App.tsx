// Picks the right view for each Tauri window: main (chat panel), bar (floating
// Sidekick icon), overlay (transparent annotation layer).
import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauri } from "./lib/api";
import BarView from "./components/BarView";
import MainView from "./components/MainView";
import OverlayView from "./components/OverlayView";

export type WinName = "main" | "bar" | "overlay";

export function detectWin(): WinName {
  if (typeof location !== "undefined") {
    const q = new URLSearchParams(location.search).get("win");
    if (q === "main" || q === "bar" || q === "overlay") return q;
  }
  if (isTauri()) {
    try {
      const label = getCurrentWindow().label;
      if (label === "bar" || label === "overlay") return label;
    } catch {
      /* fall through */
    }
  }
  return "main";
}

export default function App({ win }: { win: WinName }) {
  useEffect(() => {
    document.documentElement.dataset.win = win;
  }, [win]);

  if (win === "bar") return <BarView />;
  if (win === "overlay") return <OverlayView />;
  return <MainView />;
}
