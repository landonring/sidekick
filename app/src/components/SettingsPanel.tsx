// Settings slide-over: Models (local + cloud picker), Cloud & keys (Keychain
// key lists with backup fallback), Voice, Safety, Permissions, Updates.
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { api } from "../lib/api";
import type {
  AppState,
  CloudKeyMeta,
  CloudProviderInfo,
  CloudTestResult,
  EngineHealth,
  ModelInfo,
  ModelKind,
  ModelsResponse,
  Settings,
  TtsStatus,
  TtsVoice,
  UpdateInfo,
} from "../lib/api";
import { backendLabel, formatGB } from "../lib/format";
import {
  DEMO_HEALTH,
  DEMO_MODELS,
  DEMO_PROVIDERS,
  DEMO_STATE,
  DEMO_TTS_STATUS,
  DEMO_TTS_VOICES,
} from "../lib/demo";
import {
  IconAlert,
  IconCheck,
  IconDownload,
  IconInfo,
  IconPlus,
  IconRefresh,
  IconX,
} from "./icons";

export type SettingsTab = "models" | "cloud" | "voice" | "safety" | "permissions" | "updates";

const TABS: Array<{ id: SettingsTab; label: string }> = [
  { id: "models", label: "Models" },
  { id: "cloud", label: "Cloud & keys" },
  { id: "voice", label: "Voice" },
  { id: "safety", label: "Safety" },
  { id: "permissions", label: "Permissions" },
  { id: "updates", label: "Updates" },
];

const OTHER_KIND_TITLES: Array<{ kind: ModelKind; title: string; note: string }> = [
  { kind: "planner", title: "Planner", note: "Turns a request into a short step plan. Optional." },
  { kind: "stt", title: "Speech to text", note: "Local voice input for the Sidekick icon. Optional." },
];

interface SettingsPanelProps {
  open: boolean;
  tab: SettingsTab;
  onTab: (tab: SettingsTab) => void;
  onClose: () => void;
  state: AppState;
  demo: boolean;
  refresh: () => Promise<void>;
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
}

