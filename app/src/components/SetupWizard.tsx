// First-run setup slides: welcome, permissions, local model, ready.
// Shown in the main window until the user clicks through and finishes.
import { useCallback, useEffect, useRef, useState } from "react";
import "../setup.css";
import { api } from "../lib/api";
import type { AppState, ModelsResponse, Settings } from "../lib/api";
import { formatGB } from "../lib/format";
import { DEMO_MODELS } from "../lib/demo";
import {
  IconAlert,
  IconCheck,
  IconDownload,
  IconInfo,
  IconRefresh,
  LogoMark,
} from "./icons";

interface SetupWizardProps {
  state: AppState;
  demo: boolean;
  refresh: () => Promise<void>;
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
}

type PermKind = "accessibility" | "screen" | "microphone";

const STEPS = ["Welcome", "Permissions", "Model", "Ready"];

const HOLD_KEY_NAMES: Record<string, string> = {
  cmd: "Command",
  opt: "Option",
  ctrl: "Control",
  shift: "Shift",
};

const PERM_ROWS: Array<{ kind: PermKind; title: string; help: string; optional?: boolean }> = [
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
    help: "Lets Sidekick hear you while you hold the icon or the talk key.",
    optional: true,
  },
];

export default function SetupWizard({
  state,
  demo,
  refresh,
  updateSettings,
}: SetupWizardProps) {
  const [step, setStep] = useState(0);
  const [finishing, setFinishing] = useState(false);
  const [finishError, setFinishError] = useState<string | null>(null);

  // Permissions slide state.
  const [checking, setChecking] = useState(false);
  const [repairing, setRepairing] = useState<PermKind | null>(null);
  const [repairNote, setRepairNote] = useState<string | null>(null);

  // Model slide state.
  const [models, setModels] = useState<ModelsResponse | null>(null);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [startingEngine, setStartingEngine] = useState(false);
  const [busyModel, setBusyModel] = useState<string | null>(null);
  const [engineErrorVisible, setEngineErrorVisible] = useState(false);
  const autoUsed = useRef<string | null>(null);

  const loadModels = useCallback(async () => {
    if (demo) {
      setModels(DEMO_MODELS);
      setModelsError(null);
      return;
    }
    try {
      const m = await api.modelsGet();
      setModels(m);
      setModelsError(null);
    } catch (err) {
      setModelsError(String(err));
    }
  }, [demo]);

  // Load the model list when the wizard opens.
  useEffect(() => {
    void loadModels();
  }, [loadModels]);

  // Poll while a download runs.
  useEffect(() => {
    if (demo || models?.pull.state !== "downloading") return undefined;
    const id = window.setInterval(() => {
      void loadModels();
    }, 1400);
    return () => window.clearInterval(id);
  }, [demo, models?.pull.state, loadModels]);

  // The engine can still be starting on first launch. Keep trying quietly.
  useEffect(() => {
    if (demo || !modelsError || models) return undefined;
    const id = window.setInterval(() => {
      void loadModels();
    }, 2000);
    return () => window.clearInterval(id);
  }, [demo, modelsError, models, loadModels]);

  // Do not flash the engine error panel while the engine is still starting.
  const hasModelsError = Boolean(modelsError) && !models;
  useEffect(() => {
    if (demo || !hasModelsError) {
      setEngineErrorVisible(false);
      return undefined;
    }
    const t = window.setTimeout(() => setEngineErrorVisible(true), 2500);
    return () => window.clearTimeout(t);
  }, [demo, hasModelsError]);

  // When a model downloaded from this wizard finishes, make it active.
  useEffect(() => {
    if (demo || !models || models.pull.state !== "done") return;
    const id = models.pull.id;
    if (!id || autoUsed.current === id) return;
    const item = models.catalog.find((m) => m.id === id);
    if (!item?.installed) return;
    autoUsed.current = id;
    void (async () => {
      try {
        await api.selectModel({ mode: "local", local: id });
        await refresh();
        await loadModels();
      } catch (err) {
        setModelsError(String(err));
      }
    })();
  }, [demo, models, refresh, loadModels]);

  // On the permissions slide, keep the status fresh when the user comes back
  // from System Settings (the app's monitor loop also sends updates).
  useEffect(() => {
    if (step !== 1 || demo) return undefined;
    void refresh();
    const onFocus = () => void refresh();
    window.addEventListener("focus", onFocus);
    const id = window.setInterval(() => void refresh(), 2000);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.clearInterval(id);
    };
  }, [step, demo, refresh]);

  const allow = async (kind: PermKind) => {
    if (demo) return;
    try {
      await api.openPermissionSettings(kind);
    } catch {
      /* the permission pane still shows the status */
    }
    window.setTimeout(() => void refresh(), 900);
    window.setTimeout(() => void refresh(), 2500);
  };

  const repair = async (kind: PermKind) => {
    setRepairNote(null);
    setRepairing(kind);
    try {
      if (!demo) await api.repairPermission(kind);
      setRepairNote(
        "macOS removed the old Sidekick entry and opened the permission window. Turn Sidekick on there, then come back here.",
      );
      window.setTimeout(() => void refresh(), 1200);
    } catch (err) {
      setRepairNote(String(err));
    } finally {
      setRepairing(null);
    }
  };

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

  const pullModel = async (id: string) => {
    if (models?.pull.state === "downloading" && models.pull.id !== id) return;
    setModelsError(null);
    setBusyModel(id);
    try {
      const m = await api.modelsPull(id);
      setModels(m);
    } catch (err) {
      setModelsError(String(err));
    } finally {
      setBusyModel(null);
    }
  };

  const selectLocal = async (id: string) => {
    setModelsError(null);
    setBusyModel(id);
    try {
      await api.selectModel({ mode: "local", local: id });
      await refresh();
      await loadModels();
    } catch (err) {
      setModelsError(String(err));
    } finally {
      setBusyModel(null);
    }
  };

  const startEngine = async () => {
    setStartingEngine(true);
    try {
      await api.engineEnsure();
      await refresh();
      await loadModels();
    } catch (err) {
      setModelsError(String(err));
    } finally {
      setStartingEngine(false);
    }
  };

  const finish = async () => {
    setFinishing(true);
    setFinishError(null);
    const ok = await updateSettings({ setup_done: true });
    if (!ok) setFinishError("Sidekick could not save the setup step. Press the button again.");
    setFinishing(false);
  };

  const visionModels = (models?.catalog ?? []).filter(
    (m) => m.kind === "vision" || m.kind === "fast",
  );
  const pull = models?.pull;
  const activeLocalId = state.settings.active_local || models?.active.vision || "";
  const anyInstalled = visionModels.some((m) => m.installed);
  const permsOn = state.permissions.accessibility && state.permissions.screen;
  const allPermsOn = permsOn && state.permissions.microphone;

  return (
    <div className="setup-root">
      <header className="setup-head">
        <div className="setup-brand">
          <LogoMark size={24} />
          <span className="setup-brand-name">Sidekick</span>
        </div>
        <span className="setup-count">
          Step {step + 1} of {STEPS.length}
        </span>
      </header>
      <div className="setup-progress" aria-hidden="true">
        <span style={{ width: `${((step + 1) / STEPS.length) * 100}%` }} />
      </div>

      <div className="setup-slider">
        <div className="setup-track" style={{ transform: `translateX(-${step * 100}%)` }}>
          {/* 0 - Welcome */}
          <section className="setup-slide" aria-hidden={step !== 0}>
            <div className="setup-slide-inner">
              <span className="setup-kicker">Welcome</span>
              <h1 className="setup-title">Let&apos;s set up Sidekick</h1>
              <p className="setup-lead">
                Sidekick sees your screen, then clicks and types for you. It asks before anything
                risky. Watch every step and stop at any time.
              </p>
              <ul className="setup-points">
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>Private by default.</strong> Local models run on this Mac. No account.
                    No key.
                  </div>
                </li>
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>You stay in control.</strong> Pause or stop at any time. Sidekick asks
                    first for risky steps.
                  </div>
                </li>
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>Quick setup.</strong> Allow the permissions, pick a model, and you are
                    ready. About two minutes.
                  </div>
                </li>
              </ul>
            </div>
          </section>

          {/* 1 - Permissions */}
          <section className="setup-slide" aria-hidden={step !== 1}>
            <div className="setup-slide-inner">
              <span className="setup-kicker">Permissions</span>
              <h2 className="setup-title">Allow Sidekick to work</h2>
              <p className="setup-lead">
                macOS asks for your OK. Press the button, turn Sidekick on in the window that
                opens, then come back here. The status updates on its own.
              </p>
              <div className="setup-perm-list">
                {PERM_ROWS.map((row) => {
                  const on = state.permissions[row.kind];
                  return (
                    <div key={row.kind} className={`setup-perm ${on ? "is-on" : ""}`}>
                      <div className="setup-perm-text">
                        <span className="setup-perm-head">
                          <span className="setup-perm-title">{row.title}</span>
                          {row.optional && <span className="chip">Optional</span>}
                          <span className={`chip ${on ? "chip-ok" : "chip-warn"}`}>
                            {on ? "On" : "Off"}
                          </span>
                        </span>
                        <span className="setting-help">{row.help}</span>
                      </div>
                      <div className="setup-perm-actions">
                        {on && (
                          <span className="setup-ok">
                            <IconCheck size={14} /> Ready
                          </span>
                        )}
                        {!on && (
                          <>
                            <button
                              type="button"
                              className="btn btn-primary btn-sm"
                              onClick={() => void allow(row.kind)}
                            >
                              {row.kind === "microphone" ? "Allow Microphone" : "Open Settings"}
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              disabled={repairing !== null}
                              title="Remove Sidekick's old macOS permission entry and add it again"
                              onClick={() => void repair(row.kind)}
                            >
                              {repairing === row.kind ? "Repairing…" : "Repair"}
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
              <div className="setup-perm-foot">
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void recheck()}
                  disabled={checking || demo}
                >
                  <IconRefresh size={13} /> {checking ? "Checking…" : "Re-check permissions"}
                </button>
                {allPermsOn ? (
                  <span className="setup-ok">
                    <IconCheck size={14} /> All permissions are on.
                  </span>
                ) : (
                  <span className="setup-hint">
                    <IconInfo size={12} /> Accessibility and Screen Recording are needed to act.
                    You can allow them later in Settings.
                  </span>
                )}
              </div>
              {repairNote && (
                <p className="setup-hint" role="status">
                  <IconInfo size={12} /> {repairNote}
                </p>
              )}
            </div>
          </section>

          {/* 2 - Model */}
          <section className="setup-slide" aria-hidden={step !== 2}>
            <div className="setup-slide-inner">
              <span className="setup-kicker">Model</span>
              <h2 className="setup-title">Pick a local model</h2>
              <p className="setup-lead">
                Sidekick runs the model on this Mac. Local mode sends nothing. If the model is not
                on this Mac yet, press Download.
              </p>

              {engineErrorVisible && modelsError && (
                <div className="notice notice-warn" role="alert">
                  <IconAlert size={14} />
                  <div className="notice-body">
                    <p>The engine did not answer.</p>
                    <p className="notice-detail">{modelsError}</p>
                    <div className="notice-actions">
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        onClick={() => void startEngine()}
                        disabled={startingEngine}
                      >
                        {startingEngine ? "Starting…" : "Start engine"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() => void loadModels()}
                      >
                        Try again
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {!models && !modelsError && <p className="pane-note">Loading models…</p>}

              {models && (
                <div className="setup-model-list">
                  {visionModels.map((m) => {
                    const active =
                      activeLocalId === m.id &&
                      m.installed &&
                      state.settings.model_mode === "local";
                    const downloading = pull?.state === "downloading" && pull.id === m.id;
                    const failed = pull?.state === "error" && pull.id === m.id;
                    const busy = busyModel === m.id;
                    return (
                      <div key={m.id} className={`model-card ${active ? "is-active" : ""}`}>
                        <div className="model-top">
                          <span className="model-name">{m.name}</span>
                          <span className="model-badges">
                            {active && <span className="chip chip-accent">Active</span>}
                            {m.recommended && !active && <span className="chip">Recommended</span>}
                            {m.installed && !active && (
                              <span className="chip chip-ok">Installed</span>
                            )}
                          </span>
                        </div>
                        <p className="model-desc">{m.description}</p>
                        <div className="model-meta">
                          <span>{formatGB(m.size_gb)}</span>
                          <span>·</span>
                          <span>{m.license}</span>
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
                                style={{
                                  width: `${Math.max(4, Math.round((pull?.progress ?? 0) * 100))}%`,
                                }}
                              />
                            </div>
                            <span className="progress-label">
                              {pull?.message || "Downloading"}{" "}
                              {Math.round((pull?.progress ?? 0) * 100)}%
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
                              disabled={busy || pull?.state === "downloading"}
                              title={
                                pull?.state === "downloading"
                                  ? "A model download is already running. Wait for it to finish."
                                  : undefined
                              }
                              onClick={() => void pullModel(m.id)}
                            >
                              <IconDownload size={13} /> Download {formatGB(m.size_gb)}
                            </button>
                          )}
                          {m.installed && !active && (
                            <button
                              type="button"
                              className="btn btn-sm"
                              disabled={busy}
                              onClick={() => void selectLocal(m.id)}
                            >
                              {busy ? "Switching…" : "Use this model"}
                            </button>
                          )}
                          {active && <span className="setup-ok">Sidekick uses this model.</span>}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {models && !anyInstalled && !modelsError && (
                <p className="setup-hint is-warn">
                  <IconInfo size={12} /> No model is installed yet. Press Download above, or
                  download one later in Settings → Models.
                </p>
              )}
              <p className="setup-hint">
                <IconInfo size={12} /> You can switch models or add a cloud key later in Settings.
              </p>
            </div>
          </section>

          {/* 3 - Ready */}
          <section className="setup-slide" aria-hidden={step !== 3}>
            <div className="setup-slide-inner">
              <span className="setup-kicker">Ready</span>
              <h2 className="setup-title">You&apos;re all set</h2>
              <p className="setup-lead">Sidekick is ready to use.</p>
              <ul className="setup-points">
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>The floating Sidekick icon</strong> sits on your screen. Drag it to
                    move it.
                  </div>
                </li>
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>
                      Hold the icon
                      {state.settings.hold_key && state.settings.hold_key !== "off"
                        ? ` or hold ${HOLD_KEY_NAMES[state.settings.hold_key] ?? "Command"}`
                        : ""}{" "}
                      to talk.
                    </strong>{" "}
                    Let go to send. A short press on the icon opens this panel.
                  </div>
                </li>
                <li>
                  <IconCheck size={15} />
                  <div>
                    <strong>Type a task</strong> in the box and watch every step. Pause or stop at
                    any time.
                  </div>
                </li>
              </ul>
              {allPermsOn ? (
                <div className="setup-note-ok">
                  <IconCheck size={14} /> Permissions are on. You are ready to go.
                </div>
              ) : (
                <p className="setup-hint is-warn">
                  <IconInfo size={12} /> Some permissions are still off. You can turn them on
                  later in Settings → Permissions.
                </p>
              )}
              <p className="setup-hint">
                <IconInfo size={12} /> You can change models, voice, safety, and permissions in
                Settings at any time.
              </p>
              {finishError && (
                <p className="setup-hint is-warn" role="alert">
                  <IconAlert size={12} /> {finishError}
                </p>
              )}
            </div>
          </section>
        </div>
      </div>

      <footer className="setup-foot">
        {step > 0 ? (
          <button
            type="button"
            className="btn btn-ghost btn-sm setup-back"
            onClick={() => setStep((s) => Math.max(0, s - 1))}
          >
            Back
          </button>
        ) : (
          <span className="setup-back-spacer" aria-hidden="true" />
        )}
        <div className="setup-dots" aria-label={`Step ${step + 1} of ${STEPS.length}`}>
          {STEPS.map((name, i) => (
            <button
              key={name}
              type="button"
              className={`setup-dot ${i === step ? "is-active" : ""} ${i < step ? "is-done" : ""}`}
              aria-label={`Go to step ${i + 1}: ${name}`}
              aria-current={i === step ? "step" : undefined}
              onClick={() => setStep(i)}
            />
          ))}
        </div>
        {step < STEPS.length - 1 ? (
          <button
            type="button"
            className="btn btn-primary btn-sm setup-next"
            onClick={() => setStep((s) => Math.min(STEPS.length - 1, s + 1))}
          >
            Continue
          </button>
        ) : (
          <button
            type="button"
            className="btn btn-primary btn-sm setup-next"
            onClick={() => void finish()}
            disabled={finishing}
          >
            {finishing ? "Saving…" : "Start using Sidekick"}
          </button>
        )}
      </footer>
    </div>
  );
}
