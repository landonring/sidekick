// Typed wrappers for the Rust backend (Tauri commands and events).
// Every name and payload shape here mirrors docs/CONTRACTS.md.
import { invoke, isTauri } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";

export { isTauri, emit };

/* ------------------------------------------------------------------ */
/* Types                                                               */
/* ------------------------------------------------------------------ */

export type TaskStatus =
  | "idle"
  | "running"
  | "paused"
  | "waiting_confirm"
  | "waiting_answer"
  | "stopping";

export type ActionName =
  | "click"
  | "double_click"
  | "right_click"
  | "drag"
  | "scroll"
  | "type"
  | "key"
  | "hotkey"
  | "wait"
  | "done"
  | "next_step"
  | "ask"
  | "browser"
  | "annotate"
  | "open_app";

export interface AnnotationShape {
  kind: "box" | "arrow" | "label" | "circle";
  x?: number;
  y?: number;
  x2?: number;
  y2?: number;
  text?: string;
}

export interface Action {
  action: ActionName;
  x?: number;
  y?: number;
  x2?: number;
  y2?: number;
  text?: string;
  key?: string;
  keys?: string[];
  direction?: string;
  amount?: number;
  seconds?: number;
  command?: string;
  args?: Record<string, unknown>;
  question?: string;
  app?: string;
  say?: string;
  annotation?: AnnotationShape;
}

export interface PlanStep {
  id: number;
  title: string;
  status?: "pending" | "active" | "done" | "failed" | "stopped";
}

export interface CloudKeyMeta {
  id: string;
  provider: string;
  name: string;
  last4: string;
  enabled: boolean;
  created_at: string;
}

export interface CloudTestResult {
  ok: boolean;
  vision: boolean | null;
  kind: string;
  latency_ms: number;
  message: string;
}

export interface CustomCloud {
  base_url: string;
  model: string;
}

export interface Settings {
  always_on_top: boolean;
  confirm_mode: "risky" | "all" | "never";
  blocklist: string[];
  panel_width: number;
  voice_enabled: boolean;
  max_steps: number;
  fast_mode: boolean;
  model_mode: "local" | "cloud";
  active_local: string;
  active_provider: string;
  active_cloud_model: string;
  cloud_ack: boolean;
  cloud_keys: CloudKeyMeta[];
  cloud_tests: Record<string, CloudTestResult>;
  custom_cloud: CustomCloud;
  setup_done: boolean;
  hold_key: "cmd" | "opt" | "ctrl" | "shift" | "off";
  hide_icon: boolean;
  tts_voice: string;
  tts_muted: boolean;
}

export interface Permissions {
  accessibility: boolean;
  screen: boolean;
  microphone: boolean;
}

export interface EngineState {
  running: boolean;
  ready: boolean;
  backend: string;
  error: string | null;
}

export interface UpdateBadge {
  available: boolean;
  version: string | null;
  url: string | null;
  notes: string;
}

export interface AppState {
  version: string;
  status: TaskStatus;
  teach_mode: boolean;
  engine: EngineState;
  permissions: Permissions;
  extension: { connected: boolean };
  settings: Settings;
  update: UpdateBadge;
}

export interface UpdateInfo {
  available: boolean;
  current: string;
  latest: string | null;
  url: string | null;
  notes: string | null;
  error: string | null;
}

export interface EngineHealth {
  ok: boolean;
  version: string;
  hardware: {
    arch: string;
    apple_silicon: boolean;
    ram_gb: number;
    chip: string;
  };
  backend: { name: string; ready: boolean; error: string | null };
}

export type ModelKind = "vision" | "fast" | "planner" | "stt";

export interface ModelInfo {
  id: string;
  name: string;
  kind: ModelKind;
  size_gb: number;
  installed: boolean;
  recommended: boolean;
  description: string;
  license: string;
}

export interface PullState {
  id: string | null;
  state: "idle" | "downloading" | "done" | "error";
  progress: number;
  message: string;
}

export interface ModelsResponse {
  backend: { name: string; ready: boolean; error: string | null };
  active: Record<ModelKind, string>;
  catalog: ModelInfo[];
  pull: PullState;
}

export interface SttResult {
  text: string;
  final: boolean;
}

export interface TtsVoice {
  id: string;
  label: string;
  description: string;
  language?: string;
  rate?: number;
}

export interface TtsVoicesResponse {
  voices: TtsVoice[];
  default?: string;
}

