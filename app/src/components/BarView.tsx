// Floating dock icon (window label "bar"): a small Sidekick app icon.
// Drag it to move, hold it to talk, short tap it to open the main panel.
import { useCallback, useEffect, useRef, useState } from "react";
import type {
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
  PointerEvent as ReactPointerEvent,
} from "react";
import { api, broadcast, isTauri, onEvent } from "../lib/api";
import type { PlanStep, TaskEvent, TaskStatus } from "../lib/api";
import { useAppState } from "../hooks/useAppState";
import { useVoice } from "../hooks/useVoice";
import { IconMicOff, IconStop, IconVolume, IconVolumeOff, LogoMark } from "./icons";

const STATUS_TEXT: Record<TaskStatus, string> = {
  idle: "Ready",
  running: "Working",
  paused: "Paused",
  waiting_confirm: "Needs your OK",
  waiting_answer: "Has a question",
  stopping: "Stopping…",
};

/** How long a still press must last before it becomes hold-to-talk. */
const HOLD_MS = 180;
/** How far the pointer may move before the press becomes a window drag. */
const DRAG_PX = 6;
/** Text under the icon starts fading at 9 s and is gone at 10.2 s. */
const REPLY_FADE_MS = 9000;
const REPLY_CLEAR_MS = 10200;

type PillAction = "stop-voice" | "stop-task" | "mic-settings" | null;

interface BarStep {
  id: number;
  title: string;
  status: "pending" | "active" | "done" | "failed" | "stopped";
}

interface BarReply {
  text: string;
  kind: "say" | "question" | "done";
}

interface Pill {
  kind: string;
  text: string;
  meta?: string;
  action: PillAction;
  multiline?: boolean;
  fading?: boolean;
}

interface PressStart {
  clientX: number;
  clientY: number;
  screenX: number;
  screenY: number;
}

interface DragOrigin {
  ox: number;
  oy: number;
  sx: number;
  sy: number;
}

