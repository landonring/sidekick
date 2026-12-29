// Chat side panel (window label "main").
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { api, broadcast, onEvent } from "../lib/api";
import type {
  Action,
  EngineHealth,
  ModelsResponse,
  PlanStep,
  Settings,
  TaskEvent,
  TaskStatus,
  UpdateInfo,
} from "../lib/api";
import {
  backendLabel,
  describeAction,
  prefersReducedMotion,
  shortModelName,
  uid,
} from "../lib/format";
import { DEMO_HEALTH, DEMO_MODELS } from "../lib/demo";
import { useAppState } from "../hooks/useAppState";
import PlanCard from "./PlanCard";
import { ConfirmCard, QuestionCard } from "./ConfirmCard";
import CommandPalette, { type PaletteCommand } from "./CommandPalette";
import SettingsPanel, { type SettingsTab } from "./SettingsPanel";
import SetupWizard from "./SetupWizard";
import {
  IconAlert,
  IconCheck,
  IconChevronRight,
  IconClock,
  IconGlobe,
  IconHand,
  IconHelp,
  IconInfo,
  IconKeyboard,
  IconPause,
  IconPlay,
  IconPointer,
  IconRefresh,
  IconScroll,
  IconSend,
  IconSettings,
  IconSparkle,
  IconStop,
  IconUpdate,
  IconX,
  LogoMark,
} from "./icons";
import type { ActionIconName } from "../lib/format";

/* ------------------------------------------------------------------ */
/* Thread items                                                        */
/* ------------------------------------------------------------------ */

type ThreadItem =
  | { id: string; kind: "user"; text: string; ts: number }
  | { id: string; kind: "plan"; taskId: string; summary: string; steps: PlanStep[]; ts: number }
  | { id: string; kind: "action"; step_id?: number; action: Action; say?: string; ts: number }
  | { id: string; kind: "result"; ok: boolean; detail?: string; ts: number }
  | { id: string; kind: "status"; message: string; ts: number }
  | { id: string; kind: "note"; text: string; ts: number }
  | { id: string; kind: "error"; message: string; ts: number }
  | { id: string; kind: "done"; ok: boolean; summary: string; ts: number }
  | {
      id: string;
      kind: "confirm";
      confirmId: string;
      action: Action;
      goal: string;
      risky: boolean;
      reasons: string[];
      resolved?: boolean;
      approved?: boolean;
      ts: number;
    }
  | {
      id: string;
      kind: "question";
      questionId: string;
      question: string;
      goal: string;
      resolved?: boolean;
      answer?: string;
      ts: number;
    };

const MAX_ITEMS = 300;

const CLOUD_SHORT: Record<string, string> = {
  gemini: "Gemini",
  groq: "Groq",
  openai: "OpenAI",
  openrouter: "OpenRouter",
  custom: "Other",
};

const STATUS_LABEL: Record<TaskStatus, string> = {
  idle: "Ready",
  running: "Working",
  paused: "Paused",
  waiting_confirm: "Waiting for your OK",
  waiting_answer: "Waiting for your answer",
  stopping: "Stopping…",
};

const HOLD_KEY_NAMES: Record<string, string> = {
  cmd: "Command",
  opt: "Option",
  ctrl: "Control",
  shift: "Shift",
};

const SUGGESTIONS: Array<{ label: string; mode: "act" | "teach" }> = [
  { label: "Open Notes and start a new note", mode: "act" },
  { label: "Open Chrome and search for the weather", mode: "act" },
  { label: "Show me how to save a file", mode: "teach" },
];

/* ------------------------------------------------------------------ */
/* Main view                                                           */
/* ------------------------------------------------------------------ */

