// Shared app state hook: load get_state, listen to state-changed, keep a demo
// fallback so the UI renders in a plain browser (for previews and tests).
import { useCallback, useEffect, useRef, useState } from "react";
import { api, isTauri, onEvent } from "../lib/api";
import type { AppState, Settings } from "../lib/api";
import { DEMO_STATE } from "../lib/demo";

export interface UseAppState {
  state: AppState;
  /** True when there is no Tauri backend (plain browser or backend not reachable). */
  demo: boolean;
  loading: boolean;
  refresh: () => Promise<void>;
  /** Saves a settings patch. Resolves false when the backend did not save it. */
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
}

export function useAppState(): UseAppState {
  const [state, setState] = useState<AppState>(DEMO_STATE);
  const [demo, setDemo] = useState<boolean>(() => !isTauri());
  const [loading, setLoading] = useState<boolean>(true);
  const mounted = useRef(true);

  const refresh = useCallback(async () => {
    if (!isTauri()) {
      setState(DEMO_STATE);
      setDemo(true);
      setLoading(false);
      return;
    }
    try {
      const next = await api.getState();
      if (!mounted.current) return;
      setState(next);
      setDemo(false);
    } catch {
      if (!mounted.current) return;
      setState(DEMO_STATE);
      setDemo(true);
    } finally {
      if (mounted.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void refresh();
    let unsub: (() => void) | undefined;
    let alive = true;
    void onEvent<AppState>("state-changed", (next) => {
      if (!mounted.current || !next) return;
      setState(next);
    }).then((un) => {
      if (!alive) un();
      else unsub = un;
    });
    return () => {
      alive = false;
      mounted.current = false;
      if (unsub) unsub();
    };
  }, [refresh]);

  const updateSettings = useCallback(async (patch: Partial<Settings>): Promise<boolean> => {
    if (!isTauri()) {
      setState((prev) => ({ ...prev, settings: { ...prev.settings, ...patch } }));
      return true;
    }
    try {
      const next = await api.setSettings(patch);
      if (mounted.current) setState(next);
      return true;
    } catch (err) {
      console.error("set_settings failed", err);
      // Keep the UI consistent with the failed save.
      void refresh();
      return false;
    }
  }, [refresh]);

  return { state, demo, loading, refresh, updateSettings };
}