export default function BarView() {
  const { state, demo, updateSettings } = useAppState();
  const [progress, setProgress] = useState<{ steps: BarStep[] } | null>(null);
  const [reply, setReply] = useState<BarReply | null>(null);
  const [speaking, setSpeaking] = useState(false);
  const [replyFading, setReplyFading] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [pressed, setPressed] = useState(false);
  const noticeTimer = useRef<number | null>(null);
  const replyTimer = useRef<number | null>(null);
  const replyFadeTimer = useRef<number | null>(null);
  const replyKindRef = useRef<BarReply["kind"] | null>(null);
  const replyAutoFadeRef = useRef(false);
  const speakingRef = useRef(false);
  const hideTimer = useRef<number | null>(null);
  // True while the current voice session was started by the hold key, so a
  // key release only stops its own recording (never one started by the icon).
  const holdSessionRef = useRef(false);
  const holdStateRef = useRef({
    disabled: false,
    recording: false,
    starting: false,
    transcribing: false,
  });
  const voiceStartRef = useRef<() => Promise<void>>(async () => {});
  const voiceStopRef = useRef<() => void>(() => {});

  const pressTimer = useRef<number | null>(null);
  const pressStart = useRef<PressStart | null>(null);
  const draggingRef = useRef(false);
  const dragOrigin = useRef<DragOrigin | null>(null);
  const lastScreen = useRef<{ x: number; y: number } | null>(null);
  const pendingPos = useRef<{ x: number; y: number } | null>(null);
  const rafRef = useRef<number | null>(null);
  const holdingRef = useRef(false);

  const showNotice = useCallback((text: string) => {
    setNotice(text);
    if (noticeTimer.current) window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(null), 2600);
  }, []);

  const clearReplyTimers = useCallback(() => {
    if (replyTimer.current) {
      window.clearTimeout(replyTimer.current);
      replyTimer.current = null;
    }
    if (replyFadeTimer.current) {
      window.clearTimeout(replyFadeTimer.current);
      replyFadeTimer.current = null;
    }
  }, []);

  const clearReply = useCallback(() => {
    clearReplyTimers();
    replyKindRef.current = null;
    replyAutoFadeRef.current = false;
    setReply(null);
    setReplyFading(false);
  }, [clearReplyTimers]);

  // Start the fade timer for a short reply (not questions).
  const scheduleReplyFade = useCallback(() => {
    clearReplyTimers();
    if (!replyAutoFadeRef.current || replyKindRef.current === null) return;
    replyFadeTimer.current = window.setTimeout(() => setReplyFading(true), REPLY_FADE_MS);
    replyTimer.current = window.setTimeout(() => {
      replyKindRef.current = null;
      replyAutoFadeRef.current = false;
      setReply(null);
      setReplyFading(false);
    }, REPLY_CLEAR_MS);
  }, [clearReplyTimers]);

  // Auto-fade short replies; questions stay until the user answers or stops.
  // While Sidekick is speaking the reply stays visible, then fades after it ends.
  const showReply = useCallback((next: BarReply, autoFade = true) => {
    clearReplyTimers();
    replyKindRef.current = next.kind;
    replyAutoFadeRef.current = autoFade;
    setReply(next);
    setReplyFading(false);
    if (autoFade && !speakingRef.current) {
      scheduleReplyFade();
    }
  }, [clearReplyTimers, scheduleReplyFade]);

  // Voice: transcripts are sent to the main window through a global event.
  const voice = useVoice({
    enabled: state.settings.voice_enabled,
    onFinal: (text) => {
      void broadcast("voice-transcript", { text, final: true });
    },
  });
  voiceStartRef.current = voice.start;
  voiceStopRef.current = voice.stop;

  // With the icon hidden, keep an error pill only long enough to read it.
  useEffect(() => {
    if (!state.settings.hide_icon || !voice.error) return;
    const t = window.setTimeout(() => voice.clearError(), 7000);
    return () => window.clearTimeout(t);
  }, [state.settings.hide_icon, voice.error, voice.clearError]);

  // Task progress for the icon pill: plan, step, done, and errors.
  useEffect(() => {
    if (demo) return;
    let alive = true;
    const unsubs: Array<() => void> = [];
    const sub = async <T,>(name: string, fn: (p: T) => void) => {
      const un = await onEvent<T>(name, (p) => {
        if (alive) fn(p);
      });
      unsubs.push(un);
    };
    void sub<{ text?: string }>("bar-notice", (p) => {
      const text = (p?.text ?? "").trim();
      if (text) showNotice(text.slice(0, 80));
    });
    void sub<{ speaking?: boolean }>("tts-state", (p) => {
      const nowSpeaking = Boolean(p?.speaking);
      const wasSpeaking = speakingRef.current;
      speakingRef.current = nowSpeaking;
      setSpeaking(nowSpeaking);
      if (nowSpeaking) {
        // Keep the reply text on screen while Sidekick speaks.
        if (replyKindRef.current !== null && replyAutoFadeRef.current) {
          clearReplyTimers();
          setReplyFading(false);
        }
      } else if (wasSpeaking && replyKindRef.current !== null && replyAutoFadeRef.current) {
        scheduleReplyFade();
      }
    });
    void sub<TaskEvent>("task-event", (ev) => {
      if (ev.type === "plan") {
        const steps: PlanStep[] = ev.steps ?? [];
        setProgress(
          steps.length > 0
            ? {
                steps: steps.map((s) => ({
                  id: s.id,
                  title: s.title,
                  status: s.status ?? "pending",
                })),
              }
            : null,
        );
        clearReply();
      } else if (ev.type === "step") {
        setProgress((p) => {
          if (!p) return p;
          return {
            ...p,
            steps: p.steps.map((s) =>
              s.id === ev.step_id
                ? { ...s, title: ev.title || s.title, status: ev.status }
                : s,
            ),
          };
        });
      } else if (ev.type === "action") {
        const say = (ev.say ?? ev.action?.say ?? "").trim();
        if (say && ev.action?.action !== "ask") showReply({ text: say, kind: "say" });
      } else if (ev.type === "question") {
        const question = (ev.question ?? "").trim();
        if (question) showReply({ text: question, kind: "question" }, false);
      } else if (ev.type === "done") {
        setProgress(null);
        const text = (ev.summary ?? "").trim() || (ev.ok ? "Done." : "Stopped.");
        showReply({ text, kind: "done" });
      } else if (ev.type === "error") {
        setProgress(null);
        showNotice("Something went wrong");
      } else if (ev.type === "status") {
        if (ev.status === "idle") {
          setProgress(null);
        } else if (ev.status === "running") {
          // The user answered the question: wait for the next spoken line.
          if (replyKindRef.current === "question") clearReply();
        }
      }
    });
    return () => {
      alive = false;
      unsubs.forEach((u) => u());
    };
  }, [demo, showNotice, showReply, clearReply, clearReplyTimers, scheduleReplyFade]);

  const clearPress = useCallback(() => {
    if (pressTimer.current) {
      window.clearTimeout(pressTimer.current);
      pressTimer.current = null;
    }
  }, []);

  const cancelRaf = useCallback(() => {
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
  }, []);

  const flushDrag = useCallback(() => {
    rafRef.current = null;
    const p = pendingPos.current;
    pendingPos.current = null;
    if (p && isTauri()) void api.barDragTo(p.x, p.y).catch(() => {});
  }, []);

  useEffect(() => {
    return () => {
      if (noticeTimer.current) window.clearTimeout(noticeTimer.current);
      if (pressTimer.current) window.clearTimeout(pressTimer.current);
      if (replyTimer.current) window.clearTimeout(replyTimer.current);
      if (replyFadeTimer.current) window.clearTimeout(replyFadeTimer.current);
      if (hideTimer.current) window.clearTimeout(hideTimer.current);
      if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current);
    };
  }, []);

  const status: TaskStatus = demo ? "idle" : state.status;
  const micOff = !state.permissions.microphone;
  const pttDisabled = !state.settings.voice_enabled || micOff;
  const teach = state.teach_mode;

  // Holding the chosen modifier key acts the same as holding the icon.
  holdStateRef.current = {
    disabled: pttDisabled,
    recording: voice.recording,
    starting: voice.starting,
    transcribing: voice.transcribing,
  };
  useEffect(() => {
    if (demo) return;
    let alive = true;
    let unsub: (() => void) | undefined;
    void onEvent<{ state?: string; key?: string }>("hold-key", (p) => {
      if (!alive || !p) return;
      const hs = holdStateRef.current;
      if (p.state === "down") {
        if (hs.disabled || hs.recording || hs.starting || hs.transcribing || holdSessionRef.current) {
          return;
        }
        holdSessionRef.current = true;
        clearReply();
        void voiceStartRef.current();
      } else if (p.state === "up") {
        if (!holdSessionRef.current) return;
        holdSessionRef.current = false;
        voiceStopRef.current();
      }
    }).then((un) => {
      if (!alive) un();
      else unsub = un;
    });
    return () => {
      alive = false;
      if (unsub) unsub();
    };
  }, [demo, clearReply]);

  const openPanel = () => {
    if (demo) return;
    void api.showMain().catch(() => {});
  };
  const openMicSettings = () => {
    void api.openPermissionSettings("microphone").catch(() => {});
  };
  const stopTask = async () => {
    if (demo) {
      setProgress(null);
      showNotice("Stopped");
      return;
    }
    try {
      await api.stopTask();
    } catch {
      /* ignore */
    }
  };

  const beginDrag = useCallback(
    (e: ReactPointerEvent<HTMLDivElement>, start: PressStart) => {
      clearPress();
      draggingRef.current = true;
      pressStart.current = null;
      setPressed(false);
      lastScreen.current = { x: e.screenX, y: e.screenY };
      dragOrigin.current = null;
      if (!isTauri()) return;
      const sx = start.screenX;
      const sy = start.screenY;
      void api
        .barDragBegin()
        .then((o) => {
          if (!draggingRef.current) return;
          dragOrigin.current = { ox: o.x, oy: o.y, sx, sy };
          const ls = lastScreen.current;
          if (ls) {
            pendingPos.current = { x: o.x + (ls.x - sx), y: o.y + (ls.y - sy) };
            if (rafRef.current === null) rafRef.current = window.requestAnimationFrame(flushDrag);
          }
        })
        .catch(() => {
          /* ignore */
        });
    },
    [clearPress, flushDrag],
  );

  const onIconPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      /* ignore */
    }
    pressStart.current = {
      clientX: e.clientX,
      clientY: e.clientY,
      screenX: e.screenX,
      screenY: e.screenY,
    };
    draggingRef.current = false;
    dragOrigin.current = null;
    lastScreen.current = null;
    pendingPos.current = null;
    holdingRef.current = false;
    setPressed(true);
    clearPress();
    if (pttDisabled) return; // a short tap still opens the panel; drag still works
    pressTimer.current = window.setTimeout(() => {
      pressTimer.current = null;
      if (pressStart.current && !draggingRef.current) {
        holdingRef.current = true;
        clearReply();
        void voice.start();
      }
    }, HOLD_MS);
  };

  const onIconPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (draggingRef.current) {
      lastScreen.current = { x: e.screenX, y: e.screenY };
      const o = dragOrigin.current;
      if (!o) return;
      pendingPos.current = { x: o.ox + (e.screenX - o.sx), y: o.oy + (e.screenY - o.sy) };
      if (rafRef.current === null) rafRef.current = window.requestAnimationFrame(flushDrag);
      return;
    }
    const start = pressStart.current;
    if (!start) return;
    // Once hold-to-talk has started, pointer drift while you talk must not drag.
    if (holdingRef.current || voice.recording || voice.starting) return;
    if (Math.hypot(e.clientX - start.clientX, e.clientY - start.clientY) <= DRAG_PX) return;
    beginDrag(e, start);
  };

  const onIconPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (draggingRef.current) {
      draggingRef.current = false;
      const o = dragOrigin.current;
      dragOrigin.current = null;
      cancelRaf();
      let finalPos: { x: number; y: number } | null = null;
      if (o) finalPos = { x: o.ox + (e.screenX - o.sx), y: o.oy + (e.screenY - o.sy) };
      else if (pendingPos.current) finalPos = pendingPos.current;
      pendingPos.current = null;
      if (isTauri()) {
        const finish = finalPos
          ? api.barDragTo(finalPos.x, finalPos.y).catch(() => {})
          : Promise.resolve();
        void finish.then(() => api.barDragEnd()).catch(() => {});
      }
      pressStart.current = null;
      setPressed(false);
      return;
    }
    if (!pressStart.current && !holdingRef.current) return;
    clearPress();
    pressStart.current = null;
    setPressed(false);
    const held = holdingRef.current;
    holdingRef.current = false;
    if (held || voice.recording) {
      voice.stop();
      return;
    }
    // Short tap (released before hold-to-talk started): open the panel.
    e.preventDefault();
    openPanel();
  };

  const onIconPointerCancel = () => {
    clearPress();
    if (draggingRef.current) {
      draggingRef.current = false;
      dragOrigin.current = null;
      cancelRaf();
      pendingPos.current = null;
      if (isTauri()) void api.barDragEnd().catch(() => {});
    }
    pressStart.current = null;
    setPressed(false);
    if (holdingRef.current || voice.recording) {
      holdingRef.current = false;
      voice.stop();
    }
  };

  const onIconKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    if (e.repeat) return;
    if (pttDisabled) {
      openPanel();
      return;
    }
    if (!holdingRef.current) {
      holdingRef.current = true;
      clearReply();
      void voice.start();
    }
  };

  const onIconKeyUp = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    if (holdingRef.current) {
      holdingRef.current = false;
      voice.stop();
    }
  };

  const steps = progress?.steps ?? [];
  const total = steps.length;
  const activeIdx = steps.findIndex((s) => s.status === "active");
  const doneCount = steps.filter((s) => s.status === "done").length;
  const stepNumber = activeIdx >= 0 ? activeIdx + 1 : Math.min(doneCount + 1, total);
  const stepMeta =
    total > 0 && (status === "running" || status === "paused")
      ? `${STATUS_TEXT[status]} · ${stepNumber}/${total}`
      : STATUS_TEXT[status];

  let pill: Pill | null = null;
  if (voice.recording) {
    pill = { kind: "listening", text: "Listening…", action: "stop-voice" };
  } else if (voice.transcribing) {
    pill = { kind: "listening", text: "Turning speech into words…", action: null };
  } else if (voice.starting) {
    pill = { kind: "listening", text: "Opening mic…", action: null };
  } else if (notice) {
    pill = { kind: "info", text: notice, action: null };
  } else if (status !== "idle") {
    if (
      reply &&
      (reply.kind === "say" || reply.kind === "question") &&
      status !== "waiting_confirm"
    ) {
      pill = {
        kind: reply.kind === "question" ? "question" : "say",
        text: reply.text,
        meta: reply.kind === "question" ? STATUS_TEXT[status] : stepMeta,
        action: "stop-task",
        multiline: true,
        fading: replyFading,
      };
    } else {
      pill = {
        kind: "task",
        text: stepMeta,
        action:
          status === "running" || status === "paused" || status === "waiting_answer"
            ? "stop-task"
            : null,
      };
    }
  } else if (voice.error) {
    pill = { kind: "error", text: voice.error, action: micOff ? "mic-settings" : null };
  } else if (reply && reply.kind === "done" && reply.text) {
    pill = {
      kind: "say",
      text: reply.text,
      meta: "Sidekick",
      action: null,
      multiline: true,
      fading: replyFading,
    };
  } else if (teach && !state.settings.hide_icon) {
    pill = { kind: "info", text: "Teach me is on", action: null };
  } else if (micOff && !state.settings.hide_icon) {
    pill = { kind: "warn", text: "Mic off", action: "mic-settings" };
  }

  // Grow the window only while the pill is shown; idle is just the icon.
  // When "Hide icon" is on, hide the whole window at idle and show it only
  // for the active request (talk, task, reply, or a short notice/error).
  const pillShown = pill !== null;
  useEffect(() => {
    if (!isTauri()) return;
    if (!state.settings.hide_icon) {
      if (hideTimer.current) {
        window.clearTimeout(hideTimer.current);
        hideTimer.current = null;
      }
      void api.barSetPill(pillShown).catch(() => {});
      return;
    }
    if (pillShown) {
      if (hideTimer.current) {
        window.clearTimeout(hideTimer.current);
        hideTimer.current = null;
      }
      void api.barSetPill(true).catch(() => {});
      return;
    }
    if (hideTimer.current) window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => {
      hideTimer.current = null;
      void api.barSetPill(false).catch(() => {});
    }, 600);
    return () => {
      if (hideTimer.current) {
        window.clearTimeout(hideTimer.current);
        hideTimer.current = null;
      }
    };
  }, [pillShown, state.settings.hide_icon]);

  const onPillAction = (action: PillAction) => (e: ReactMouseEvent) => {
    e.stopPropagation();
    if (action === "stop-voice") voice.stop();
    else if (action === "stop-task") void stopTask();
    else if (action === "mic-settings") openMicSettings();
  };

  const ttsMuted = Boolean(state.settings.tts_muted);
  const iconTitle = voice.recording
    ? "Listening… release or press the stop button"
    : voice.transcribing
      ? "Turning speech into words…"
      : pttDisabled
      ? micOff
        ? "Microphone is off. Click to open Sidekick; use the Mic off pill to fix access."
        : "Voice is off in Settings. Click to open Sidekick."
      : "Hold to talk · drag to move · click to open Sidekick";

  return (
    <div
      className="dock-root"
      data-recording={voice.recording ? "true" : "false"}
      data-speaking={speaking ? "true" : "false"}
    >
      <div className="dock-icon-wrap">
      <div
        className={`dock-icon ${voice.recording ? "is-recording" : ""} ${
          pressed ? "is-pressed" : ""
        } ${status === "running" ? "is-working" : ""}`}
        role="button"
        tabIndex={0}
        aria-label={
          voice.recording
            ? "Sidekick is listening. Release to send."
            : "Sidekick. Hold to talk, drag to move, click to open."
        }
        aria-pressed={voice.recording}
        title={iconTitle}
        onPointerDown={onIconPointerDown}
        onPointerMove={onIconPointerMove}
        onPointerUp={onIconPointerUp}
        onPointerCancel={onIconPointerCancel}
        onKeyDown={onIconKeyDown}
        onKeyUp={onIconKeyUp}
      >
        <span className="dock-glow" aria-hidden="true" />
        <LogoMark size={38} />
        <span
          className={`dock-status-dot dot-${status} ${voice.recording ? "dot-recording" : ""}`}
          aria-hidden="true"
        />
        {micOff && !voice.recording && (
          <span className="dock-mic-off" aria-hidden="true">
            <IconMicOff size={10} />
          </span>
        )}
      </div>
      <button
        type="button"
        className={`dock-tts-btn ${ttsMuted ? "is-muted" : ""} ${speaking ? "is-speaking" : ""}`}
        aria-label={ttsMuted ? "Unmute Sidekick voice" : "Mute Sidekick voice"}
        aria-pressed={ttsMuted}
        title={ttsMuted ? "Unmute Sidekick voice" : "Mute Sidekick voice"}
        onPointerDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation();
          void updateSettings({ tts_muted: !ttsMuted });
        }}
      >
        {ttsMuted ? <IconVolumeOff size={10} /> : <IconVolume size={10} />}
      </button>
      </div>

      {pill && (
        <div
          className={`dock-pill dock-pill-${pill.kind} ${pill.multiline ? "is-multiline" : ""} ${
            pill.fading ? "is-fading" : ""
          }`}
          role="status"
          aria-live="polite"
        >
          <span className="dock-pill-body">
            {pill.meta && <span className="dock-pill-meta">{pill.meta}</span>}
            <span className="dock-pill-text" title={pill.text}>
              {pill.text}
            </span>
          </span>
          {pill.action && (
            <button
              type="button"
              className="dock-pill-btn"
              aria-label={
                pill.action === "stop-voice"
                  ? "Stop listening and send"
                  : pill.action === "stop-task"
                    ? "Stop task"
                    : "Open microphone settings"
              }
              title={
                pill.action === "stop-voice"
                  ? "Stop and send"
                  : pill.action === "stop-task"
                    ? "Stop task (⌘⇧Esc)"
                    : "Open microphone settings"
              }
              onClick={onPillAction(pill.action)}
              onPointerDown={(e) => e.stopPropagation()}
            >
              {pill.action === "mic-settings" ? <IconMicOff size={11} /> : <IconStop size={11} />}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
