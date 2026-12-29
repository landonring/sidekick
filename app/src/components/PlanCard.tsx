// Plan card: shows the step checklist for a task.
import type { PlanStep } from "../lib/api";
import { IconCheck, IconStop, IconX } from "./icons";

interface PlanCardProps {
  summary: string;
  steps: PlanStep[];
}

export default function PlanCard({ summary, steps }: PlanCardProps) {
  const done = steps.filter((s) => s.status === "done").length;
  return (
    <div className="plan-card" aria-label="Task plan">
      <div className="plan-head">
        <span className="eyebrow">Plan</span>
        <span className="plan-count">
          {done}/{steps.length} done
        </span>
      </div>
      {summary && <p className="plan-summary">{summary}</p>}
      <ol className="plan-steps">
        {steps.map((s, i) => {
          const st = s.status ?? "pending";
          return (
            <li key={s.id} className={`plan-step step-${st}`}>
              <span className="step-marker" aria-hidden="true">
                {st === "done" ? (
                  <IconCheck size={11} />
                ) : st === "failed" ? (
                  <IconX size={11} />
                ) : st === "stopped" ? (
                  <IconStop size={10} />
                ) : st === "active" ? (
                  <span className="step-spinner" />
                ) : (
                  <span className="step-index">{i + 1}</span>
                )}
              </span>
              <span className="step-title">{s.title}</span>
              <span className="sr-only">
                {st === "done"
                  ? "done"
                  : st === "active"
                    ? "in progress"
                    : st === "failed"
                      ? "failed"
                      : st === "stopped"
                        ? "stopped"
                        : "pending"}
              </span>
            </li>
          );
        })}
      </ol>
    </div>
  );
}