export default function MainView() {
  const { state, demo, refresh, updateSettings } = useAppState();

  const [items, setItems] = useState<ThreadItem[]>([]);
  const [input, setInput] = useState("");
  const [mode, setMode] = useState<"act" | "teach">("act");
  const [settingsTab, setSettingsTab] = useState<SettingsTab | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [statusMessage, setStatusMessage] = useState("");
  const [demoBusy, setDemoBusy] = useState(false);
  const [onboardDismissed, setOnboardDismissed] = useState(false);
  const [rechecking, setRechecking] = useState(false);
  const [models, setModels] = useState<ModelsResponse | null>(null);
  const [health, setHealth] = useState<EngineHealth | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [resizing, setResizing] = useState(false);

  const threadRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const demoTimers = useRef<number[]>([]);
  const busyRef = useRef(false);
  const submitRef = useRef<(text: string, modeOverride?: "act" | "teach") => void>(() => {});

  const reduceMotion = prefersReducedMotion();
  const status: TaskStatus = demo ? (demoBusy ? "running" : "idle") : state.status;
  const busy = status !== "idle";

  /* ---------------- settings sync: teach mode ---------------- */
  useEffect(() => {
    setMode(state.teach_mode ? "teach" : "act");
  }, [state.teach_mode]);

  /* ---------------- engine info for the header badge ---------------- */
  useEffect(() => {
    if (demo) {
      setHealth(DEMO_HEALTH);
      setModels(DEMO_MODELS);
      return undefined;
    }
    let alive = true;
    void Promise.allSettled([api.engineHealth(), api.modelsGet()]).then(([h, m]) => {
      if (!alive) return;
      setHealth(h.status === "fulfilled" ? h.value : null);
      setModels(m.status === "fulfilled" ? m.value : null);
    });
    return () => {
      alive = false;
    };
  }, [
    demo,
    state.engine.ready,
    state.engine.backend,
    state.status === "idle",
    state.settings.model_mode,
    state.settings.active_local,
    state.settings.active_provider,
    state.settings.active_cloud_model,
  ]);

  /* ---------------- apply a task event to the thread ---------------- */
  const applyEvent = useCallback((e: TaskEvent) => {
    switch (e.type) {
      case "plan": {
        setStatusMessage("");
        const steps: PlanStep[] = (e.steps ?? []).map((s) => ({
          ...s,
          status: s.status ?? "pending",
        }));
        setItems((prev) => {
          const idx = prev.findIndex(
            (i) => i.kind === "plan" && i.taskId === (e.task_id ?? ""),
          );
          const base: ThreadItem = {
            id: `plan-${e.task_id || "task"}`,
            kind: "plan",
            taskId: e.task_id ?? "",
            summary: e.summary ?? "",
            steps,
            ts: Date.now(),
          };
          const next = idx >= 0 ? prev.map((it, i) => (i === idx ? base : it)) : [...prev, base];
          return next.slice(-MAX_ITEMS);
        });
        break;
      }
      case "step": {
        setItems((prev) => {
          let planIdx = -1;
          for (let i = prev.length - 1; i >= 0; i--) {
            if (prev[i].kind === "plan") {
              planIdx = i;
              break;
            }
          }
          if (planIdx < 0) return prev;
          return prev.map((it, i) => {
            if (i !== planIdx || it.kind !== "plan") return it;
            return {
              ...it,
              steps: it.steps.map((s) =>
                s.id === e.step_id ? { ...s, title: e.title || s.title, status: e.status } : s,
              ),
            };
          });
        });
        break;
      }
      case "action": {
        setItems((prev) =>
          [
            ...prev,
            {
              id: uid("act"),
              kind: "action",
              step_id: e.step_id,
              action: e.action,
              say: e.say ?? e.action?.say,
              ts: Date.now(),
            } as ThreadItem,
          ].slice(-MAX_ITEMS),
        );
        break;
      }
      case "result": {
        setItems((prev) =>
          [
            ...prev,
            {
              id: uid("res"),
              kind: "result",
              ok: Boolean(e.ok),
              detail: e.detail,
              ts: Date.now(),
            } as ThreadItem,
          ].slice(-MAX_ITEMS),
        );
        break;
      }
      case "status": {
        setStatusMessage(e.message ?? "");
        break;
      }
      case "note": {
        const text = (e.text ?? "").trim();
        if (text) {
          setItems((prev) =>
            [
              ...prev,
              { id: uid("note"), kind: "note", text, ts: Date.now() } as ThreadItem,
            ].slice(-MAX_ITEMS),
          );
        }
        break;
      }
      case "confirm": {
        setStatusMessage("");
        setItems((prev) =>
          [
            ...prev,
            {
              id: uid("cf"),
              kind: "confirm",
              confirmId: e.id,
              action: e.action,
              goal: e.goal ?? "",
              risky: Boolean(e.risky),
              reasons: e.reasons ?? [],
              ts: Date.now(),
            } as ThreadItem,
          ].slice(-MAX_ITEMS),
        );
        break;
      }
      case "question": {
        setStatusMessage("");
        setItems((prev) =>
          [
            ...prev,
            {
              id: uid("q"),
              kind: "question",
              questionId: e.id,
              question: e.question ?? "",
              goal: e.goal ?? "",
              ts: Date.now(),
            } as ThreadItem,
          ].slice(-MAX_ITEMS),
        );
        break;
      }
      case "done": {
        setStatusMessage("");
        setDemoBusy(false);
        setItems((prev) => {
          const updated = prev.map((it): ThreadItem => {
            if (it.kind === "plan") {
              if (e.task_id && it.taskId !== e.task_id) return it;
              return {
                ...it,
                steps: it.steps.map((s): PlanStep =>
                  s.status === "active"
                    ? { ...s, status: e.ok ? "done" : "stopped" }
                    : s,
                ),
              };
            }
            if (it.kind === "confirm" && !it.resolved) return { ...it, resolved: true };
            if (it.kind === "question" && !it.resolved) return { ...it, resolved: true };
            return it;
          });
          return [
            ...updated,
            {
              id: uid("done"),
              kind: "done",
              ok: Boolean(e.ok),
              summary: e.summary ?? "",
              ts: Date.now(),
            } as ThreadItem,
          ].slice(-MAX_ITEMS);
        });
        break;
      }
      case "error": {
        setDemoBusy(false);
        setItems((prev) =>
          [
            ...prev,
            { id: uid("err"), kind: "error", message: e.message ?? "Unknown error", ts: Date.now() } as ThreadItem,
          ].slice(-MAX_ITEMS),
        );
        break;
      }
      default:
        break;
    }
  }, []);

  /* ---------------- backend events ---------------- */
  useEffect(() => {
    if (demo) return undefined;
    let alive = true;
    const unsubs: Array<() => void> = [];
    const sub = async <T,>(name: string, fn: (p: T) => void) => {
      const un = await onEvent<T>(name, (p) => {
        if (alive) fn(p);
      });
      unsubs.push(un);
    };
    void sub<TaskEvent>("task-event", (ev) => applyEvent(ev));
    void sub<{ text?: string }>("voice-transcript", (p) => {
      const text = (p?.text ?? "").trim();
      if (!text) return;
      if (busyRef.current) {
        // A task is already running: keep the words in the box so nothing is lost.
        setInput((prev) => (prev.trim() ? prev.replace(/\s+$/, "") + " " + text : text));
        window.requestAnimationFrame(() => textareaRef.current?.focus());
        return;
      }
      // "Release to send": start the task at once, even if the panel is hidden.
      setInput("");
      submitRef.current(text);
    });
    return () => {
      alive = false;
      unsubs.forEach((u) => u());
    };
  }, [demo, applyEvent]);

  /* ---------------- auto-scroll the thread ---------------- */
  useEffect(() => {
    const el = threadRef.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: reduceMotion ? "auto" : "smooth" });
  }, [items, busy, reduceMotion]);

  /* ---------------- textarea auto-grow ---------------- */
  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 132)}px`;
  }, [input]);

  /* ---------------- demo task simulation ---------------- */
  const clearDemoTimers = useCallback(() => {
    demoTimers.current.forEach((t) => window.clearTimeout(t));
    demoTimers.current = [];
  }, []);

  useEffect(() => clearDemoTimers, [clearDemoTimers]);

  const startDemo = useCallback(
    (taskMode: "act" | "teach") => {
      clearDemoTimers();
      setDemoBusy(true);
      const at = (ms: number, fn: () => void) => {
        demoTimers.current.push(window.setTimeout(fn, ms));
      };
      const taskId = "demo";
      if (taskMode === "teach") {
        at(220, () =>
          applyEvent({
            type: "plan",
            task_id: taskId,
            summary: "Show you how to open a new note in Notes.",
            steps: [
              { id: 1, title: "Find Notes in the Dock" },
              { id: 2, title: "Point at the New Note button" },
            ],
          }),
        );
        at(520, () => applyEvent({ type: "step", step_id: 1, title: "Find Notes in the Dock", status: "active" }));
        at(820, () =>
          applyEvent({
            type: "action",
            step_id: 1,
            action: { action: "annotate", x: 60, y: 880, x2: 130, y2: 960, text: "Notes", say: "This icon is Notes." },
            say: "This icon is Notes.",
          }),
        );
        at(1250, () => applyEvent({ type: "result", step_id: 1, ok: true, detail: "Marked the Notes icon." }));
        at(1300, () => applyEvent({ type: "step", step_id: 1, title: "Find Notes in the Dock", status: "done" }));
        at(1360, () =>
          applyEvent({ type: "step", step_id: 2, title: "Point at the New Note button", status: "active" }),
        );
        at(1700, () =>
          applyEvent({
            type: "action",
            step_id: 2,
            action: {
              action: "annotate",
              x: 90,
              y: 110,
              x2: 170,
              y2: 150,
              text: "New Note",
              say: "Click here, or press ⌘N.",
            },
            say: "Click here, or press ⌘N.",
          }),
        );
        at(2150, () => applyEvent({ type: "result", step_id: 2, ok: true, detail: "Marked the New Note button." }));
        at(2200, () => applyEvent({ type: "step", step_id: 2, title: "Point at the New Note button", status: "done" }));
        at(2450, () =>
          applyEvent({
            type: "done",
            task_id: taskId,
            ok: true,
            summary: "Showed you where to click. Turn off Teach me to let Sidekick do it for you.",
          }),
        );
        return;
      }
      at(220, () =>
        applyEvent({
          type: "plan",
          task_id: taskId,
          summary: "Open Notes and write a short note.",
          steps: [
            { id: 1, title: "Open Notes" },
            { id: 2, title: "Create a new note" },
            { id: 3, title: "Type the note" },
          ],
        }),
      );
      at(560, () => applyEvent({ type: "step", step_id: 1, title: "Open Notes", status: "active" }));
      at(860, () =>
        applyEvent({
          type: "action",
          step_id: 1,
          action: { action: "click", x: 85, y: 905, say: "Opening Notes from the Dock." },
          say: "Opening Notes from the Dock.",
        }),
      );
      at(1250, () => applyEvent({ type: "result", step_id: 1, ok: true, detail: "Notes is open." }));
      at(1300, () => applyEvent({ type: "step", step_id: 1, title: "Open Notes", status: "done" }));
      at(1360, () =>
        applyEvent({ type: "step", step_id: 2, title: "Create a new note", status: "active" }),
      );
      at(1660, () =>
        applyEvent({
          type: "action",
          step_id: 2,
          action: { action: "hotkey", keys: ["cmd", "n"], say: "Starting a new note." },
          say: "Starting a new note.",
        }),
      );
      at(2050, () => applyEvent({ type: "result", step_id: 2, ok: true, detail: "A blank note is ready." }));
      at(2100, () => applyEvent({ type: "step", step_id: 2, title: "Create a new note", status: "done" }));
      at(2160, () => applyEvent({ type: "step", step_id: 3, title: "Type the note", status: "active" }));
      at(2460, () =>
        applyEvent({
          type: "action",
          step_id: 3,
          action: {
            action: "type",
            text: "Groceries: oat milk, bananas, coffee.",
            say: "Typing the note.",
          },
          say: "Typing the note.",
        }),
      );
      at(2920, () => applyEvent({ type: "result", step_id: 3, ok: true, detail: "The text is in the note." }));
      at(2970, () => applyEvent({ type: "step", step_id: 3, title: "Type the note", status: "done" }));
      at(3080, () =>
        applyEvent({ type: "action", step_id: 3, action: { action: "done", say: "The note is saved." }, say: "The note is saved." }),
      );
      at(3300, () => applyEvent({ type: "result", step_id: 3, ok: true, detail: "Notes saves it on its own." }));
      at(3520, () =>
        applyEvent({
          type: "done",
          task_id: taskId,
          ok: true,
          summary: "Opened Notes and typed the note. Notes saves it automatically.",
        }),
      );
    },
    [applyEvent, clearDemoTimers],
  );

  /* ---------------- task control ---------------- */
  const submit = async (text?: string, modeOverride?: "act" | "teach") => {
    const goal = (text ?? input).trim();
    if (!goal || busy) return;
    const useMode = modeOverride ?? mode;
    if (modeOverride) setMode(modeOverride);
    setInput("");
    setStatusMessage("");
    setItems((prev) =>
      [...prev, { id: uid("u"), kind: "user", text: goal, ts: Date.now() } as ThreadItem].slice(-MAX_ITEMS),
    );
    if (demo) {
      startDemo(useMode);
      return;
    }
    try {
      if ((useMode === "teach") !== state.teach_mode) {
        await api.setTeachMode(useMode === "teach");
      }
      await api.startTask(goal, useMode);
    } catch (err) {
      const message = String(err);
      setItems((prev) =>
        [
          ...prev,
          { id: uid("err"), kind: "error", message, ts: Date.now() } as ThreadItem,
        ].slice(-MAX_ITEMS),
      );
      // The panel may be hidden (voice send): show the failure on the bar too.
      void broadcast("bar-notice", { text: message.slice(0, 90) });
    }
  };

  busyRef.current = busy;
  submitRef.current = (text, modeOverride) => {
    void submit(text, modeOverride);
  };

  const stop = useCallback(async () => {
    if (demo) {
      clearDemoTimers();
      setDemoBusy(false);
      setItems((prev) =>
        [
          ...prev,
          { id: uid("done"), kind: "done", ok: false, summary: "Stopped.", ts: Date.now() } as ThreadItem,
        ].slice(-MAX_ITEMS),
      );
      return;
    }
    try {
      await api.stopTask();
    } catch (err) {
      setItems((prev) => [
        ...prev,
        { id: uid("err"), kind: "error", message: String(err), ts: Date.now() } as ThreadItem,
      ]);
    }
  }, [demo, clearDemoTimers]);

  const pauseOrResume = async () => {
    if (demo) return;
    try {
      if (status === "paused") await api.resumeTask();
      else await api.pauseTask();
    } catch (err) {
      setItems((prev) => [
        ...prev,
        { id: uid("err"), kind: "error", message: String(err), ts: Date.now() } as ThreadItem,
      ]);
    }
  };

  const changeMode = (next: "act" | "teach") => {
    setMode(next);
    if (demo) return;
    void api.setTeachMode(next === "teach").catch(() => {
      /* state-changed will correct the UI */
    });
  };

  const answerConfirm = async (itemId: string, confirmId: string, approved: boolean) => {
    if (!demo) {
      try {
        await api.confirmAction(confirmId, approved);
      } catch (err) {
        setItems((prev) => [
          ...prev,
          { id: uid("err"), kind: "error", message: String(err), ts: Date.now() } as ThreadItem,
        ]);
        return;
      }
    }
    setItems((prev) =>
      prev.map((it) =>
        it.kind === "confirm" && it.id === itemId ? { ...it, resolved: true, approved } : it,
      ),
    );
  };

  const answerQuestion = async (itemId: string, questionId: string, answer: string) => {
    if (!demo) {
      try {
        await api.answerQuestion(questionId, answer);
      } catch (err) {
        setItems((prev) => [
          ...prev,
          { id: uid("err"), kind: "error", message: String(err), ts: Date.now() } as ThreadItem,
        ]);
        return;
      }
    }
    setItems((prev) =>
      prev.map((it) =>
        it.kind === "question" && it.id === itemId ? { ...it, resolved: true, answer } : it,
      ),
    );
  };

  const clearThread = () => {
    if (demo) {
      clearDemoTimers();
      setDemoBusy(false);
    }
    setItems([]);
    setStatusMessage("");
  };

  /* ---------------- onboarding ---------------- */
  const missingPermissions =
    !state.permissions.accessibility || !state.permissions.screen;
  const showOnboarding = missingPermissions && !onboardDismissed && !demo;
  const titleText = state.teach_mode ? "Teach me is on" : "Sidekick";

  const recheckPermissions = async () => {
    setRechecking(true);
    try {
      if (!demo) await api.checkPermissions();
      await refresh();
    } catch {
      /* ignore */
    } finally {
      setRechecking(false);
    }
  };

  /* ---------------- updates ---------------- */
  const checkUpdates = async () => {
    if (demo) {
      setSettingsTab("updates");
      return;
    }
    setCheckingUpdate(true);
    try {
      const res = await api.checkUpdate();
      setUpdateInfo(res);
      if (res.available) setSettingsTab("updates");
      await refresh();
    } catch {
      setSettingsTab("updates");
    } finally {
      setCheckingUpdate(false);
    }
  };
  const updateAvailable = Boolean(state.update.available || updateInfo?.available);
  const updateVersion = updateInfo?.latest ?? state.update.version;

  /* ---------------- keyboard shortcuts ---------------- */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSettingsTab(null);
        setPaletteOpen((v) => !v);
        return;
      }
      if (e.key === "Escape" && !paletteOpen && !settingsTab && busy && !e.repeat) {
        e.preventDefault();
        void stop();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, paletteOpen, settingsTab, stop]);

  /* ---------------- resize the panel from its right edge ---------------- */
  const startResize = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    e.preventDefault();
    const startX = e.clientX;
    const startWidth = window.innerWidth;
    setResizing(true);
    let finalWidth = startWidth;
    const onMove = async (ev: PointerEvent) => {
      const next = Math.max(360, Math.min(720, startWidth + (ev.clientX - startX)));
      finalWidth = next;
      try {
        const { getCurrentWindow, LogicalSize } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const size = win.innerSize ? await win.innerSize() : null;
        const h = size ? size.height / (window.devicePixelRatio || 1) : window.innerHeight;
        await win.setSize(new LogicalSize(next, h));
      } catch {
        /* ignore */
      }
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      setResizing(false);
      const width = Math.round(finalWidth);
      try {
        window.localStorage.setItem("sidekick.panel_width", String(width));
      } catch {
        /* ignore */
      }
      if (Math.abs(width - (state.settings.panel_width ?? 430)) > 2) {
        void updateSettings({ panel_width: width });
      }
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  /* ---------------- command palette ---------------- */
  const commands = useMemo<PaletteCommand[]>(() => {
    const openSettings = (tab: SettingsTab) => {
      setPaletteOpen(false);
      setSettingsTab(tab);
    };
    const list: PaletteCommand[] = [
      {
        id: "start",
        label: "Start a task",
        group: "Task",
        hint: "focus the message box",
        run: () => textareaRef.current?.focus(),
      },
      {
        id: "stop",
        label: "Stop task",
        group: "Task",
        shortcut: "⌘⇧Esc",
        run: () => void stop(),
      },
      {
        id: "pause",
        label: status === "paused" ? "Resume task" : "Pause task",
        group: "Task",
        run: () => void pauseOrResume(),
      },
      {
        id: "teach",
        label: state.teach_mode ? "Turn off Teach me" : "Turn on Teach me",
        group: "Mode",
        shortcut: "",
        run: () => changeMode(state.teach_mode ? "act" : "teach"),
      },
      {
        id: "clear",
        label: "Clear this thread",
        group: "Mode",
        run: () => clearThread(),
      },
      { id: "settings-models", label: "Settings: Models", group: "Settings", run: () => openSettings("models") },
      { id: "settings-voice", label: "Settings: Voice", group: "Settings", run: () => openSettings("voice") },
      { id: "settings-safety", label: "Settings: Safety", group: "Settings", run: () => openSettings("safety") },
      { id: "settings-perm", label: "Settings: Permissions", group: "Settings", run: () => openSettings("permissions") },
      { id: "settings-updates", label: "Settings: Updates", group: "Settings", run: () => openSettings("updates") },
      { id: "settings-cloud", label: "Settings: Cloud & keys", group: "Settings", run: () => openSettings("cloud") },
      {
        id: "check-updates",
        label: "Check for updates",
        group: "Help",
        run: () => void checkUpdates(),
      },
    ];
    return list;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.teach_mode, status, stop, demo, demoBusy]); // plus stable helpers below

  /* ---------------- render helpers ---------------- */
  const renderIcon = (name: ActionIconName) => {
    const size = 14;
    switch (name) {
      case "pointer":
        return <IconPointer size={size} />;
      case "keyboard":
        return <IconKeyboard size={size} />;
      case "scroll":
        return <IconScroll size={size} />;
      case "clock":
        return <IconClock size={size} />;
      case "globe":
        return <IconGlobe size={size} />;
      case "check":
        return <IconCheck size={size} />;
      case "help":
        return <IconHelp size={size} />;
      case "sparkle":
      default:
        return <IconSparkle size={size} />;
    }
  };

  const renderItem = (item: ThreadItem) => {
    switch (item.kind) {
      case "user":
        return (
          <div key={item.id} className="msg msg-user">
            <div className="msg-bubble">{item.text}</div>
          </div>
        );
      case "plan":
        return <PlanCard key={item.id} summary={item.summary} steps={item.steps} />;
      case "action": {
        const desc = describeAction(item.action);
        return (
          <div key={item.id} className="log-row">
            <span className="log-icon" aria-hidden="true">
              {renderIcon(desc.icon)}
            </span>
            <div className="log-body">
              <span className="log-text">{desc.text}</span>
              {desc.detail && <span className="log-detail">{desc.detail}</span>}
              {item.say && <span className="log-say">{item.say}</span>}
            </div>
          </div>
        );
      }
      case "result":
        return (
          <div key={item.id} className={`result-row ${item.ok ? "is-ok" : "is-fail"}`}>
            {item.ok ? <IconCheck size={12} /> : <IconX size={12} />}
            <span>
              {item.ok ? "Done" : "Failed"}
              {item.detail ? ` — ${item.detail}` : ""}
            </span>
          </div>
        );
      case "status":
        return (
          <div key={item.id} className="status-row">
            {item.message}
          </div>
        );
      case "note":
        return (
          <div key={item.id} className="thread-note" role="note">
            <IconInfo size={12} />
            <span>{item.text}</span>
          </div>
        );
      case "error":
        return (
          <div key={item.id} className="error-card" role="alert">
            <IconAlert size={14} />
            <div className="error-body">
              <span className="error-title">Something went wrong</span>
              <span className="error-text">{item.message}</span>
            </div>
          </div>
        );
      case "done":
        return (
          <div key={item.id} className={`done-card ${item.ok ? "is-ok" : "is-stopped"}`}>
            <span className="done-icon" aria-hidden="true">
              {item.ok ? <IconCheck size={13} /> : <IconStop size={11} />}
            </span>
            <div className="done-body">
              <span className="done-title">{item.ok ? "Task complete" : "Task stopped"}</span>
              {item.summary && <span className="done-summary">{item.summary}</span>}
            </div>
          </div>
        );
      case "confirm":
        return (
          <ConfirmCard
            key={item.id}
            action={item.action}
            goal={item.goal}
            risky={item.risky}
            reasons={item.reasons}
            resolved={item.resolved}
            approved={item.approved}
            onAnswer={(approved) => answerConfirm(item.id, item.confirmId, approved)}
          />
        );
      case "question":
        return (
          <QuestionCard
            key={item.id}
            question={item.question}
            goal={item.goal}
            resolved={item.resolved}
            answer={item.answer}
            onAnswer={(answer) => answerQuestion(item.id, item.questionId, answer)}
          />
        );
      default:
        return null;
    }
  };

  /* ---------------- header badge ---------------- */
  const backendName = backendLabel(health?.backend?.name ?? state.engine.backend);
  const visionName = models?.catalog.find((m) => m.id === models.active.vision)?.name;
  const localName =
    models?.catalog.find((m) => m.id === state.settings.active_local)?.name ?? visionName;
  const cloudActive = state.settings.model_mode === "cloud";
  const cloudProviderShort = cloudActive
    ? CLOUD_SHORT[state.settings.active_provider] ?? (state.settings.active_provider || "Cloud")
    : "";
  const headerBadge = demo
    ? "preview mode"
    : !state.engine.running
      ? "engine off"
      : cloudActive
        ? `${cloudProviderShort} · ${shortModelName(state.settings.active_cloud_model || "cloud")}`
        : localName
          ? `${backendName} · ${shortModelName(localName)}`
          : backendName;
  const headerBadgeTitle = demo
    ? "Preview mode: no app backend is connected. Sample data is shown."
    : cloudActive
      ? `Cloud model: ${headerBadge}. Your screen images go to this provider. Click to change model.`
      : `Engine: ${backendName}${health ? ` · ${health.hardware.chip || health.hardware.arch} · ${health.hardware.ram_gb} GB RAM` : ""}${localName ? ` · ${localName}` : ""} · Click to change model`;

  const activePlan = [...items].reverse().find((i) => i.kind === "plan");
  const activeStep =
    activePlan && activePlan.kind === "plan"
      ? activePlan.steps.find((s) => s.status === "active") ?? null
      : null;
  const headerSub = busy
    ? activeStep
      ? `Step ${activeStep.id}: ${activeStep.title}`
      : STATUS_LABEL[status]
    : state.teach_mode
      ? "Teach me: Sidekick points, you click"
      : statusMessage || (items.length > 0 ? "Done. Type a new task." : "Ready when you are");

  const onComposerKeyDown = (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (!busy) void submit();
    }
  };

  // First-run setup slides take over the main window until they are finished.
  // Browser previews can add ?setup=1 to show them.
  const previewSetup =
    demo &&
    typeof location !== "undefined" &&
    new URLSearchParams(location.search).get("setup") === "1";
  const showSetup = previewSetup || (!demo && state.settings.setup_done !== true);
  if (showSetup) {
    return (
      <SetupWizard state={state} demo={demo} refresh={refresh} updateSettings={updateSettings} />
    );
  }

  return (
    <div className={`main-root ${resizing ? "is-resizing" : ""}`}>
      <header className="main-header">
        <div className="brand-block">
          <LogoMark size={24} />
          <div className="brand-text">
          <span className="brand-name">{titleText}</span>
          <span className="brand-sub" title={headerSub}>
            {headerSub}
          </span>
          </div>
        </div>
        <div className="header-actions">
          <button
            type="button"
            className="backend-badge"
            title={headerBadgeTitle}
            aria-label="Change model"
            onClick={() => setSettingsTab("models")}
          >
            <span
              className={`status-dot ${demo ? "dot-paused" : state.engine.ready ? "dot-idle" : "dot-stopping"}`}
              aria-hidden="true"
            />
            {headerBadge}
            <IconChevronRight size={11} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`icon-btn ${updateAvailable ? "has-update" : ""}`}
            title={
              checkingUpdate
                ? "Checking for updates…"
                : updateAvailable
                  ? `Update ${updateVersion ?? ""} is available`
                  : "Check for updates"
            }
            aria-label="Check for updates"
            onClick={() => void checkUpdates()}
          >
            <IconUpdate size={16} />
            {updateAvailable && <span className="update-dot" aria-hidden="true" />}
          </button>
          <button
            type="button"
            className="icon-btn"
            title="Settings (⌘K for all commands)"
            aria-label="Open settings"
            onClick={() => setSettingsTab("models")}
          >
            <IconSettings size={16} />
          </button>
        </div>
      </header>

      {updateAvailable && (
        <button
          type="button"
          className="update-banner"
          onClick={() => setSettingsTab("updates")}
        >
          <IconUpdate size={13} />
          <span>Update {updateVersion ? `v${updateVersion} ` : ""}is ready — review and install</span>
          <IconChevronRight size={13} />
        </button>
      )}

      {showOnboarding && (
        <Onboarding
          permissions={state.permissions}
          rechecking={rechecking}
          onRecheck={() => void recheckPermissions()}
          onDismiss={() => setOnboardDismissed(true)}
        />
      )}

      <div className="thread" ref={threadRef} aria-live="polite" aria-label="Task thread">
        {items.length === 0 ? (
          <div className="hero">
            <div className="hero-mark">
              <LogoMark size={40} />
            </div>
            <h1 className="hero-title">Your computer, at your word.</h1>
            <p className="hero-text">
              Ask Sidekick to do a task. It sees your screen, clicks and types for you, and asks
              before anything risky. Watch every step and stop at any time.
            </p>
            <div className="hero-suggestions">
              {SUGGESTIONS.map((s) => (
                <button
                  key={s.label}
                  type="button"
                  className="suggestion"
                  disabled={busy}
                  onClick={() => void submit(s.label, s.mode)}
                >
                  {s.mode === "teach" ? <IconHand size={13} /> : <IconSparkle size={13} />}
                  <span>{s.label}</span>
                </button>
              ))}
            </div>
            <p className="hero-note">
              Local models · free and open source · MIT
            </p>
          </div>
        ) : (
          <div className="thread-items">{items.map(renderItem)}</div>
        )}
        {busy && (
          <div className="working-row" role="status">
            <span className="working-dots" aria-hidden="true">
              <span />
              <span />
              <span />
            </span>
            <span>{statusMessage || STATUS_LABEL[status]}…</span>
            {status !== "stopping" && (
              <span className="working-hint">Esc to stop</span>
            )}
          </div>
        )}
      </div>

      <footer className="composer">
        <div className="composer-top">
          <div className="mode-switch" role="group" aria-label="Task mode">
            <button
              type="button"
              className={`mode-btn ${mode === "act" ? "is-active" : ""}`}
              aria-pressed={mode === "act"}
              onClick={() => changeMode("act")}
              title="Sidekick does the task for you"
            >
              <IconSparkle size={13} /> Do it
            </button>
            <button
              type="button"
              className={`mode-btn ${mode === "teach" ? "is-active" : ""}`}
              aria-pressed={mode === "teach"}
              onClick={() => changeMode("teach")}
              title="Sidekick shows you where to click, and does not act"
            >
              <IconHand size={13} /> Teach me
            </button>
          </div>
          <button
            type="button"
            className="kbd-btn"
            onClick={() => setPaletteOpen(true)}
            title="Open the command palette"
            aria-label="Open command palette"
          >
            <kbd className="kbd">⌘K</kbd>
          </button>
        </div>

        <div className={`composer-box ${busy ? "is-busy" : ""}`}>
          <textarea
            ref={textareaRef}
            className="composer-input"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={onComposerKeyDown}
            placeholder={
              busy
                ? "Sidekick is working… press Esc or Stop to end the task."
                : mode === "teach"
                  ? "What should Sidekick show you how to do?"
                  : "Ask Sidekick to do a task on your Mac…"
            }
            rows={1}
            aria-label="Task request"
            spellCheck={false}
          />
          <div className="composer-buttons">
            {status === "running" && (
              <button
                type="button"
                className="btn btn-ghost btn-icon"
                aria-label="Pause task"
                title="Pause"
                onClick={() => void pauseOrResume()}
              >
                <IconPause size={14} />
              </button>
            )}
            {status === "paused" && (
              <button
                type="button"
                className="btn btn-ghost btn-icon"
                aria-label="Resume task"
                title="Resume"
                onClick={() => void pauseOrResume()}
              >
                <IconPlay size={14} />
              </button>
            )}
            {busy ? (
              <button
                type="button"
                className="btn btn-danger btn-sm"
                onClick={() => void stop()}
                title="Stop now (Esc)"
              >
                <IconStop size={11} /> Stop
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary btn-icon send-btn"
                disabled={!input.trim()}
                onClick={() => void submit()}
                aria-label="Send task"
                title="Send (Enter)"
              >
                <IconSend size={15} />
              </button>
            )}
          </div>
        </div>
        <div className="composer-hint">
          <span>
            <kbd className="kbd">↵</kbd> send
          </span>
          <span>
            <kbd className="kbd">⇧↵</kbd> new line
          </span>
          <span>
            <kbd className="kbd">esc</kbd> stop
          </span>
          <span className="hint-right">
            {state.settings.hold_key && state.settings.hold_key !== "off"
              ? `Hold the icon or ${HOLD_KEY_NAMES[state.settings.hold_key] ?? "Command"} to talk`
              : "Hold the Sidekick icon to talk"}
          </span>
        </div>
      </footer>

      <div
        className="resize-handle"
        role="separator"
        aria-label="Resize panel"
        aria-orientation="vertical"
        onPointerDown={startResize}
        title="Drag to resize"
      />

      <CommandPalette
        open={paletteOpen}
        commands={commands}
        onClose={() => setPaletteOpen(false)}
      />

      <SettingsPanel
        open={settingsTab !== null}
        tab={settingsTab ?? "models"}
        onTab={(t) => setSettingsTab(t)}
        onClose={() => setSettingsTab(null)}
        state={state}
        demo={demo}
        refresh={refresh}
        updateSettings={updateSettings}
      />
    </div>
  );
}

/* ------------------------------------------------------------------ */
/* Onboarding card                                                     */
/* ------------------------------------------------------------------ */

function Onboarding({
  permissions,
  rechecking,
  onRecheck,
  onDismiss,
}: {
  permissions: { accessibility: boolean; screen: boolean; microphone: boolean };
  rechecking: boolean;
  onRecheck: () => void;
  onDismiss: () => void;
}) {
  const rows: Array<{
    kind: "accessibility" | "screen";
    title: string;
    help: string;
    on: boolean;
  }> = [
    {
      kind: "accessibility",
      title: "Accessibility",
      help: "Let Sidekick click and type for you.",
      on: permissions.accessibility,
    },
    {
      kind: "screen",
      title: "Screen Recording",
      help: "Let Sidekick see what is on your screen.",
      on: permissions.screen,
    },
  ];
  const allGood = rows.every((r) => r.on);

  return (
    <div className={`onboarding ${allGood ? "is-good" : ""}`} role="region" aria-label="Finish setup">
      <div className="onboarding-head">
        <span className="onboarding-title">
          {allGood ? "Permissions are on" : "Two quick permissions first"}
        </span>
        <button type="button" className="icon-btn icon-btn-sm" aria-label="Hide setup card" onClick={onDismiss}>
          <IconX size={14} />
        </button>
      </div>
      {!allGood && (
        <p className="onboarding-sub">
          macOS needs your OK before Sidekick can see the screen and act. Sidekick will not work
          until both are on.
        </p>
      )}
      <ul className="onboarding-list">
        {rows.map((r) => (
          <li key={r.kind} className="onboarding-row">
            <div className="onboarding-row-text">
              <span className="onboarding-row-title">
                {r.title}
                <span className={`chip ${r.on ? "chip-ok" : "chip-warn"}`}>{r.on ? "On" : "Off"}</span>
              </span>
              <span className="setting-help">{r.help}</span>
            </div>
            {!r.on && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => {
                  void api.openPermissionSettings(r.kind).catch(() => {});
                }}
              >
                Open Settings
              </button>
            )}
          </li>
        ))}
      </ul>
      <div className="onboarding-actions">
        <button type="button" className="btn btn-sm" onClick={onRecheck} disabled={rechecking}>
          <IconRefresh size={13} /> {rechecking ? "Checking…" : "Re-check"}
        </button>
        <span className="onboarding-hint">
          After you flip a switch in macOS Settings, press Re-check. If Sidekick is already on there
          but still shows Off here, open the Permissions tab and press Repair.
        </span>
      </div>
    </div>
  );
}

// Keep type imports referenced for documentation value.
export type { Action, Settings };
