import { Warning, ArrowClockwise } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";

export function RecoveryBanner() {
  const { journals, resumeJournal } = useDiskStore();
  if (journals.length === 0) return null;

  return (
    <div
      className="px-5 py-2.5 border-b flex flex-wrap items-center justify-between gap-3"
      style={{
        backgroundColor: "var(--warning-soft)",
        borderColor: "var(--warning)",
        color: "var(--text-primary)",
      }}
    >
      <div className="flex items-center gap-2 text-[12px]">
        <Warning size={16} weight="fill" style={{ color: "var(--warning)" }} />
        <span>
          <strong>Crash Recovery Available:</strong> {journals.length} interrupted partition move journal(s) detected. Resume safely from last durable WAL checkpoint.
        </span>
      </div>
      <div className="flex gap-2">
        {journals.map((j) => (
          <button
            key={j.id}
            onClick={() => resumeJournal(j.id, j.target_path)}
            className="px-3 py-1 rounded-md text-[11px] font-semibold flex items-center gap-1.5 text-white"
            style={{ backgroundColor: "var(--warning)" }}
          >
            <ArrowClockwise size={12} weight="bold" />
            Resume ({j.completed_chunks}/{j.total_chunks})
          </button>
        ))}
      </div>
    </div>
  );
}