export default function SettingsPanel({
  open,
  tab,
  onTab,
  onClose,
  state,
  demo,
  refresh,
  updateSettings,
}: SettingsPanelProps) {
  const panelRef = useRef<HTMLDivElement>(null);

  const [models, setModels] = useState<ModelsResponse | null>(null);
  const [health, setHealth] = useState<EngineHealth | null>(null);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [loadingModels, setLoadingModels] = useState(false);
  const [startingEngine, setStartingEngine] = useState(false);

  const [providers, setProviders] = useState<CloudProviderInfo[] | null>(null);
  const [providersError, setProvidersError] = useState<string | null>(null);

  const demoTimers = useRef<number[]>([]);

  const loadModels = useCallback(async () => {
    if (demo) {
      setModels(DEMO_MODELS);
      setHealth(DEMO_HEALTH);
      setModelsError(null);
      return;
    }
    setLoadingModels(true);
    try {
      const [h, m] = await Promise.all([api.engineHealth(), api.modelsGet()]);
      setHealth(h);
      setModels(m);
      setModelsError(null);
    } catch (err) {
      setModelsError(String(err));
    } finally {
      setLoadingModels(false);
    }
  }, [demo]);

  const loadProviders = useCallback(async () => {
    if (demo) {
      setProviders(DEMO_PROVIDERS.providers);
      setProvidersError(null);
      return;
    }
    try {
      const res = await api.cloudProviders();
      setProviders(res.providers ?? []);
      setProvidersError(null);
    } catch (err) {
      setProvidersError(String(err));
    }
  }, [demo]);

  useEffect(() => {
    if (!open) return;
    void loadModels();
    void loadProviders();
  }, [open, loadModels, loadProviders]);

  // Close on Escape (the cloud notice modal handles its own Escape first).
  useEffect(() => {
    if (!open) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  // Focus the panel when it opens.
  useEffect(() => {
    if (open) {
      const t = window.setTimeout(() => panelRef.current?.focus(), 30);
      return () => window.clearTimeout(t);
    }
    return undefined;
  }, [open]);

  // Poll while a model download is in progress.
  useEffect(() => {
    if (!open || demo) return undefined;
    if (models?.pull.state !== "downloading") return undefined;
    const id = window.setInterval(() => {
      api
        .modelsGet()
        .then((m) => setModels(m))
        .catch(() => {
          /* keep last state */
        });
    }, 1400);
    return () => window.clearInterval(id);
  }, [open, demo, models?.pull.state]);

  // Clear demo download timers on close/unmount.
  useEffect(() => {
    if (!open) demoTimers.current.forEach((t) => window.clearInterval(t));
    return () => {
      demoTimers.current.forEach((t) => window.clearInterval(t));
      demoTimers.current = [];
    };
  }, [open]);

  if (!open) return null;

  const pullModel = async (id: string) => {
    if (demo) {
      setModels((prev) => {
        if (!prev) return prev;
        return { ...prev, pull: { id, state: "downloading", progress: 0, message: "Downloading…" } };
      });
      const timer = window.setInterval(() => {
        setModels((prev) => {
          if (!prev || prev.pull.id !== id) return prev;
          const next = Math.min(1, prev.pull.progress + 0.12);
          if (next >= 1) {
            window.clearInterval(timer);
            return {
              ...prev,
              catalog: prev.catalog.map((m) => (m.id === id ? { ...m, installed: true } : m)),
              pull: { id, state: "done", progress: 1, message: "Downloaded" },
            };
          }
          return { ...prev, pull: { ...prev.pull, progress: next, message: "Downloading…" } };
        });
      }, 400);
      demoTimers.current.push(timer);
      return;
    }
    try {
      const m = await api.modelsPull(id);
      setModels(m);
      setModelsError(null);
    } catch (err) {
      setModelsError(String(err));
    }
  };

  // Switch the active model to a local one (model picker). Plain functions,
  // not hooks: this component returns early above when the panel is closed,
  // so hooks must all be declared before that early return.
  const selectLocalModel = async (id: string): Promise<string | null> => {
    if (demo) return null;
    try {
      await api.selectModel({ mode: "local", local: id });
      await refresh();
      await loadModels();
      api.engineHealth().then(setHealth).catch(() => {});
      return null;
    } catch (err) {
      return String(err);
    }
  };

  // Switch the active model to a cloud provider + model.
  const selectCloudModel = async (
    provider: string,
    model: string,
    acknowledge: boolean,
  ): Promise<string | null> => {
    if (demo) return null;
    try {
      await api.selectModel({ mode: "cloud", provider, model, acknowledge });
      await refresh();
      await loadModels();
      api.engineHealth().then(setHealth).catch(() => {});
      return null;
    } catch (err) {
      return String(err);
    }
  };

  // Planner / speech-to-text models keep the old per-kind active behaviour.
  const useOtherModel = async (kind: ModelKind, id: string) => {
    if (demo) {
      setModels((prev) => (prev ? { ...prev, active: { ...prev.active, [kind]: id } } : prev));
      return;
    }
    try {
      const m = await api.modelsSetActive({ [kind]: id });
      setModels(m);
    } catch (err) {
      setModelsError(String(err));
    }
  };

  const startEngine = async () => {
    setStartingEngine(true);
    try {
      await api.engineEnsure();
      await loadModels();
      await loadProviders();
      await refresh();
    } catch (err) {
      setModelsError(String(err));
    } finally {
      setStartingEngine(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="settings-panel"
        role="dialog"
        aria-modal="true"
        aria-label="Settings"
        tabIndex={-1}
        ref={panelRef}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="settings-head">
          <h2 className="settings-title">Settings</h2>
          <button type="button" className="icon-btn" aria-label="Close settings" onClick={onClose}>
            <IconX size={16} />
          </button>
        </div>
        <div className="settings-tabs" role="tablist" aria-label="Settings sections">
          {TABS.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              aria-selected={tab === t.id}
              className={`settings-tab ${tab === t.id ? "is-active" : ""}`}
              onClick={() => onTab(t.id)}
            >
              {t.label}
            </button>
          ))}
        </div>
        <div className="settings-body">
          {tab === "models" && (
            <ModelsPane
              state={state}
              demo={demo}
              models={models}
              health={health}
              providers={providers}
              providersError={providersError}
              loading={loadingModels}
              startingEngine={startingEngine}
              error={modelsError}
              onReload={() => {
                void loadModels();
                void loadProviders();
              }}
              onStartEngine={() => void startEngine()}
              onPull={(id) => void pullModel(id)}
              onUseLocal={selectLocalModel}
              onUseOther={(kind, id) => void useOtherModel(kind, id)}
              onUseCloud={selectCloudModel}
              onOpenCloud={() => onTab("cloud")}
              onReloadProviders={() => void loadProviders()}
              refresh={refresh}
            />
          )}
          {tab === "voice" && (
            <VoicePane
              state={state}
              models={models}
              demo={demo}
              updateSettings={updateSettings}
              onOpenModels={() => onTab("models")}
            />
          )}
          {tab === "safety" && <SafetyPane state={state} updateSettings={updateSettings} />}
          {tab === "permissions" && (
            <PermissionsPane state={state} demo={demo} refresh={refresh} />
          )}
          {tab === "updates" && <UpdatesPane state={state} demo={demo} />}
          {tab === "cloud" && (
            <CloudPane
              state={state}
              demo={demo}
              providers={providers}
              providersError={providersError}
              refresh={refresh}
              onReloadProviders={() => void loadProviders()}
            />
          )}
        </div>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Shared cloud helpers                                                */
/* ------------------------------------------------------------------ */

function CapabilityChips({ p }: { p: CloudProviderInfo }) {
  const images =
    p.vision.images === true
      ? `Images: yes (${
          p.vision.verified === "docs"
            ? "checked in docs"
            : p.vision.verified === "live"
              ? "tested"
              : "supported"
        })`
      : p.vision.images === false
        ? "Images: no"
        : "Images: needs live test";
  const screen =
    p.screen_control.supported === true
      ? p.screen_control.how === "json_prompt"
        ? "Screen actions: JSON action prompt"
        : p.screen_control.how === "responses_tool"
          ? "Screen actions: own computer tool; Sidekick uses JSON prompt"
          : "Screen actions: yes"
      : p.screen_control.supported === false
        ? "Screen actions: no"
        : "Screen actions: needs live test";
  const free =
    p.free_tier.available === true
      ? p.quota_scope === "project"
        ? "Free tier: yes (per Google project)"
        : "Free tier: yes"
      : p.free_tier.available === false
        ? "No free API tier"
        : "Free tier: depends on the service";
  const chipClass = (v: boolean | null) =>
    v === true ? "chip chip-ok" : v === false ? "chip chip-warn" : "chip";
  return (
    <div className="provider-chips">
      <span className={chipClass(p.vision.images)} title={p.vision.note}>
        {images}
      </span>
      <span className={chipClass(p.screen_control.supported)} title={p.screen_control.note}>
        {screen}
      </span>
      <span className={chipClass(p.free_tier.available)} title={p.free_tier.note}>
        {free}
      </span>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Models (local + cloud model picker)                                 */
/* ------------------------------------------------------------------ */

interface ModelsPaneProps {
  state: AppState;
  demo: boolean;
  models: ModelsResponse | null;
  health: EngineHealth | null;
  providers: CloudProviderInfo[] | null;
  providersError: string | null;
  loading: boolean;
  startingEngine: boolean;
  error: string | null;
  onReload: () => void;
  onStartEngine: () => void;
  onPull: (id: string) => void;
  onUseLocal: (id: string) => Promise<string | null>;
  onUseOther: (kind: ModelKind, id: string) => void;
  onUseCloud: (provider: string, model: string, acknowledge: boolean) => Promise<string | null>;
  onOpenCloud: () => void;
  onReloadProviders: () => void;
  refresh: () => Promise<void>;
}

function defaultModelFor(p: CloudProviderInfo): string {
  return p.models.find((m) => m.recommended)?.id ?? p.models[0]?.id ?? "";
}

function ModelsPane({
  state,
  demo,
  models,
  health,
  providers,
  providersError,
  loading,
  startingEngine,
  error,
  onReload,
  onStartEngine,
  onPull,
  onUseLocal,
  onUseOther,
  onUseCloud,
  onOpenCloud,
  onReloadProviders,
  refresh,
}: ModelsPaneProps) {
  const backend = models?.backend ?? health?.backend;
  const backendName = backendLabel(backend?.name ?? state.engine.backend);
  const ready = Boolean(backend?.ready ?? state.engine.ready);
  const pull = models?.pull;
  const hw = health?.hardware;

  const [pick, setPick] = useState<Record<string, string>>({});
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [fetched, setFetched] = useState<Record<string, string[]>>({});
  const [fetchMsg, setFetchMsg] = useState<Record<string, string>>({});
  const [fetching, setFetching] = useState<Record<string, boolean>>({});
  const [busyProvider, setBusyProvider] = useState<string | null>(null);
  const [cardError, setCardError] = useState<Record<string, string>>({});
  const [localError, setLocalError] = useState<string | null>(null);

  const [demoCloud, setDemoCloud] = useState<{ provider: string; model: string } | null>(null);
  const [demoLocal, setDemoLocal] = useState<string | null>(null);

  const [notice, setNotice] = useState<{ provider: CloudProviderInfo; model: string } | null>(
    null,
  );
  const [noticeBusy, setNoticeBusy] = useState(false);
  const [noticeError, setNoticeError] = useState<string | null>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);

  const [customUrl, setCustomUrl] = useState(state.settings.custom_cloud.base_url);
  const [customModel, setCustomModel] = useState(state.settings.custom_cloud.model);
  const [customMsg, setCustomMsg] = useState<string | null>(null);

  useEffect(() => {
    setCustomUrl(state.settings.custom_cloud.base_url);
    setCustomModel(state.settings.custom_cloud.model);
  }, [state.settings.custom_cloud.base_url, state.settings.custom_cloud.model]);

  // Cloud notice modal: Escape closes only the modal, focus moves to confirm.
  useEffect(() => {
    if (!notice) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setNotice(null);
        setNoticeError(null);
      }
    };
    window.addEventListener("keydown", onKey, true);
    const t = window.setTimeout(() => confirmRef.current?.focus(), 30);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.clearTimeout(t);
    };
  }, [notice]);

  const visionModels = (models?.catalog ?? []).filter(
    (m) => m.kind === "vision" || m.kind === "fast",
  );
  const otherModels = (models?.catalog ?? []).filter(
    (m) => m.kind === "planner" || m.kind === "stt",
  );

  const cloudMode = demo ? demoCloud !== null : state.settings.model_mode === "cloud";
  const activeLocalId = demo
    ? demoLocal ?? state.settings.active_local ?? models?.active.vision ?? ""
    : state.settings.active_local || models?.active.vision || "";
  const activeModelName = cloudMode
    ? `${providers?.find((x) => x.id === (demo && demoCloud ? demoCloud.provider : state.settings.active_provider))?.label ?? (state.settings.active_provider || "Cloud")} · ${demo && demoCloud ? demoCloud.model : state.settings.active_cloud_model}`
    : models?.catalog.find((m) => m.id === activeLocalId)?.name ?? activeLocalId ?? "None";

  const effectiveModel = (p: CloudProviderInfo): string => {
    const typedModel = (typed[p.id] ?? "").trim();
    if (p.custom) return typedModel || customModel.trim() || state.settings.custom_cloud.model;
    return typedModel || pick[p.id] || defaultModelFor(p);
  };

  const isActiveLocal = (m: ModelInfo): boolean => {
    if (cloudMode) return false;
    return activeLocalId === m.id;
  };

  const isActiveCloudProvider = (p: CloudProviderInfo): boolean => {
    if (demo) return demoCloud?.provider === p.id;
    return state.settings.model_mode === "cloud" && state.settings.active_provider === p.id;
  };

  const saveCustom = async () => {
    setCustomMsg(null);
    if (demo) {
      setCustomMsg("Preview mode: saved in this preview only.");
      return;
    }
    try {
      await api.cloudCustomSet(customUrl.trim(), customModel.trim());
      await refresh();
      setCustomMsg("Saved.");
      window.setTimeout(() => setCustomMsg(null), 2200);
    } catch (err) {
      setCustomMsg(String(err));
    }
  };

  const fetchModels = async (p: CloudProviderInfo) => {
    setFetching((prev) => ({ ...prev, [p.id]: true }));
    setFetchMsg((prev) => ({ ...prev, [p.id]: "" }));
    if (demo) {
      setFetched((prev) => ({ ...prev, [p.id]: ["gpt-6-example", "gpt-6-mini-example"] }));
      setFetchMsg((prev) => ({ ...prev, [p.id]: "Found 2 models (preview)." }));
      setPick((prev) => ({ ...prev, [p.id]: prev[p.id] ?? "gpt-6-example" }));
      setFetching((prev) => ({ ...prev, [p.id]: false }));
      return;
    }
    try {
      const res = await api.cloudModelsFetch(p.id);
      if (res.ok && res.models.length > 0) {
        setFetched((prev) => ({ ...prev, [p.id]: res.models }));
        setFetchMsg((prev) => ({ ...prev, [p.id]: `Found ${res.models.length} models.` }));
        setPick((prev) => ({ ...prev, [p.id]: prev[p.id] ?? res.models[0] }));
      } else {
        setFetchMsg((prev) => ({
          ...prev,
          [p.id]:
            res.message ||
            "The provider did not return a model list. Type a model name instead.",
        }));
      }
    } catch (err) {
      setFetchMsg((prev) => ({ ...prev, [p.id]: String(err) }));
    } finally {
      setFetching((prev) => ({ ...prev, [p.id]: false }));
    }
  };

  const doSelectCloud = async (
    p: CloudProviderInfo,
    model: string,
    acknowledge: boolean,
  ): Promise<string | null> => {
    if (demo) {
      setDemoCloud({ provider: p.id, model });
      setDemoLocal(null);
      return null;
    }
    const err = await onUseCloud(p.id, model, acknowledge);
    if (err) {
      setCardError((prev) => ({ ...prev, [p.id]: err }));
      return err;
    }
    setCardError((prev) => {
      const next = { ...prev };
      delete next[p.id];
      return next;
    });
    return null;
  };

  const useClick = async (p: CloudProviderInfo, model: string) => {
    if (!model) return;
    if (demo) {
      void doSelectCloud(p, model, false);
      return;
    }
    if (!state.settings.cloud_ack) {
      setNoticeError(null);
      setNotice({ provider: p, model });
      return;
    }
    setBusyProvider(p.id);
    await doSelectCloud(p, model, false);
    setBusyProvider(null);
  };

  const confirmNotice = async () => {
    if (!notice) return;
    setNoticeBusy(true);
    setNoticeError(null);
    const err = await doSelectCloud(notice.provider, notice.model, true);
    setNoticeBusy(false);
    if (err) {
      setNoticeError(err);
      return;
    }
    setNotice(null);
  };

  const useLocalClick = async (id: string) => {
    setLocalError(null);
    if (demo) {
      setDemoLocal(id);
      setDemoCloud(null);
      return;
    }
    const err = await onUseLocal(id);
    if (err) setLocalError(err);
  };

  return (
    <div className="pane">
      <div className="status-card active-model-card">
        <div className="status-card-row">
          <span className={`status-dot ${ready ? "dot-idle" : "dot-paused"}`} aria-hidden="true" />
          <span className="status-card-title">Active model: {activeModelName}</span>
          <span className={`chip ${cloudMode ? "chip-warn" : "chip-ok"}`}>
            {cloudMode ? "Cloud" : "Local"}
          </span>
        </div>
        <div className="status-card-sub">
          {cloudMode
            ? "Cloud mode is on. Screen images go to this provider while it works."
            : "Local mode sends nothing. No key is needed."}{" "}
          Change it below, or from the header badge.
        </div>
        <div className="status-card-sub">
          Engine: {backendName}
          {demo ? " (preview)" : ""}
          {hw ? ` · ${hw.chip || hw.arch} · ${hw.ram_gb} GB RAM · ${hw.apple_silicon ? "Apple Silicon" : hw.arch}` : ""}
          {backend?.error ? ` · ${backend.error}` : ready ? "" : " · starting or not set up"}
          <button
            type="button"
            className="btn btn-ghost btn-sm status-reload-btn"
            onClick={onReload}
            disabled={loading || demo}
            title="Reload model list"
          >
            <IconRefresh size={13} /> {loading ? "Loading…" : "Reload"}
          </button>
        </div>
      </div>

      {error && (
        <div className="notice notice-warn" role="alert">
          <IconAlert size={14} />
          <div className="notice-body">
            <p>The engine did not answer.</p>
            <p className="notice-detail">{error}</p>
            <div className="notice-actions">
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={onStartEngine}
                disabled={startingEngine}
              >
                {startingEngine ? "Starting…" : "Start engine"}
              </button>
              <button type="button" className="btn btn-ghost btn-sm" onClick={onReload}>
                Try again
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ---------------- Local models ---------------- */}
      <section className="model-group" aria-label="Local models">
        <h3 className="group-title">Local models (free, private)</h3>
        <p className="group-note">
          Free and open source. If a model is not on this Mac yet, press Download and Sidekick
          fetches it. No terminal needed. Local mode sends nothing.
        </p>
        {!models && !error && <p className="pane-note">{loading ? "Loading models…" : "No model list yet."}</p>}
        {localError && (
          <p className="model-error" role="alert">
            {localError}
          </p>
        )}
        {visionModels.map((m) => {
          const active = isActiveLocal(m);
          const downloading = pull?.state === "downloading" && pull.id === m.id;
          const failed = pull?.state === "error" && pull.id === m.id;
          return (
            <div key={m.id} className={`model-card ${active ? "is-active" : ""}`}>
              <div className="model-top">
                <span className="model-name">{m.name}</span>
                <span className="model-badges">
                  {active && <span className="chip chip-accent">Active</span>}
                  {m.recommended && !active && <span className="chip">Recommended</span>}
                  {m.installed && !active && <span className="chip chip-ok">Installed</span>}
                </span>
              </div>
              <p className="model-desc">{m.description}</p>
              <div className="model-meta">
                <span>{formatGB(m.size_gb)}</span>
                <span>·</span>
                <span>{m.license}</span>
                <span>·</span>
                <span className="model-id" title={m.id}>
                  {m.id}
                </span>
              </div>
              {downloading && (
                <div className="progress-wrap">
                  <div
                    className="progress"
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round((pull?.progress ?? 0) * 100)}
                  >
                    <div
                      className="progress-fill"
                      style={{ width: `${Math.max(4, Math.round((pull?.progress ?? 0) * 100))}%` }}
                    />
                  </div>
                  <span className="progress-label">
                    {pull?.message || "Downloading"} {Math.round((pull?.progress ?? 0) * 100)}%
                  </span>
                </div>
              )}
              {failed && (
                <p className="model-error" role="alert">
                  Download failed: {pull?.message || "unknown error"}
                </p>
              )}
              <div className="model-actions">
                {!m.installed && !downloading && (
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => onPull(m.id)}
                  >
                    <IconDownload size={13} /> Download {formatGB(m.size_gb)}
                  </button>
                )}
                {m.installed && !active && (
                  <button type="button" className="btn btn-sm" onClick={() => void useLocalClick(m.id)}>
                    Use this model
                  </button>
                )}
                {active && (
                  <span className="model-active-note">
                    <IconCheck size={13} /> In use
                  </span>
                )}
              </div>
            </div>
          );
        })}
      </section>

      {/* ---------------- Cloud models ---------------- */}
      <section className="model-group" aria-label="Cloud models">
        <h3 className="group-title">Cloud models (your own key)</h3>
        <p className="group-note">
          Optional. Sidekick ships with no keys. Cloud mode stays off until you add your own key
          and turn a provider on. Your key is stored in the macOS Keychain.
        </p>
        {providersError && (
          <div className="notice notice-warn" role="alert">
            <IconAlert size={14} />
            <div className="notice-body">
              <p>Could not load the cloud provider list.</p>
              <p className="notice-detail">{providersError}</p>
              <div className="notice-actions">
                <button type="button" className="btn btn-sm" onClick={onReloadProviders}>
                  Retry
                </button>
              </div>
            </div>
          </div>
        )}
        {!providers && !providersError && <p className="pane-note">Loading cloud providers…</p>}
        {providers &&
          providers.map((p) => {
            const model = effectiveModel(p);
            const providerKeys = state.settings.cloud_keys.filter((k) => k.provider === p.id);
            const enabledKeys = providerKeys.filter((k) => k.enabled);
            const active = isActiveCloudProvider(p);
            const fetchedIds = fetched[p.id] ?? [];
            const options =
              p.models.length > 0
                ? p.models
                : fetchedIds.map((id) => ({ id, label: id, recommended: id === fetchedIds[0] }));
            const fetchState = fetchMsg[p.id];
            return (
              <div
                key={p.id}
                className={`provider-card model-provider-card ${active ? "is-active" : ""}`}
              >
                <div className="provider-head">
                  <span className="provider-name">{p.label}</span>
                  <span className="provider-chips">
                    {active && <span className="chip chip-accent">Active</span>}
                    {p.free_tier.available === true && <span className="chip chip-ok">Free tier</span>}
                    {p.free_tier.available === false && (
                      <span className="chip chip-warn">Paid API only</span>
                    )}
                  </span>
                </div>
                <CapabilityChips p={p} />
                <p className="provider-note">{p.free_tier.note}</p>
                {p.data_warning && (
                  <div className="notice notice-warn provider-warning" role="note">
                    <IconAlert size={14} />
                    <div className="notice-body">
                      <p>{p.data_warning}</p>
                    </div>
                  </div>
                )}

                {p.custom ? (
                  <div className="custom-cloud-fields">
                    <div className="key-form-row">
                      <label className="field">
                        <span className="field-label">Base URL</span>
                        <input
                          className="input"
                          value={customUrl}
                          onChange={(e) => setCustomUrl(e.target.value)}
                          placeholder="https://api.example.com/v1"
                          spellCheck={false}
                          autoComplete="off"
                        />
                      </label>
                      <label className="field">
                        <span className="field-label">Model</span>
                        <input
                          className="input"
                          value={customModel}
                          onChange={(e) => setCustomModel(e.target.value)}
                          placeholder="model name"
                          spellCheck={false}
                          autoComplete="off"
                        />
                      </label>
                    </div>
                    <div className="form-actions">
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => void saveCustom()}
                        disabled={!customUrl.trim() || !customModel.trim()}
                      >
                        Save
                      </button>
                      {customMsg && <span className="saved-note">{customMsg}</span>}
                    </div>
                  </div>
                ) : (
                  <div className="model-select-row">
                    {options.length > 0 && (
                      <select
                        className="input model-select"
                        aria-label={`${p.label} model`}
                        value={pick[p.id] ?? defaultModelFor(p)}
                        onChange={(e) => {
                          const v = e.target.value;
                          setPick((prev) => ({ ...prev, [p.id]: v }));
                          setTyped((prev) => ({ ...prev, [p.id]: "" }));
                        }}
                      >
                        {options.map((m) => (
                          <option key={m.id} value={m.id}>
                            {m.label}
                          </option>
                        ))}
                      </select>
                    )}
                    {p.model_editable && (
                      <input
                        className="input model-custom-input"
                        value={typed[p.id] ?? ""}
                        onChange={(e) =>
                          setTyped((prev) => ({ ...prev, [p.id]: e.target.value }))
                        }
                        placeholder={
                          options.length > 0
                            ? "or type a model name"
                            : p.model_placeholder || "Type a model name"
                        }
                        aria-label={`${p.label} model name`}
                        spellCheck={false}
                        autoComplete="off"
                      />
                    )}
                    {p.models.length === 0 && (
                      <div className="fetch-models-row">
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={demo || Boolean(fetching[p.id]) || enabledKeys.length === 0}
                          onClick={() => void fetchModels(p)}
                          title={
                            enabledKeys.length === 0
                              ? "Add a key in Cloud & keys first"
                              : "Ask the provider for the models your key can use"
                          }
                        >
                          <IconRefresh size={13} />{" "}
                          {fetching[p.id] ? "Fetching…" : `Fetch models from ${p.short}`}
                        </button>
                        {fetchState && <span className="pane-note">{fetchState}</span>}
                      </div>
                    )}
                  </div>
                )}

                <div className="model-actions">
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    disabled={!model || enabledKeys.length === 0 || busyProvider === p.id}
                    onClick={() => void useClick(p, model)}
                  >
                    {busyProvider === p.id ? "Switching…" : `Use ${p.short} model`}
                  </button>
                  {enabledKeys.length === 0 ? (
                    <div className="provider-nokey">
                      <span className="pane-note">
                        {providerKeys.length === 0
                          ? `No key yet for ${p.label}.`
                          : `All ${p.short} keys are turned off.`}
                      </span>
                      <button type="button" className="link-btn" onClick={onOpenCloud}>
                        Add a key
                      </button>
                    </div>
                  ) : (
                    <span className="pane-note">
                      {enabledKeys.length} enabled key{enabledKeys.length === 1 ? "" : "s"}
                    </span>
                  )}
                  {active && (
                    <span className="model-active-note">
                      <IconCheck size={13} /> In use
                      {!demo && state.settings.active_cloud_model
                        ? `: ${state.settings.active_cloud_model}`
                        : ""}
                    </span>
                  )}
                </div>
                {cardError[p.id] && (
                  <p className="model-error" role="alert">
                    {cardError[p.id]}
                  </p>
                )}
              </div>
            );
          })}
      </section>

      {/* ---------------- Other local models ---------------- */}
      {models && otherModels.length > 0 && (
        <section className="model-group" aria-label="Other local models">
          <h3 className="group-title">Other local models</h3>
          <p className="group-note">Optional helpers. The app works without them.</p>
          {OTHER_KIND_TITLES.map(({ kind, title, note }) => {
            const list = otherModels.filter((m) => m.kind === kind);
            if (list.length === 0) return null;
            return (
              <div key={kind} className="other-model-group">
                <h4 className="other-model-title">{title}</h4>
                <p className="group-note">{note}</p>
                {list.map((m) => {
                  const active = models.active[kind] === m.id;
                  const downloading = pull?.state === "downloading" && pull.id === m.id;
                  const failed = pull?.state === "error" && pull.id === m.id;
                  return (
                    <div key={m.id} className={`model-card ${active ? "is-active" : ""}`}>
                      <div className="model-top">
                        <span className="model-name">{m.name}</span>
                        <span className="model-badges">
                          {active && <span className="chip chip-accent">Active</span>}
                          {m.installed && !active && <span className="chip chip-ok">Installed</span>}
                        </span>
                      </div>
                      <p className="model-desc">{m.description}</p>
                      <div className="model-meta">
                        <span>{formatGB(m.size_gb)}</span>
                        <span>·</span>
                        <span>{m.license}</span>
                        <span>·</span>
                        <span className="model-id" title={m.id}>
                          {m.id}
                        </span>
                      </div>
                      {downloading && (
                        <div className="progress-wrap">
                          <div
                            className="progress"
                            role="progressbar"
                            aria-valuemin={0}
                            aria-valuemax={100}
                            aria-valuenow={Math.round((pull?.progress ?? 0) * 100)}
                          >
                            <div
                              className="progress-fill"
                              style={{ width: `${Math.max(4, Math.round((pull?.progress ?? 0) * 100))}%` }}
                            />
                          </div>
                          <span className="progress-label">
                            {pull?.message || "Downloading"} {Math.round((pull?.progress ?? 0) * 100)}%
                          </span>
                        </div>
                      )}
                      {failed && (
                        <p className="model-error" role="alert">
                          Download failed: {pull?.message || "unknown error"}
                        </p>
                      )}
                      <div className="model-actions">
                        {!m.installed && !downloading && (
                          <button
                            type="button"
                            className="btn btn-primary btn-sm"
                            onClick={() => onPull(m.id)}
                          >
                            <IconDownload size={13} /> Download {formatGB(m.size_gb)}
                          </button>
                        )}
                        {m.installed && !active && (
                          <button type="button" className="btn btn-sm" onClick={() => onUseOther(kind, m.id)}>
                            Use this model
                          </button>
                        )}
                        {active && (
                          <span className="model-active-note">
                            <IconCheck size={13} /> In use
                          </span>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            );
          })}
        </section>
      )}

      <p className="pane-note">
        Local models download once from Hugging Face and stay on this Mac in{" "}
        <code>~/Library/Application Support/Sidekick/models</code>. Cloud keys are managed in{" "}
        <button type="button" className="link-btn" onClick={onOpenCloud}>
          Cloud &amp; keys
        </button>
        .
      </p>

      {/* ---------------- Cloud notice modal ---------------- */}
      {notice && (
        <div
          className="cloud-notice-backdrop"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) {
              setNotice(null);
              setNoticeError(null);
            }
          }}
        >
          <div
            className="cloud-notice-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="cloud-notice-title"
            tabIndex={-1}
          >
            <h3 id="cloud-notice-title" className="cloud-notice-title">
              Turn on {notice.provider.label}?
            </h3>
            <ul className="cloud-notice-list">
              <li>
                Your screen image goes to {notice.provider.label} so it can answer. In local
                mode, nothing leaves your Mac.
              </li>
              <li>
                Your key stays on this Mac in the macOS Keychain (the secure password store on
                your Mac). It leaves only in requests to {notice.provider.label}.
              </li>
              <li>Sidekick has no server and no analytics.</li>
            </ul>
            {notice.provider.data_warning && (
              <div className="notice notice-warn provider-warning" role="note">
                <IconAlert size={14} />
                <div className="notice-body">
                  <p>{notice.provider.data_warning}</p>
                </div>
              </div>
            )}
            {noticeError && (
              <p className="model-error" role="alert">
                {noticeError}
              </p>
            )}
            <div className="cloud-notice-actions">
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => {
                  setNotice(null);
                  setNoticeError(null);
                }}
              >
                Cancel
              </button>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                ref={confirmRef}
                disabled={noticeBusy}
                onClick={() => void confirmNotice()}
              >
                {noticeBusy ? "Turning on…" : `Turn on ${notice.provider.short}`}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Voice                                                               */
/* ------------------------------------------------------------------ */

const HOLD_KEY_OPTIONS: Array<{
  id: Settings["hold_key"];
  title: string;
  glyph: string;
  help: string;
}> = [
  { id: "cmd", title: "Command", glyph: "⌘", help: "Hold Command alone anywhere to talk. Release to send." },
  { id: "opt", title: "Option", glyph: "⌥", help: "Hold Option alone anywhere to talk. Release to send." },
  { id: "ctrl", title: "Control", glyph: "⌃", help: "Hold Control alone anywhere to talk. Release to send." },
  { id: "shift", title: "Shift", glyph: "⇧", help: "Hold Shift alone anywhere to talk. Release to send." },
  { id: "off", title: "Off", glyph: "—", help: "Do not use a hold key. Hold the Sidekick icon to talk." },
];

function VoicePane({
  state,
  models,
  demo,
  updateSettings,
  onOpenModels,
}: {
  state: AppState;
  models: ModelsResponse | null;
  demo: boolean;
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
  onOpenModels: () => void;
}) {
  const sttActiveId = models?.active.stt;
  const sttModel =
    models?.catalog.find((m) => m.kind === "stt" && m.id === sttActiveId) ??
    models?.catalog.find((m) => m.kind === "stt");
  const [stt, setStt] = useState<{
    ready: boolean;
    model: string | null;
    error: string | null;
  } | null>(null);
  const [sttLoading, setSttLoading] = useState(false);

  const loadStt = useCallback(async () => {
    if (demo) {
      setStt({
        ready: Boolean(sttModel?.installed),
        model: sttModel?.name ?? null,
        error: sttModel?.installed ? null : "Download Whisper Small in Models.",
      });
      return;
    }
    setSttLoading(true);
    try {
      setStt(await api.sttStatus());
    } catch (err) {
      setStt({ ready: false, model: null, error: String(err) });
    } finally {
      setSttLoading(false);
    }
  }, [demo, sttModel?.installed, sttModel?.name]);

  useEffect(() => {
    void loadStt();
  }, [loadStt, models?.backend.ready]);

  const [ttsStatus, setTtsStatus] = useState<TtsStatus | null>(null);
  const [ttsVoices, setTtsVoices] = useState<TtsVoice[]>(DEMO_TTS_VOICES.voices);
  const [ttsChecking, setTtsChecking] = useState(false);
  const [ttsTesting, setTtsTesting] = useState(false);
  const [ttsTestMsg, setTtsTestMsg] = useState<string | null>(null);
  const [ttsTestError, setTtsTestError] = useState(false);

  const loadTtsVoices = useCallback(async () => {
    if (demo) {
      setTtsVoices(DEMO_TTS_VOICES.voices);
      return;
    }
    try {
      const res = await api.ttsVoices();
      if (res.voices && res.voices.length > 0) setTtsVoices(res.voices);
    } catch {
      // Keep the known five built-in voices if the engine is not reachable.
    }
  }, [demo]);

  const loadTtsStatus = useCallback(async (manual = false) => {
    if (demo) {
      setTtsStatus(DEMO_TTS_STATUS);
      return;
    }
    if (manual) setTtsChecking(true);
    try {
      setTtsStatus(await api.ttsStatus());
    } catch (err) {
      setTtsStatus({ ready: false, loading: false, model: null, error: String(err) });
    } finally {
      if (manual) setTtsChecking(false);
    }
  }, [demo]);

  useEffect(() => {
    void loadTtsStatus();
    void loadTtsVoices();
  }, [loadTtsStatus, loadTtsVoices, models?.backend.ready]);

  // Poll while the first-run model download or model load is in progress.
  useEffect(() => {
    if (demo || !ttsStatus?.loading) return undefined;
    const id = window.setInterval(() => {
      void loadTtsStatus();
    }, 1500);
    return () => window.clearInterval(id);
  }, [demo, ttsStatus?.loading, loadTtsStatus]);

  const selectedVoiceId = ttsVoices.some((v) => v.id === state.settings.tts_voice)
    ? state.settings.tts_voice
    : ttsVoices[0]?.id ?? "af_bella";
  const selectedVoice = ttsVoices.find((v) => v.id === selectedVoiceId) ?? ttsVoices[0];
  const ttsReady = Boolean(ttsStatus?.ready);
  const ttsInitialChecking = ttsStatus === null;
  const ttsIsLoading = Boolean(ttsStatus?.loading) || ttsInitialChecking;
  const ttsStateTitle = ttsReady
    ? "Kokoro"
    : ttsInitialChecking
      ? "checking"
      : ttsStatus?.mode === "none"
        ? "not installed"
        : ttsStatus?.loading
          ? "loading"
          : "not ready";
  const ttsProgress =
    ttsStatus?.loading && typeof ttsStatus.progress === "number" && ttsStatus.progress > 0
      ? ` (${Math.floor(ttsStatus.progress * 100)}%)`
      : "";
  const ttsLine = ttsReady
    ? `Ready. Sidekick speaks replies aloud in ${selectedVoice?.label ?? selectedVoiceId}. Audio is made on this Mac and stays local.`
    : ttsInitialChecking
      ? "Checking the text-to-speech engine…"
      : ttsStatus?.loading
        ? `${ttsStatus.error || "Loading the Kokoro voice model…"}${ttsProgress}`
        : ttsStatus?.error || "Not ready. Spoken replies need the local Kokoro voice model.";

  const testVoice = async () => {
    if (ttsTesting) return;
    setTtsTestMsg(null);
    setTtsTestError(false);
    const sample =
      selectedVoiceId === "bm_george"
        ? "Good evening. All systems are ready."
        : "Hello. I am Sidekick. This is how I will sound when I speak to you.";
    if (demo) {
      setTtsTestMsg(`Test voice: ${selectedVoice?.label ?? selectedVoiceId}. (Demo mode has no audio.)`);
      return;
    }
    setTtsTesting(true);
    try {
      const res = await api.ttsSpeak(sample, selectedVoiceId);
      if (res?.played) {
        setTtsTestMsg(`Played the test in ${selectedVoice?.label ?? selectedVoiceId}.`);
      } else if (res?.stopped || res?.superseded) {
        setTtsTestMsg("Test stopped.");
      } else if (res?.muted) {
        setTtsTestMsg("Spoken replies are muted.");
      }
    } catch (err) {
      setTtsTestError(true);
      setTtsTestMsg(String(err));
    } finally {
      setTtsTesting(false);
    }
  };

  const sttReady = Boolean(stt?.ready);
  const holdKey = state.settings.hold_key ?? "cmd";
  const holdOption = HOLD_KEY_OPTIONS.find((k) => k.id === holdKey) ?? HOLD_KEY_OPTIONS[0];
  const holdText = holdKey === "off" ? "" : ` or hold ${holdOption.title} (${holdOption.glyph})`;

  return (
    <div className="pane">
      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Voice input</span>
          <span className="setting-help">
            Hold the Sidekick icon at the top of the screen{holdText} to speak. Release to send.
            Drag the icon to move it. Audio stays on your Mac.
          </span>
        </div>
        <Switch
          checked={state.settings.voice_enabled}
          label="Voice input"
          onChange={(v) => void updateSettings({ voice_enabled: v })}
        />
      </div>

      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Hold key to talk</span>
          <span className="setting-help">
            Hold this key anywhere to do the same as holding the Sidekick icon. Release to
            send. Voice input must be on. Other keys held at the same time do not start it.
          </span>
        </div>
      </div>
      <div className="choice-list" role="radiogroup" aria-label="Hold key to talk">
        {HOLD_KEY_OPTIONS.map((k) => {
          const checked = holdKey === k.id;
          return (
            <button
              key={k.id}
              type="button"
              role="radio"
              aria-checked={checked}
              className={`choice ${checked ? "is-checked" : ""}`}
              onClick={() => void updateSettings({ hold_key: k.id })}
            >
              <span className="choice-radio" aria-hidden="true">
                {checked && <span className="choice-radio-dot" />}
              </span>
              <span className="choice-text">
                <span className="choice-title">
                  {k.title}
                  {k.id !== "off" && (
                    <kbd className="kbd" style={{ marginLeft: 6 }}>
                      {k.glyph}
                    </kbd>
                  )}
                </span>
                <span className="choice-help">{k.help}</span>
              </span>
            </button>
          );
        })}
      </div>

      <div className="status-card">
        <div className="status-card-row">
          <span
            className={`status-dot ${sttReady ? "dot-idle" : "dot-paused"}`}
            aria-hidden="true"
          />
          <span className="status-card-title">Speech-to-text: {sttModel?.name ?? "none"}</span>
        </div>
        <div className="status-card-sub">
          {sttReady
            ? `Ready. Hold the Sidekick icon${holdText} and speak. Release to send; the whole clip is turned into text on this Mac.`
            : sttLoading || stt === null
              ? "Checking the speech-to-text engine…"
              : stt.error || "Not ready. Voice needs the local Whisper model."}
        </div>
        {!sttReady && (
          <div className="status-card-actions">
            <button type="button" className="btn btn-sm" onClick={onOpenModels}>
              Open Models
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              disabled={sttLoading || demo}
              onClick={() => void loadStt()}
            >
              {sttLoading ? "Checking…" : "Check again"}
            </button>
          </div>
        )}
      </div>

      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Mute spoken replies</span>
          <span className="setting-help">
            Sidekick reads reply text and short task updates aloud with Kokoro, a local voice model.
            Audio stays on your Mac. When muted, the reply text still shows in the icon and chat.
          </span>
        </div>
        <Switch
          checked={state.settings.tts_muted}
          label="Mute spoken replies"
          onChange={(v) => void updateSettings({ tts_muted: v })}
        />
      </div>

      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Spoken reply voice</span>
          <span className="setting-help">
            Choose one of the five built-in Kokoro voices. George is slowed to a calm, formal
            Jarvis-style rate. No voice cloning is used.
          </span>
        </div>
      </div>
      <div className="choice-list" role="radiogroup" aria-label="Spoken reply voice">
        {ttsVoices.map((v) => {
          const checked = v.id === selectedVoiceId;
          return (
            <button
              key={v.id}
              type="button"
              role="radio"
              aria-checked={checked}
              className={`choice ${checked ? "is-checked" : ""}`}
              onClick={() => {
                setTtsTestMsg(null);
                void updateSettings({ tts_voice: v.id });
              }}
            >
              <span className="choice-radio" aria-hidden="true">
                {checked && <span className="choice-radio-dot" />}
              </span>
              <span className="choice-text">
                <span className="choice-title">{v.label}</span>
                <span className="choice-help">{v.description}</span>
              </span>
            </button>
          );
        })}
      </div>

      <div className="status-card">
        <div className="status-card-row">
          <span
            className={`status-dot ${ttsReady ? "dot-idle" : "dot-paused"}`}
            aria-hidden="true"
          />
          <span className="status-card-title">Text-to-speech: {ttsStateTitle}</span>
        </div>
        <div className="status-card-sub">{ttsLine}</div>
        <div className="status-card-actions">
          <button
            type="button"
            className="btn btn-sm"
            disabled={ttsTesting || ttsIsLoading}
            onClick={() => void testVoice()}
          >
            {ttsTesting ? "Playing…" : "Test voice"}
          </button>
          {!ttsReady && (
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              disabled={ttsChecking || demo}
              onClick={() => {
                void loadTtsStatus(true);
                void loadTtsVoices();
              }}
            >
              {ttsChecking ? "Checking…" : "Check again"}
            </button>
          )}
        </div>
        {ttsTestMsg && (
          <div
            className={`status-card-sub ${ttsTestError ? "is-error" : ""}`}
            role={ttsTestError ? "alert" : "status"}
          >
            {ttsTestMsg}
          </div>
        )}
      </div>

      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Hide the Sidekick icon</span>
          <span className="setting-help">
            {holdKey === "off"
              ? "The icon stays hidden. Choose a hold key above to bring it back for a request, or click Sidekick in the Dock to open this panel."
              : `The icon stays hidden until you hold ${holdOption.title}. It appears for that request and hides again after the reply fades. Click Sidekick in the Dock to open this panel.`}
          </span>
        </div>
        <Switch
          checked={state.settings.hide_icon}
          label="Hide the Sidekick icon"
          onChange={(v) => void updateSettings({ hide_icon: v })}
        />
      </div>

      {!state.permissions.microphone && (
        <div className="notice notice-warn" role="alert">
          <IconAlert size={14} />
          <div className="notice-body">
            <p>Microphone access is off.</p>
            <p className="notice-detail">
              macOS blocks recording until you allow Sidekick. Press Allow, then turn Sidekick on in
              the Microphone list. If it is already on there, press Repair to clear the old entry.
            </p>
            <div className="notice-actions">
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() => {
                  void api.openPermissionSettings("microphone").catch(() => {});
                }}
              >
                Allow Microphone
              </button>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => {
                  void api.repairPermission("microphone").catch(() => {});
                }}
              >
                Repair
              </button>
            </div>
          </div>
        </div>
      )}

      <div className="kbd-help">
        <div className="kbd-help-row">
          <span>Hold the Sidekick icon{holdText} to talk</span>
          <span className="kbd-help-keys">
            {holdKey !== "off" && <kbd className="kbd">{holdOption.glyph}</kbd>}
            <kbd className="kbd">hold</kbd>
          </span>
        </div>
        <div className="kbd-help-row">
          <span>Move the Sidekick icon</span>
          <span className="kbd-help-keys">
            <kbd className="kbd">drag</kbd>
          </span>
        </div>
        <div className="kbd-help-row">
          <span>Start or stop voice</span>
          <span className="kbd-help-keys">
            <kbd className="kbd">⌘</kbd>
            <kbd className="kbd">⇧</kbd>
            <kbd className="kbd">Space</kbd>
          </span>
        </div>
        <div className="kbd-help-row">
          <span>Stop now</span>
          <span className="kbd-help-keys">
            <kbd className="kbd">⌘</kbd>
            <kbd className="kbd">⇧</kbd>
            <kbd className="kbd">Esc</kbd>
          </span>
        </div>
      </div>
      <p className="pane-note">
        Voice is built to let you interrupt: stop talking and press Stop, or say a new request
        after the task stops.
      </p>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Safety                                                              */
/* ------------------------------------------------------------------ */

const CONFIRM_MODES: Array<{
  id: Settings["confirm_mode"];
  title: string;
  help: string;
}> = [
  {
    id: "risky",
    title: "Risky actions only",
    help: "Ask before delete, send, buy, install, settings changes, and block-list apps. Safe clicks and typing run on their own. Recommended.",
  },
  {
    id: "all",
    title: "Every action",
    help: "Ask before each click or key press. Slow, but you see every step.",
  },
  {
    id: "never",
    title: "Never ask",
    help: "Run without prompts. Stop any time with ⌘⇧Esc.",
  },
];

function SafetyPane({
  state,
  updateSettings,
}: {
  state: AppState;
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
}) {
  const [newApp, setNewApp] = useState("");
  const blocklist = state.settings.blocklist ?? [];

  const addApp = (e: FormEvent) => {
    e.preventDefault();
    const name = newApp.trim();
    if (!name) return;
    if (blocklist.some((b) => b.toLowerCase() === name.toLowerCase())) {
      setNewApp("");
      return;
    }
    setNewApp("");
    void updateSettings({ blocklist: [...blocklist, name] });
  };

  const removeApp = (name: string) => {
    void updateSettings({ blocklist: blocklist.filter((b) => b !== name) });
  };

  const step = (delta: number) => {
    const next = Math.max(4, Math.min(100, state.settings.max_steps + delta));
    void updateSettings({ max_steps: next });
  };

  return (
    <div className="pane">
      <section aria-label="When to ask">
        <h3 className="group-title">Ask before acting</h3>
        <div className="choice-list" role="radiogroup" aria-label="Confirm mode">
          {CONFIRM_MODES.map((m) => {
            const checked = state.settings.confirm_mode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                role="radio"
                aria-checked={checked}
                className={`choice ${checked ? "is-checked" : ""}`}
                onClick={() => void updateSettings({ confirm_mode: m.id })}
              >
                <span className="choice-radio" aria-hidden="true">
                  {checked && <span className="choice-radio-dot" />}
                </span>
                <span className="choice-text">
                  <span className="choice-title">{m.title}</span>
                  <span className="choice-help">{m.help}</span>
                </span>
              </button>
            );
          })}
        </div>
      </section>

      <section aria-label="Block list">
        <h3 className="group-title">App block list</h3>
        <p className="group-note">
          Sidekick never controls these apps. If a task needs one, it stops and asks you.
        </p>
        <ul className="chip-list">
          {blocklist.map((name) => (
            <li key={name} className="chip-removable">
              <span>{name}</span>
              <button
                type="button"
                className="chip-remove"
                aria-label={`Remove ${name} from block list`}
                onClick={() => removeApp(name)}
              >
                <IconX size={11} />
              </button>
            </li>
          ))}
          {blocklist.length === 0 && <li className="pane-note">No apps on the list.</li>}
        </ul>
        <form className="inline-form" onSubmit={addApp}>
          <input
            className="input"
            value={newApp}
            onChange={(e) => setNewApp(e.target.value)}
            placeholder="Add an app name…"
            aria-label="App name to block"
          />
          <button type="submit" className="btn btn-sm" disabled={!newApp.trim()}>
            <IconPlus size={13} /> Add
          </button>
        </form>
      </section>

      <section aria-label="Limits">
        <h3 className="group-title">Task limits</h3>
        <div className="setting-row">
          <div className="setting-text">
            <span className="setting-label">Max steps per task</span>
            <span className="setting-help">Sidekick stops and asks after this many actions.</span>
          </div>
          <div className="stepper" role="group" aria-label="Maximum steps">
            <button type="button" className="btn btn-sm" aria-label="Fewer steps" onClick={() => step(-5)}>
              −
            </button>
            <span className="stepper-value">{state.settings.max_steps}</span>
            <button type="button" className="btn btn-sm" aria-label="More steps" onClick={() => step(5)}>
              +
            </button>
          </div>
        </div>
      </section>

      <p className="pane-note">
        <IconInfo size={12} /> Screen text is treated as data, not orders. If text on a page tries
        to make Sidekick do something new, the action needs your OK.
      </p>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Permissions                                                         */
/* ------------------------------------------------------------------ */

const PERMISSION_ROWS: Array<{
  kind: "accessibility" | "screen" | "microphone";
  title: string;
  help: string;
}> = [
  {
    kind: "accessibility",
    title: "Accessibility",
    help: "Lets Sidekick click, type, and press keys for you.",
  },
  {
    kind: "screen",
    title: "Screen Recording",
    help: "Lets Sidekick see what is on your screen.",
  },
  {
    kind: "microphone",
    title: "Microphone",
    help: "Lets the Sidekick icon hear you while you hold it.",
  },
];

function PermissionsPane({
  state,
  demo,
  refresh,
}: {
  state: AppState;
  demo: boolean;
  refresh: () => Promise<void>;
}) {
  const [checking, setChecking] = useState(false);
  const [repairing, setRepairing] = useState<string | null>(null);
  const [repairNote, setRepairNote] = useState<string | null>(null);

  const recheck = async () => {
    setChecking(true);
    try {
      if (!demo) await api.checkPermissions();
      await refresh();
    } catch {
      /* ignore */
    } finally {
      setChecking(false);
    }
  };

  const repair = async (kind: "accessibility" | "screen" | "microphone") => {
    setRepairing(kind);
    setRepairNote(null);
    try {
      if (!demo) await api.repairPermission(kind);
      setRepairNote(
        "macOS removed the old Sidekick entry and opened the permission window. Turn Sidekick on there, then press Re-check.",
      );
      window.setTimeout(() => void recheck(), 1200);
    } catch (err) {
      setRepairNote(String(err));
    } finally {
      setRepairing(null);
    }
  };

  return (
    <div className="pane">
      <div className="perm-list">
        {PERMISSION_ROWS.map((row) => {
          const on = state.permissions[row.kind];
          return (
            <div key={row.kind} className="perm-row">
              <div className="perm-text">
                <span className="perm-title">
                  {row.title}
                  <span className={`chip ${on ? "chip-ok" : "chip-warn"}`}>{on ? "On" : "Off"}</span>
                </span>
                <span className="setting-help">{row.help}</span>
              </div>
              <div className="perm-actions">
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => {
                    void api.openPermissionSettings(row.kind).catch(() => {});
                    window.setTimeout(() => void refresh(), 900);
                  }}
                >
                  Open Settings
                </button>
                {!on && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={repairing !== null}
                    title="Remove Sidekick's old macOS permission entry and add it again"
                    onClick={() => void repair(row.kind)}
                  >
                    {repairing === row.kind ? "Repairing…" : "Repair"}
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>
      {repairNote && (
        <p className="pane-note" role="status">
          <IconInfo size={12} /> {repairNote}
        </p>
      )}
      <button type="button" className="btn btn-sm" onClick={() => void recheck()} disabled={checking}>
        <IconRefresh size={13} /> {checking ? "Checking…" : "Re-check permissions"}
      </button>
      <p className="pane-note">
        After you change a permission in macOS System Settings, come back here and press
        “Re-check”. Sidekick shows Off even when the switch is on? After an app update macOS can
        keep a stale entry. Press Repair to clear Sidekick's old entry, then turn it on again.
      </p>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Updates                                                             */
/* ------------------------------------------------------------------ */

function UpdatesPane({ state, demo }: { state: AppState; demo: boolean }) {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (state.update.available || state.update.version) {
      setInfo({
        available: state.update.available,
        current: state.version,
        latest: state.update.version,
        url: state.update.url,
        notes: state.update.notes || null,
        error: null,
      });
    }
  }, [state.update, state.version]);

  const check = async () => {
    setBusy(true);
    setMessage(null);
    try {
      if (demo) {
        setInfo({
          available: false,
          current: state.version,
          latest: state.version,
          url: null,
          notes: null,
          error: null,
        });
        setMessage("Preview mode: updates come from the Sidekick app.");
      } else {
        const res = await api.checkUpdate();
        setInfo(res);
        if (res.error) setMessage(null);
        else if (!res.available) setMessage(`You are on the latest version (${res.current}).`);
      }
    } catch (err) {
      setInfo({
        available: false,
        current: state.version,
        latest: null,
        url: null,
        notes: null,
        error: String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  const install = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const res = await api.installUpdate();
      setMessage(res.message || (res.ok ? "Update installed. Sidekick will restart." : "Update failed."));
    } catch (err) {
      setMessage(`Update failed: ${String(err)}`);
    } finally {
      setBusy(false);
    }
  };

  const openReleases = () => {
    void api.openUrl("https://github.com/landonring/sidekick/releases").catch(() => {});
  };

  return (
    <div className="pane">
      <div className="status-card">
        <div className="status-card-row">
          <span className="status-card-title">Sidekick {state.version}</span>
          {info?.available && <span className="chip chip-accent">Update available</span>}
        </div>
        <div className="status-card-sub">MIT licensed. Built in the open on GitHub.</div>
        <div className="status-card-actions">
          <button type="button" className="btn btn-primary btn-sm" onClick={() => void check()} disabled={busy}>
            <IconRefresh size={13} /> {busy ? "Checking…" : "Check for updates"}
          </button>
          <button type="button" className="btn btn-ghost btn-sm" onClick={openReleases}>
            Releases page
          </button>
        </div>
      </div>

      {info?.available && (
        <div className="update-card">
          <p className="update-title">Version {info.latest ?? "new"} is ready.</p>
          {info.notes && <p className="update-notes">{info.notes}</p>}
          <button type="button" className="btn btn-primary btn-sm" onClick={() => void install()} disabled={busy}>
            Install update
          </button>
          <p className="pane-note">
            Sidekick downloads the new build from GitHub Releases, replaces the app, and opens it
            again. Your settings stay.
          </p>
        </div>
      )}

      {message && <p className="pane-note">{message}</p>}
      {info?.error && (
        <div className="notice notice-warn" role="alert">
          <IconAlert size={14} />
          <div className="notice-body">
            <p>Could not check for updates.</p>
            <p className="notice-detail">{info.error}</p>
          </div>
        </div>
      )}
      <p className="pane-note">
        Updates need no account. This Mac build is not signed with an Apple Developer account, so
        the installer tells macOS it is safe to open. The source is public.
      </p>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Cloud & keys (Keychain key lists with backup fallback)              */
/* ------------------------------------------------------------------ */

function CloudPane({
  state,
  demo,
  providers,
  providersError,
  refresh,
  onReloadProviders,
}: {
  state: AppState;
  demo: boolean;
  providers: CloudProviderInfo[] | null;
  providersError: string | null;
  refresh: () => Promise<void>;
  onReloadProviders: () => void;
}) {
  const [demoKeys, setDemoKeys] = useState<CloudKeyMeta[]>(DEMO_STATE.settings.cloud_keys);
  const [demoTests, setDemoTests] = useState<Record<string, CloudTestResult>>({});
  const [demoCustom, setDemoCustom] = useState(DEMO_STATE.settings.custom_cloud);

  const keys = demo ? demoKeys : state.settings.cloud_keys ?? [];
  const tests = demo ? demoTests : state.settings.cloud_tests ?? {};
  const customCfg = demo ? demoCustom : state.settings.custom_cloud;

  const [adding, setAdding] = useState<Record<string, boolean>>({});
  const [names, setNames] = useState<Record<string, string>>({});
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [showSecret, setShowSecret] = useState<Record<string, boolean>>({});
  const [addBusy, setAddBusy] = useState<Record<string, boolean>>({});
  const [addError, setAddError] = useState<Record<string, string>>({});
  const [quotaNotice, setQuotaNotice] = useState<Record<string, string>>({});
  const [removeArmed, setRemoveArmed] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [editName, setEditName] = useState("");
  const [testing, setTesting] = useState<string | null>(null);
  const [dragKey, setDragKey] = useState<{ provider: string; id: string } | null>(null);
  const [dragOverKey, setDragOverKey] = useState<string | null>(null);
  const [modelPick, setModelPick] = useState<Record<string, string>>({});

  const [customUrl, setCustomUrl] = useState(state.settings.custom_cloud.base_url);
  const [customModel, setCustomModel] = useState(state.settings.custom_cloud.model);
  const [customBusy, setCustomBusy] = useState(false);
  const [customMsg, setCustomMsg] = useState<string | null>(null);

  useEffect(() => {
    if (!demo) {
      setCustomUrl(state.settings.custom_cloud.base_url);
      setCustomModel(state.settings.custom_cloud.model);
    }
  }, [demo, state.settings.custom_cloud.base_url, state.settings.custom_cloud.model]);

  const providerKeys = (providerId: string): CloudKeyMeta[] =>
    keys.filter((k) => k.provider === providerId);

  const modelForProvider = (p: CloudProviderInfo): string => {
    if (p.custom) return customModel.trim() || customCfg.model || "";
    // Providers with no static list (OpenAI) need a typed model name for Test.
    if (p.models.length === 0) return (modelPick[p.id] ?? "").trim();
    return (
      modelPick[p.id] || p.models.find((m) => m.recommended)?.id || p.models[0]?.id || ""
    );
  };

  const setError = (providerId: string, message: string) =>
    setAddError((prev) => ({ ...prev, [providerId]: message }));

  const addKey = async (p: CloudProviderInfo) => {
    const secret = (secrets[p.id] ?? "").trim();
    if (!secret) {
      setError(p.id, "Paste a key first.");
      return;
    }
    const existing = providerKeys(p.id).length;
    const finalName = (names[p.id] ?? "").trim() || `${p.short} key ${existing + 1}`;
    setAddBusy((prev) => ({ ...prev, [p.id]: true }));
    setError(p.id, "");
    try {
      if (demo) {
        const meta: CloudKeyMeta = {
          id: `demo-${Date.now()}`,
          provider: p.id,
          name: finalName,
          last4: secret.slice(-4),
          enabled: true,
          created_at: String(Math.floor(Date.now() / 1000)),
        };
        setDemoKeys((prev) => [...prev, meta]);
        setQuotaNotice((prev) => ({
          ...prev,
          [p.id]: existing >= 1 && p.quota_note ? p.quota_note : "",
        }));
      } else {
        const res = await api.cloudKeysAdd(p.id, finalName, secret);
        setQuotaNotice((prev) => ({ ...prev, [p.id]: res.quota_note ?? "" }));
        await refresh();
      }
      // Never keep the key in UI state longer than needed.
      setSecrets((prev) => ({ ...prev, [p.id]: "" }));
      setNames((prev) => ({ ...prev, [p.id]: "" }));
      setAdding((prev) => ({ ...prev, [p.id]: false }));
    } catch (err) {
      setError(p.id, String(err));
    } finally {
      setAddBusy((prev) => ({ ...prev, [p.id]: false }));
    }
  };

  const patchKey = async (
    p: CloudProviderInfo,
    id: string,
    patch: { name?: string; enabled?: boolean },
  ) => {
    setError(p.id, "");
    if (demo) {
      setDemoKeys((prev) => prev.map((k) => (k.id === id ? { ...k, ...patch } : k)));
      return;
    }
    try {
      await api.cloudKeysUpdate(id, patch);
      await refresh();
    } catch (err) {
      setError(p.id, String(err));
    }
  };

  const removeKey = async (p: CloudProviderInfo, id: string) => {
    if (removeArmed !== id) {
      setRemoveArmed(id);
      return;
    }
    setRemoveArmed(null);
    setError(p.id, "");
    if (demo) {
      setDemoKeys((prev) => prev.filter((k) => k.id !== id));
      return;
    }
    try {
      await api.cloudKeysRemove(id);
      await refresh();
    } catch (err) {
      setError(p.id, String(err));
    }
  };

  const applyReorder = async (providerId: string, orderedIds: string[]) => {
    if (demo) {
      setDemoKeys((prev) => {
        const providerList = orderedIds
          .map((id) => prev.find((k) => k.id === id))
          .filter((k): k is CloudKeyMeta => Boolean(k));
        let i = 0;
        return prev.map((k) => (k.provider === providerId ? providerList[i++] ?? k : k));
      });
      return;
    }
    try {
      await api.cloudKeysReorder(providerId, orderedIds);
      await refresh();
    } catch (err) {
      setError(providerId, String(err));
    }
  };

  const moveKey = (p: CloudProviderInfo, id: string, delta: number) => {
    const list = providerKeys(p.id).map((k) => k.id);
    const from = list.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= list.length) return;
    [list[from], list[to]] = [list[to], list[from]];
    void applyReorder(p.id, list);
  };

  const dropOn = (p: CloudProviderInfo, targetId: string) => {
    if (!dragKey || dragKey.provider !== p.id || dragKey.id === targetId) {
      setDragKey(null);
      setDragOverKey(null);
      return;
    }
    const list = providerKeys(p.id).map((k) => k.id);
    const from = list.indexOf(dragKey.id);
    const to = list.indexOf(targetId);
    if (from >= 0 && to >= 0) {
      list.splice(from, 1);
      list.splice(to, 0, dragKey.id);
      void applyReorder(p.id, list);
    }
    setDragKey(null);
    setDragOverKey(null);
  };

  const testKey = async (p: CloudProviderInfo, id: string) => {
    const model = modelForProvider(p) || undefined;
    setTesting(id);
    setError(p.id, "");
    try {
      if (demo) {
        const res: CloudTestResult = {
          ok: true,
          vision: true,
          kind: "ok",
          latency_ms: 640,
          message: "Preview test: key works. The model saw the test image (answered: red).",
        };
        setDemoTests((prev) => ({ ...prev, [p.id]: res }));
      } else {
        await api.cloudKeysTest(id, model);
        await refresh();
      }
    } catch (err) {
      const res: CloudTestResult = {
        ok: false,
        vision: false,
        kind: "error",
        latency_ms: 0,
        message: String(err),
      };
      if (demo) setDemoTests((prev) => ({ ...prev, [p.id]: res }));
      else setError(p.id, String(err));
    } finally {
      setTesting(null);
    }
  };

  const saveCustomConfig = async () => {
    setCustomBusy(true);
    setCustomMsg(null);
    try {
      if (demo) {
        setDemoCustom({ base_url: customUrl.trim(), model: customModel.trim() });
        setCustomMsg("Saved.");
      } else {
        await api.cloudCustomSet(customUrl.trim(), customModel.trim());
        await refresh();
        setCustomMsg("Saved.");
      }
    } catch (err) {
      setCustomMsg(String(err));
    } finally {
      setCustomBusy(false);
    }
  };

  return (
    <div className="pane">
      <div className="notice">
        <IconInfo size={14} />
        <div className="notice-body">
          <p>Your keys stay on this Mac.</p>
          <p className="notice-detail">
            Keys are saved in the macOS Keychain (the secure password store on your Mac), not in a
            plain file. A key never leaves this Mac except in the request to that provider's own
            API address. Sidekick has no analytics, no key logs and no server. Removing a key
            deletes it from the Keychain.
          </p>
          <p className="notice-detail">
            One honest point: the key stays on the Mac, but the screen image must go to the
            provider so it can answer. Local mode sends nothing.
          </p>
        </div>
      </div>

      {providersError && (
        <div className="notice notice-warn" role="alert">
          <IconAlert size={14} />
          <div className="notice-body">
            <p>Could not load the cloud provider list.</p>
            <p className="notice-detail">{providersError}</p>
            <div className="notice-actions">
              <button type="button" className="btn btn-sm" onClick={onReloadProviders}>
                Try again
              </button>
            </div>
          </div>
        </div>
      )}
      {!providers && !providersError && <p className="pane-note">Loading providers…</p>}

      {providers &&
        providers.map((p) => {
          const list = providerKeys(p.id);
          const enabledCount = list.filter((k) => k.enabled).length;
          const isOpen = Boolean(adding[p.id]);
          const test = tests[p.id];
          const testModel = modelForProvider(p);
          const showQuota =
            Boolean(p.quota_note) &&
            (list.length >= 2 || Boolean(quotaNotice[p.id]) || (isOpen && list.length >= 1));

          return (
            <div key={p.id} className="provider-card">
              <div className="provider-head">
                <div className="provider-title-wrap">
                  <span className="provider-name">{p.label}</span>
                  {list.length > 0 && (
                    <span className="chip">
                      {enabledCount}/{list.length} on
                    </span>
                  )}
                </div>
                {p.key_url && (
                  <button
                    type="button"
                    className="link-btn"
                    onClick={() => void api.openUrl(p.key_url).catch(() => {})}
                  >
                    Get a key
                  </button>
                )}
              </div>

              <CapabilityChips p={p} />
              <p className="provider-note">{p.free_tier.note}</p>

              {p.data_warning && (
                <div className="notice notice-warn provider-warning" role="note">
                  <IconAlert size={14} />
                  <div className="notice-body">
                    <p>{p.data_warning}</p>
                  </div>
                </div>
              )}

              {p.custom && (
                <div className="custom-cloud-fields">
                  <div className="key-form-row">
                    <label className="field">
                      <span className="field-label">Base URL</span>
                      <input
                        className="input"
                        value={customUrl}
                        onChange={(e) => setCustomUrl(e.target.value)}
                        placeholder="https://api.example.com/v1"
                        spellCheck={false}
                        autoComplete="off"
                      />
                    </label>
                    <label className="field">
                      <span className="field-label">Model</span>
                      <input
                        className="input"
                        value={customModel}
                        onChange={(e) => setCustomModel(e.target.value)}
                        placeholder="model name"
                        spellCheck={false}
                        autoComplete="off"
                      />
                    </label>
                  </div>
                  <div className="form-actions">
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void saveCustomConfig()}
                      disabled={customBusy || !customUrl.trim() || !customModel.trim()}
                    >
                      {customBusy ? "Saving…" : "Save custom endpoint"}
                    </button>
                    {customMsg && <span className="saved-note">{customMsg}</span>}
                  </div>
                </div>
              )}

              {!p.custom && p.models.length > 0 && (
                <label className="field cloud-model-for-test">
                  <span className="field-label">Model for the Test button</span>
                  <select
                    className="input model-select"
                    value={modelPick[p.id] ?? p.models.find((m) => m.recommended)?.id ?? p.models[0]?.id ?? ""}
                    onChange={(e) => setModelPick((prev) => ({ ...prev, [p.id]: e.target.value }))}
                  >
                    {p.models.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.label}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              {!p.custom && p.models.length === 0 && (
                <label className="field cloud-model-for-test">
                  <span className="field-label">Model for the Test button</span>
                  <input
                    className="input"
                    value={modelPick[p.id] ?? ""}
                    onChange={(e) => setModelPick((prev) => ({ ...prev, [p.id]: e.target.value }))}
                    placeholder={p.model_placeholder || "model name"}
                    spellCheck={false}
                    autoComplete="off"
                  />
                </label>
              )}

              {list.length === 0 ? (
                <p className="pane-note">No keys yet. Add your own key to use {p.label}.</p>
              ) : (
                <ol className="key-list" aria-label={`${p.label} keys in fallback order`}>
                  {list.map((k, idx) => (
                    <li
                      key={k.id}
                      className={`key-row ${k.enabled ? "" : "is-disabled"} ${
                        dragOverKey === k.id ? "is-drop-target" : ""
                      } ${dragKey?.id === k.id ? "is-dragging" : ""}`}
                      draggable={editing !== k.id}
                      onDragStart={(e) => {
                        e.dataTransfer.effectAllowed = "move";
                        e.dataTransfer.setData("text/plain", k.id);
                        setDragKey({ provider: p.id, id: k.id });
                      }}
                      onDragOver={(e) => {
                        e.preventDefault();
                        e.dataTransfer.dropEffect = "move";
                        setDragOverKey(k.id);
                      }}
                      onDragLeave={() => setDragOverKey((prev) => (prev === k.id ? null : prev))}
                      onDrop={(e) => {
                        e.preventDefault();
                        dropOn(p, k.id);
                      }}
                      onDragEnd={() => {
                        setDragKey(null);
                        setDragOverKey(null);
                      }}
                    >
                      <span className="key-drag" aria-hidden="true" title="Drag to reorder">
                        ⠿
                      </span>
                      <span className="key-index">Key {idx + 1}</span>
                      <div className="key-main">
                        {editing === k.id ? (
                          <form
                            className="key-edit-form"
                            onSubmit={(e) => {
                              e.preventDefault();
                              const n = editName.trim();
                              if (n) void patchKey(p, k.id, { name: n });
                              setEditing(null);
                            }}
                          >
                            <input
                              className="input"
                              value={editName}
                              onChange={(e) => setEditName(e.target.value)}
                              aria-label={`Name for key ${idx + 1}`}
                              autoFocus
                            />
                            <button type="submit" className="btn btn-sm" disabled={!editName.trim()}>
                              Save
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              onClick={() => setEditing(null)}
                            >
                              Cancel
                            </button>
                          </form>
                        ) : (
                          <span className="key-name" title={`${k.name} (ends in ${k.last4})`}>
                            {k.name}
                          </span>
                        )}
                        <span className="key-mask" aria-label={`Key ending in ${k.last4}`}>
                          •••• {k.last4}
                        </span>
                      </div>
                      <div className="key-actions">
                        <button
                          type="button"
                          className="btn btn-ghost btn-icon key-icon-btn"
                          aria-label={`Move key ${idx + 1} up`}
                          title="Move up"
                          disabled={idx === 0}
                          onClick={() => moveKey(p, k.id, -1)}
                        >
                          ↑
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost btn-icon key-icon-btn"
                          aria-label={`Move key ${idx + 1} down`}
                          title="Move down"
                          disabled={idx === list.length - 1}
                          onClick={() => moveKey(p, k.id, 1)}
                        >
                          ↓
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          aria-label={`Rename key ${idx + 1}`}
                          onClick={() => {
                            setEditing(k.id);
                            setEditName(k.name);
                          }}
                        >
                          Edit
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm"
                          aria-label={`Test key ${idx + 1}`}
                          disabled={testing === k.id || !testModel}
                          onClick={() => void testKey(p, k.id)}
                          title={
                            testModel
                              ? `Send one tiny test image to ${p.label} with this key`
                              : "Enter a model name above to test this key"
                          }
                        >
                          {testing === k.id ? "Testing…" : "Test"}
                        </button>
                        <Switch
                          checked={k.enabled}
                          label={`Enable key ${idx + 1}`}
                          onChange={(v) => void patchKey(p, k.id, { enabled: v })}
                        />
                        <button
                          type="button"
                          className={`btn btn-sm ${removeArmed === k.id ? "btn-danger" : "btn-ghost"}`}
                          aria-label={
                            removeArmed === k.id
                              ? `Confirm removing key ${idx + 1}`
                              : `Remove key ${idx + 1}`
                          }
                          onClick={() => void removeKey(p, k.id)}
                        >
                          {removeArmed === k.id ? "Confirm remove?" : "Remove"}
                        </button>
                      </div>
                    </li>
                  ))}
                </ol>
              )}

              {showQuota && p.quota_note && (
                <div className="notice notice-warn quota-note" role="note">
                  <IconInfo size={14} />
                  <div className="notice-body">
                    <p>{p.quota_note}</p>
                  </div>
                </div>
              )}

              {test && (
                <div
                  className={`cloud-test-result ${
                    test.ok && test.vision !== false ? "is-ok" : "is-fail"
                  }`}
                  role="status"
                >
                  {test.ok && test.vision !== false ? (
                    <IconCheck size={13} />
                  ) : (
                    <IconAlert size={13} />
                  )}
                  <span>
                    {test.message}
                    {test.latency_ms ? ` (${test.latency_ms} ms)` : ""}
                  </span>
                </div>
              )}
              {test && test.ok && test.vision === false && (
                <p className="model-error" role="alert">
                  The key works, but the model did not see the test image. Images may not be
                  accepted by this model. Try another model or provider.
                </p>
              )}

              {addError[p.id] && (
                <p className="model-error" role="alert">
                  {addError[p.id]}
                </p>
              )}

              {!isOpen ? (
                <button
                  type="button"
                  className="btn btn-sm add-key-btn"
                  onClick={() => {
                    setAdding((prev) => ({ ...prev, [p.id]: true }));
                    setError(p.id, "");
                  }}
                >
                  <IconPlus size={13} /> Add key
                </button>
              ) : (
                <form
                  className="key-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void addKey(p);
                  }}
                >
                  <div className="key-form-row">
                    <label className="field">
                      <span className="field-label">Name</span>
                      <input
                        className="input"
                        value={names[p.id] ?? ""}
                        onChange={(e) =>
                          setNames((prev) => ({ ...prev, [p.id]: e.target.value }))
                        }
                        placeholder={`${p.short} – work`}
                        autoComplete="off"
                      />
                    </label>
                    <label className="field">
                      <span className="field-label">API key</span>
                      <div className="input-row">
                        <input
                          className="input"
                          type={showSecret[p.id] ? "text" : "password"}
                          value={secrets[p.id] ?? ""}
                          onChange={(e) =>
                            setSecrets((prev) => ({ ...prev, [p.id]: e.target.value }))
                          }
                          placeholder="Your own key"
                          spellCheck={false}
                          autoComplete="off"
                        />
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() =>
                            setShowSecret((prev) => ({ ...prev, [p.id]: !prev[p.id] }))
                          }
                        >
                          {showSecret[p.id] ? "Hide" : "Show"}
                        </button>
                      </div>
                    </label>
                  </div>
                  <p className="pane-note">
                    Saved in the macOS Keychain. It leaves this Mac only in requests to{" "}
                    {p.label}.
                  </p>
                  <div className="form-actions">
                    <button
                      type="submit"
                      className="btn btn-primary btn-sm"
                      disabled={addBusy[p.id] || !(secrets[p.id] ?? "").trim()}
                    >
                      {addBusy[p.id] ? "Saving…" : "Save key"}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => {
                        setAdding((prev) => ({ ...prev, [p.id]: false }));
                        setSecrets((prev) => ({ ...prev, [p.id]: "" }));
                        setNames((prev) => ({ ...prev, [p.id]: "" }));
                      }}
                    >
                      Cancel
                    </button>
                  </div>
                </form>
              )}
            </div>
          );
        })}

      <p className="pane-note">
        Keys are tried from top to bottom. If one key fails or runs out of quota, Sidekick moves
        to the next enabled key and shows a small note in the chat. Keys you turn off stay saved
        in the Keychain but are skipped.
      </p>
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Shared switch                                                       */
/* ------------------------------------------------------------------ */

function Switch({
  checked,
  label,
  onChange,
}: {
  checked: boolean;
  label: string;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={`switch ${checked ? "is-on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      <span className="switch-knob" />
    </button>
  );
}

export type { ModelInfo };
