// Confirm and question cards: the two ways the agent pauses to talk to you.
import { useState, type FormEvent } from "react";
import type { Action } from "../lib/api";
import { describeAction, humanizeReason } from "../lib/format";
import { IconAlert, IconSend, IconShield } from "./icons";

interface ConfirmCardProps {
  action: Action;
  goal: string;
  risky: boolean;
  reasons: string[];
  resolved?: boolean;
  approved?: boolean;
  onAnswer: (approved: boolean) => void | Promise<void>;
}

export function ConfirmCard({
  action,
  goal,
  risky,
  reasons,
  resolved,
  approved,
  onAnswer,
}: ConfirmCardProps) {
  const [busy, setBusy] = useState(false);
  const desc = describeAction(action);
  const uniqueReasons = Array.from(
    new Set(reasons.map((r) => humanizeReason(r)).filter(Boolean)),
  );

  const answer = async (ok: boolean) => {
    if (busy || resolved) return;
    setBusy(true);
    try {
      await onAnswer(ok);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={`confirm-card ${resolved ? "is-resolved" : ""}`} role="group" aria-label="Action needs your OK">
      <div className="confirm-head">
        <span className={`confirm-badge ${risky ? "badge-risk" : "badge-safe"}`}>
          {risky ? <IconAlert size={12} /> : <IconShield size={12} />}
          {risky ? "Check this first" : "Your OK"}
        </span>
      </div>
      <p className="confirm-ask">Sidekick wants to:</p>
      <p className="confirm-action">{desc.text}</p>
      {desc.detail && <p className="confirm-detail">{desc.detail}</p>}
      {action.say && <p className="confirm-say">“{action.say}”</p>}
      {uniqueReasons.length > 0 && (
        <ul className="confirm-reasons">
          {uniqueReasons.map((r) => (
            <li key={r}>{r}</li>
          ))}
        </ul>
      )}
      {goal && <p className="confirm-goal">Task: {goal}</p>}
      {resolved ? (
        <p className={`confirm-result ${approved ? "is-ok" : "is-no"}`}>
          {approved ? "You approved this action." : "You rejected this action."}
        </p>
      ) : (
        <div className="confirm-buttons">
          <button
            type="button"
            className="btn btn-danger"
            disabled={busy}
            onClick={() => void answer(false)}
          >
            Reject
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={() => void answer(true)}
          >
            Approve
          </button>
        </div>
      )}
    </div>
  );
}

interface QuestionCardProps {
  question: string;
  goal: string;
  resolved?: boolean;
  answer?: string;
  onAnswer: (answer: string) => void | Promise<void>;
}

export function QuestionCard({ question, goal, resolved, answer, onAnswer }: QuestionCardProps) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);

  const send = async (e?: FormEvent) => {
    e?.preventDefault();
    const text = value.trim();
    if (!text || busy || resolved) return;
    setBusy(true);
    try {
      await onAnswer(text);
      setValue("");
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className={`confirm-card question-card ${resolved ? "is-resolved" : ""}`} onSubmit={(e) => void send(e)}>
      <div className="confirm-head">
        <span className="confirm-badge badge-ask">Question</span>
      </div>
      <p className="confirm-action">{question}</p>
      {goal && <p className="confirm-goal">Task: {goal}</p>}
      {resolved ? (
        <p className="confirm-result is-ok">You answered: {answer || "(empty)"}</p>
      ) : (
        <div className="question-row">
          <input
            className="input"
            value={value}
            onChange={(e) => setValue(e.target.value)}
            placeholder="Type your answer…"
            aria-label="Answer Sidekick's question"
            autoFocus
          />
          <button type="submit" className="btn btn-primary btn-icon" disabled={busy || !value.trim()} aria-label="Send answer">
            <IconSend size={14} />
          </button>
        </div>
      )}
    </form>
  );
}