export interface TtsStatus {
  ready: boolean;
  loading: boolean;
  mode?: string;
  model: string | null;
  voices?: string[];
  error: string | null;
  progress?: number | null;
  max_text_chars?: number;
}

export interface TtsSpeakResult {
  ok: boolean;
  played?: boolean;
  stopped?: boolean;
  superseded?: boolean;
  muted?: boolean;
  skipped?: boolean;
  voice?: string;
}

export interface CapturedScreen {
  image_b64: string;
  width: number;
  height: number;
  screen_w: number;
  screen_h: number;
}

export interface CursorEvent {
  id: string;
  x: number;
  y: number;
  x2?: number;
  y2?: number;
  kind: string;
  ttl_ms?: number;
  travel_ms?: number;
  from_x?: number;
  from_y?: number;
}

export interface AnnotationEvent extends AnnotationShape {
  id: string;
  color?: string;
  ttl_ms?: number;
  screen?: { w: number; h: number };
}

/* ---------------- Cloud providers (v0.2) ---------------- */

export interface ProviderModel {
  id: string;
  label: string;
  recommended?: boolean;
}

export interface CloudProviderInfo {
  id: string;
  label: string;
  short: string;
  key_url: string;
  docs_url: string;
  base_url: string;
  models: ProviderModel[];
  model_editable: boolean;
  model_placeholder: string;
  vision: { images: boolean | null; verified: string; note: string };
  screen_control: { supported: boolean | null; how: string; note: string };
  free_tier: { available: boolean | null; note: string };
  data_warning: string;
  quota_scope: string;
  quota_note: string;
  custom: boolean;
}

export interface CloudProvidersResponse {
  providers: CloudProviderInfo[];
}

export interface CloudKeysAddResponse {
  state: AppState;
  quota_note: string | null;
}

export interface CloudModelsFetchResponse {
  ok: boolean;
  models: string[];
  message: string;
}

export interface SelectModelArgs {
  mode: "local" | "cloud";
  local?: string;
  provider?: string;
  model?: string;
  acknowledge?: boolean;
}

/* Task events (event name: "task-event") */
export type TaskEvent =
  | { type: "plan"; task_id: string; summary: string; steps: PlanStep[] }
  | {
      type: "step";
      task_id?: string;
      step_id: number;
      title: string;
      status: "active" | "done" | "failed";
    }
  | { type: "action"; task_id?: string; step_id?: number; action: Action; say?: string }
  | { type: "result"; task_id?: string; step_id?: number; ok: boolean; detail?: string }
  | { type: "status"; task_id?: string; status: TaskStatus; message?: string }
  | {
      type: "confirm";
      task_id?: string;
      id: string;
      action: Action;
      goal: string;
      risky: boolean;
      reasons: string[];
    }
  | { type: "question"; task_id?: string; id: string; question: string; goal: string }
  | { type: "done"; task_id: string; ok: boolean; summary: string }
  | { type: "error"; message: string; task_id?: string }
  | { type: "note"; task_id?: string; text: string };

/* ------------------------------------------------------------------ */
/* Low-level helpers                                                   */
/* ------------------------------------------------------------------ */

export async function invokeSafe<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(cmd, args);
}

/** Subscribe to a Tauri event. Returns a no-op unsubscribe outside Tauri. */
export async function onEvent<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  try {
    const un = await listen<T>(name, (e) => handler(e.payload));
    return un;
  } catch {
    return () => {};
  }
}

/** Emit an app-wide event (reaches all windows and Rust). Safe outside Tauri. */
export async function broadcast(name: string, payload?: unknown): Promise<void> {
  if (!isTauri()) return;
  try {
    await emit(name, payload);
  } catch {
    /* ignore */
  }
}

/* ------------------------------------------------------------------ */
/* Commands                                                            */
/* ------------------------------------------------------------------ */

