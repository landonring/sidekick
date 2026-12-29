// Transparent click-through overlay (window label "overlay").
// Draws annotation events (box, circle, arrow, label) over the main display.
import { useEffect, useMemo, useRef, useState } from "react";
import { onEvent } from "../lib/api";
import type { AnnotationEvent, CursorEvent } from "../lib/api";

interface LiveAnnotation extends AnnotationEvent {
  ttl_ms: number;
}

interface LiveCursor {
  id: string;
  x: number;
  y: number;
  x2?: number;
  y2?: number;
  kind: string;
}

type Point = { x: number; y: number };

const DEFAULT_TTL = 6000;
const DEFAULT_CURSOR_TTL = 15000;
const POINTER_KINDS = ["click", "double_click", "right_click", "drag", "scroll", "annotate"];
const ACCENT = "#38BDF8";

function useViewportSize() {
  const [size, setSize] = useState(() => ({
    w: typeof window !== "undefined" ? window.innerWidth : 1440,
    h: typeof window !== "undefined" ? window.innerHeight : 900,
  }));
  useEffect(() => {
    const onResize = () => setSize({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return size;
}

export default function OverlayView() {
  const [anns, setAnns] = useState<LiveAnnotation[]>([]);
  const [cursor, setCursor] = useState<LiveCursor | null>(null);
  const [pos, setPos] = useState<Point | null>(null);
  const [arrived, setArrived] = useState(false);
  const timers = useRef<Map<string, number>>(new Map());
  const cursorTimer = useRef<number | null>(null);
  const posRef = useRef<Point | null>(null);
  const rafRef = useRef<number | null>(null);
  const viewport = useViewportSize();

  useEffect(() => {
    let alive = true;
    const unsubs: Array<() => void> = [];

    const remove = (id: string) => {
      setAnns((prev) => prev.filter((a) => a.id !== id));
      const t = timers.current.get(id);
      if (t) {
        window.clearTimeout(t);
        timers.current.delete(id);
      }
    };

    const add = (ev: AnnotationEvent) => {
      if (!ev || !ev.kind) return;
      const id = ev.id || `ann-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      const ttl = Math.max(400, ev.ttl_ms ?? DEFAULT_TTL);
      const old = timers.current.get(id);
      if (old) window.clearTimeout(old);
      const live: LiveAnnotation = { ...ev, id, ttl_ms: ttl };
      setAnns((prev) => [...prev.filter((a) => a.id !== id), live]);
      const t = window.setTimeout(() => remove(id), ttl);
      timers.current.set(id, t);
    };

    void onEvent<AnnotationEvent>("annotation", (ev) => {
      if (alive) add(ev);
    }).then((un) => unsubs.push(un));
    void onEvent<Record<string, never>>("annotation-clear", () => {
      if (!alive) return;
      timers.current.forEach((t) => window.clearTimeout(t));
      timers.current.clear();
      setAnns([]);
    }).then((un) => unsubs.push(un));
    const stopAnim = () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
    const clearCursor = () => {
      stopAnim();
      posRef.current = null;
      setCursor(null);
      setPos(null);
      setArrived(false);
    };
    const showCursor = (ev: CursorEvent) => {
      stopAnim();
      const to = { x: ev.x, y: ev.y };
      const fallback =
        ev.from_x !== undefined && ev.from_y !== undefined
          ? { x: ev.from_x, y: ev.from_y }
          : to;
      const from = posRef.current ?? fallback;
      const dx = to.x - from.x;
      const dy = to.y - from.y;
      const dist = Math.hypot(dx, dy);
      const kind = ev.kind || "click";
      const typed = kind === "type" || kind === "key" || kind === "hotkey";
      const requested = typeof ev.travel_ms === "number" ? ev.travel_ms : undefined;
      const travel = typed ? 0 : Math.max(0, requested ?? 420);
      setCursor({
        id: ev.id || `cur-${Date.now()}`,
        x: ev.x,
        y: ev.y,
        x2: ev.x2,
        y2: ev.y2,
        kind,
      });
      if (typed || travel <= 0 || dist < 0.5) {
        posRef.current = to;
        setPos(to);
        setArrived(true);
        return;
      }
      posRef.current = from;
      setPos(from);
      setArrived(false);
      // Glide along a gentle curved path, then show the click ring on arrival.
      const nx = dist > 0 ? -dy / dist : 0;
      const ny = dist > 0 ? dx / dist : 0;
      const arc = Math.min(28, dist * 0.07);
      const start = performance.now();
      const tick = (now: number) => {
        const t = Math.min(1, Math.max(0, (now - start) / travel));
        const ease = t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
        const bow = Math.sin(Math.PI * t) * arc;
        const p = {
          x: from.x + dx * ease + nx * bow,
          y: from.y + dy * ease + ny * bow,
        };
        posRef.current = p;
        setPos(p);
        if (t < 1) {
          rafRef.current = window.requestAnimationFrame(tick);
        } else {
          rafRef.current = null;
          posRef.current = to;
          setPos(to);
          setArrived(true);
        }
      };
      rafRef.current = window.requestAnimationFrame(tick);
    };
    void onEvent<CursorEvent>("cursor", (ev) => {
      if (!alive || !ev) return;
      if (cursorTimer.current) window.clearTimeout(cursorTimer.current);
      const ttl = Math.max(400, ev.ttl_ms ?? DEFAULT_CURSOR_TTL);
      showCursor(ev);
      cursorTimer.current = window.setTimeout(() => {
        clearCursor();
        cursorTimer.current = null;
      }, ttl);
    }).then((un) => unsubs.push(un));
    void onEvent<Record<string, never>>("cursor-clear", () => {
      if (!alive) return;
      if (cursorTimer.current) window.clearTimeout(cursorTimer.current);
      cursorTimer.current = null;
      clearCursor();
    }).then((un) => unsubs.push(un));

    return () => {
      alive = false;
      unsubs.forEach((u) => u());
      timers.current.forEach((t) => window.clearTimeout(t));
      timers.current.clear();
      if (cursorTimer.current) window.clearTimeout(cursorTimer.current);
      stopAnim();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const marker = useMemo(
    () => (
      <defs>
        <marker
          id="sk-arrow"
          viewBox="0 0 10 10"
          refX="8.5"
          refY="5"
          markerWidth="7"
          markerHeight="7"
          orient="auto-start-reverse"
        >
          <path d="M 0 0 L 10 5 L 0 10 z" fill={ACCENT} />
        </marker>
        <filter id="sk-shadow" x="-20%" y="-20%" width="140%" height="140%">
          <feDropShadow dx="0" dy="2" stdDeviation="3" floodColor="#000" floodOpacity="0.45" />
        </filter>
      </defs>
    ),
    [],
  );

  if (anns.length === 0 && !cursor) return null;
  const { w, h } = viewport;
  const X = (n?: number) => ((n ?? 0) / 1000) * w;
  const Y = (n?: number) => ((n ?? 0) / 1000) * h;
  const curX = pos ? X(pos.x) : cursor ? X(cursor.x) : 0;
  const curY = pos ? Y(pos.y) : cursor ? Y(cursor.y) : 0;
  const flipX = curX < 112;
  const flipY = curY < 58;

  return (
    <div className="overlay-root" aria-hidden="true">
      <svg className="overlay-svg" width={w} height={h} viewBox={`0 0 ${w} ${h}`}>
        {marker}
        {anns.map((a) => {
          const px = X(a.x);
          const py = Y(a.y);
          const px2 = a.x2 !== undefined ? X(a.x2) : undefined;
          const py2 = a.y2 !== undefined ? Y(a.y2) : undefined;

          if (a.kind === "box") {
            const bx = px2 !== undefined ? Math.min(px, px2) : px - 42;
            const by = py2 !== undefined ? Math.min(py, py2) : py - 26;
            const bw = px2 !== undefined ? Math.max(24, Math.abs(px2 - px)) : 84;
            const bh = py2 !== undefined ? Math.max(20, Math.abs(py2 - py)) : 52;
            return (
              <g key={a.id} className="ann ann-in" filter="url(#sk-shadow)">
                <rect
                  x={bx}
                  y={by}
                  width={bw}
                  height={bh}
                  rx={10}
                  fill="rgba(56,189,248,0.10)"
                  stroke={ACCENT}
                  strokeWidth={2}
                />
                {a.text && <LabelTag x={bx} y={by - 28} text={a.text} />}
              </g>
            );
          }

          if (a.kind === "circle") {
            const r =
              px2 !== undefined && py2 !== undefined
                ? Math.max(14, Math.hypot(px2 - px, py2 - py))
                : 38;
            return (
              <g key={a.id} className="ann ann-in" filter="url(#sk-shadow)">
                <circle
                  cx={px}
                  cy={py}
                  r={r}
                  fill="rgba(56,189,248,0.10)"
                  stroke={ACCENT}
                  strokeWidth={2}
                />
                {a.text && <LabelTag x={px - 40} y={py + r + 6} text={a.text} />}
              </g>
            );
          }

          if (a.kind === "arrow") {
            const tx = px2 ?? px + 90;
            const ty = py2 ?? py + 56;
            return (
              <g key={a.id} className="ann ann-in" filter="url(#sk-shadow)">
                <line
                  x1={px}
                  y1={py}
                  x2={tx}
                  y2={ty}
                  stroke={ACCENT}
                  strokeWidth={2.5}
                  strokeLinecap="round"
                  markerEnd="url(#sk-arrow)"
                />
                <circle cx={px} cy={py} r={4} fill={ACCENT} />
                {a.text && <LabelTag x={px + 8} y={py - 30} text={a.text} />}
              </g>
            );
          }

          // label (and fallback)
          return (
            <g key={a.id} className="ann ann-in" filter="url(#sk-shadow)">
              <LabelTag x={px} y={py} text={a.text || "Here"} />
            </g>
          );
        })}
      </svg>
      {cursor && pos && (
        <div
          className="sk-cursor-layer"
          style={{ transform: `translate3d(${curX}px, ${curY}px, 0)` }}
        >
          <div className="sk-cursor-inner">
          {arrived && cursor.kind === "drag" && cursor.x2 !== undefined && cursor.y2 !== undefined && (
            <svg className="sk-cursor-trail" width={1} height={1}>
              <line
                x1={0}
                y1={0}
                x2={X(cursor.x2) - X(cursor.x)}
                y2={Y(cursor.y2) - Y(cursor.y)}
                stroke="#8CC2FF"
                strokeWidth={3}
                strokeLinecap="round"
                strokeDasharray="7 6"
              />
            </svg>
          )}
          {arrived && POINTER_KINDS.includes(cursor.kind) && (
            <span key={`ring-${cursor.id}`} className={`sk-cursor-ring kind-${cursor.kind}`} />
          )}
          <CursorArrow />
          <span
            className={`sk-cursor-label${flipX ? " flip-x" : ""}${flipY ? " flip-y" : ""}`}
          >
            Sidekick
          </span>
          </div>
        </div>
      )}
    </div>
  );
}

// Sidekick's pointer: a classic mouse arrow with its tip on the action point.
// A small name label sits beside it so the user knows it is Sidekick, not a
// second real cursor. The arrow is the primary shape, like the macOS pointer.
function CursorArrow() {
  return (
    <svg
      className="sk-cursor-arrow"
      width={30}
      height={38}
      viewBox="0 0 30 38"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id="sk-pointer-fill" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#FFFFFF" />
          <stop offset="55%" stopColor="#F8FAFC" />
          <stop offset="100%" stopColor="#DBEAFE" />
        </linearGradient>
      </defs>
      <path
        d="M 2 2 L 2 27 L 8.6 20.9 L 13.2 31.4 L 18.1 29.2 L 13.7 18.9 L 22.2 18.9 Z"
        fill="url(#sk-pointer-fill)"
        stroke="#0B1220"
        strokeWidth="2.4"
        strokeLinejoin="round"
      />
      <path
        d="M 4.5 6.4 L 4.5 22.2"
        stroke="rgba(15,23,42,0.16)"
        strokeWidth="1.2"
        strokeLinecap="round"
      />
    </svg>
  );
}

function LabelTag({ x, y, text }: { x: number; y: number; text: string }) {
  const fontSize = 13;
  const padX = 10;
  const height = 28;
  // Rough width estimate for the system UI font at 13px.
  const width = Math.max(34, Math.min(320, text.length * 7.3 + padX * 2 + 4));
  const cx = Math.max(4, Math.min(x, window.innerWidth - width - 4));
  const cy = Math.max(4, Math.min(y, window.innerHeight - height - 4));
  const clipped = text.length > 40 ? text.slice(0, 39) + "…" : text;
  return (
    <g>
      <rect
        x={cx}
        y={cy}
        width={width}
        height={height}
        rx={8}
        fill="rgba(24,24,24,0.94)"
        stroke={ACCENT}
        strokeWidth={1.25}
      />
      <text
        x={cx + padX}
        y={cy + height / 2 + fontSize * 0.36}
        fill="#F4F4F4"
        fontSize={fontSize}
        fontWeight={600}
        fontFamily="-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', sans-serif"
      >
        {clipped}
      </text>
    </g>
  );
}