export const api = {
  getState: () => invokeSafe<AppState>("get_state"),
  setSettings: (patch: Partial<Settings>) =>
    invokeSafe<AppState>("set_settings", { patch }),

  startTask: (goal: string, mode: "act" | "teach") =>
    invokeSafe<{ task_id: string }>("start_task", { goal, mode }),
  stopTask: () => invokeSafe<{ ok: boolean }>("stop_task"),
  pauseTask: () => invokeSafe<{ ok: boolean }>("pause_task"),
  resumeTask: () => invokeSafe<{ ok: boolean }>("resume_task"),
  confirmAction: (id: string, approved: boolean) =>
    invokeSafe<{ ok: boolean }>("confirm_action", { id, approved }),
  answerQuestion: (id: string, answer: string) =>
    invokeSafe<{ ok: boolean }>("answer_question", { id, answer }),
  setTeachMode: (enabled: boolean) =>
    invokeSafe<{ ok: boolean }>("set_teach_mode", { enabled }),

  checkPermissions: () => invokeSafe<Permissions>("check_permissions"),
  openPermissionSettings: (kind: "accessibility" | "screen" | "microphone") =>
    invokeSafe<{ ok: boolean }>("open_permission_settings", { kind }),
  requestMicrophone: () =>
    invokeSafe<{ ok: boolean; status: number }>("request_microphone"),
  repairPermission: (kind: "accessibility" | "screen" | "microphone") =>
    invokeSafe<{ ok: boolean; reset: boolean }>("repair_permission", { kind }),
  showMain: () => invokeSafe<{ ok: boolean }>("show_main"),
  barSetPill: (expanded: boolean) =>
    invokeSafe<{ ok: boolean }>("bar_set_pill", { expanded }),
  barDragBegin: () => invokeSafe<{ x: number; y: number }>("bar_drag_begin"),
  barDragTo: (x: number, y: number) =>
    invokeSafe<{ ok: boolean }>("bar_drag_to", { x, y }),
  barDragEnd: () => invokeSafe<{ ok: boolean }>("bar_drag_end"),
  captureScreen: () => invokeSafe<CapturedScreen>("capture_screen"),

  engineEnsure: () =>
    invokeSafe<{ ok: boolean; error: string | null }>("engine_ensure"),
  engineHealth: () => invokeSafe<EngineHealth>("engine_health"),
  modelsGet: () => invokeSafe<ModelsResponse>("models_get"),
  modelsPull: (id: string) => invokeSafe<ModelsResponse>("models_pull", { id }),
  modelsSetActive: (patch: Partial<Record<ModelKind, string>>) =>
    invokeSafe<ModelsResponse>("models_set_active", { patch }),

  // Tauri converts snake_case Rust args to camelCase in JS. Send both keys so
  // the call works whichever rename mode the command uses.
  sttTranscribe: (audio_b64: string, mime: string, final: boolean) =>
    invokeSafe<SttResult>("stt_transcribe", {
      audio_b64,
      audioB64: audio_b64,
      mime,
      final,
    }),
  sttStatus: () =>
    invokeSafe<{ ready: boolean; model: string | null; error: string | null }>("stt_status"),

  ttsStatus: () => invokeSafe<TtsStatus>("tts_status"),
  ttsVoices: () => invokeSafe<TtsVoicesResponse>("tts_voices"),
  ttsSpeak: (text: string, voice?: string, speed?: number) =>
    invokeSafe<TtsSpeakResult>("tts_speak", { text, voice, speed }),

  checkUpdate: () => invokeSafe<UpdateInfo>("check_update"),
  installUpdate: () =>
    invokeSafe<{ ok: boolean; message: string }>("install_update"),
  openUrl: (url: string) => invokeSafe<{ ok: boolean }>("open_url", { url }),

  /* ---------------- Cloud providers + Keychain keys (v0.2) ---------------- */

  cloudProviders: () => invokeSafe<CloudProvidersResponse>("cloud_providers"),

  cloudKeysAdd: (provider: string, name: string, key: string) =>
    invokeSafe<CloudKeysAddResponse>("cloud_keys_add", { provider, name, key }),

  cloudKeysUpdate: (id: string, patch: { name?: string; enabled?: boolean }) =>
    invokeSafe<AppState>("cloud_keys_update", { id, patch }),

  cloudKeysRemove: (id: string) =>
    invokeSafe<AppState>("cloud_keys_remove", { id }),

  cloudKeysReorder: (provider: string, ids: string[]) =>
    invokeSafe<AppState>("cloud_keys_reorder", { provider, ids }),

  cloudKeysTest: (id: string, model?: string) =>
    invokeSafe<CloudTestResult>("cloud_keys_test", { id, model }),

  cloudModelsFetch: (provider: string) =>
    invokeSafe<CloudModelsFetchResponse>("cloud_models_fetch", { provider }),

  cloudCustomSet: (base_url: string, model: string) =>
    invokeSafe<AppState>("cloud_custom_set", { base_url, model }),

  selectModel: (args: SelectModelArgs) =>
    invokeSafe<AppState>("select_model", {
      mode: args.mode,
      local: args.local,
      provider: args.provider,
      model: args.model,
      acknowledge: args.acknowledge,
    }),
};
