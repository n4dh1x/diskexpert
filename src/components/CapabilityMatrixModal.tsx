import { CheckCircle, X, XCircle } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import { FS_COLORS } from "../types/disk";

export function CapabilityMatrixModal() {
  const { showCapsModal, setModal, capabilities } = useDiskStore();
  if (!showCapsModal || !capabilities) return null;

  const badge = (ok: boolean) =>
    ok ? (
      <CheckCircle size={15} weight="fill" style={{ color: "var(--success)" }} />
    ) : (
      <XCircle size={15} weight="fill" style={{ color: "var(--text-muted)", opacity: 0.45 }} />
    );

  return (
    <div
      className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) setModal("showCapsModal", false);
      }}
    >
      <div className="w-full max-w-3xl mac-sheet overflow-hidden flex flex-col max-h-[85vh]">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div>
            <h2 className="text-[15px] font-semibold">Filesystem Engines & Tool Diagnostics</h2>
            <p className="text-[11px] font-mono-num" style={{ color: "var(--text-muted)" }}>
              Platform: {capabilities.platform}
            </p>
          </div>
          <button
            type="button"
            onClick={() => setModal("showCapsModal", false)}
            className="p-1 rounded-md hover:bg-[var(--bg-hover)]"
            style={{ color: "var(--text-secondary)" }}
          >
            <X size={16} />
          </button>
        </div>

        <div className="p-5 overflow-y-auto flex flex-col gap-6">
          <table className="w-full text-[12px] border-collapse">
            <thead>
              <tr className="border-b text-left" style={{ borderColor: "var(--border-strong)", color: "var(--text-muted)" }}>
                <th className="py-2 pr-3">Filesystem</th>
                <th className="py-2 pr-3">Engine</th>
                <th className="py-2 px-2 text-center">Shrink</th>
                <th className="py-2 px-2 text-center">Grow</th>
                <th className="py-2 px-2 text-center">Move</th>
                <th className="py-2 px-2 text-center">Format</th>
                <th className="py-2 px-2 text-center">Check</th>
              </tr>
            </thead>
            <tbody>
              {capabilities.filesystems.map((f) => {
                const pal = FS_COLORS[f.filesystem] ?? FS_COLORS.unknown;
                return (
                  <tr key={f.filesystem} className="border-b" style={{ borderColor: "var(--border-subtle)" }}>
                    <td className="py-2.5 pr-3">
                      <span
                        className="px-2 py-0.5 rounded text-[11px] font-mono-num font-semibold text-white"
                        style={{ backgroundColor: pal.solid }}
                      >
                        {pal.label}
                      </span>
                    </td>
                    <td className="py-2.5 pr-3">
                      <div className="font-medium">{f.engine_name}</div>
                      <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                        {f.notes}
                      </div>
                    </td>
                    <td className="py-2.5 px-2 text-center"><div className="flex justify-center">{badge(f.can_shrink)}</div></td>
                    <td className="py-2.5 px-2 text-center"><div className="flex justify-center">{badge(f.can_grow)}</div></td>
                    <td className="py-2.5 px-2 text-center"><div className="flex justify-center">{badge(f.can_move)}</div></td>
                    <td className="py-2.5 px-2 text-center"><div className="flex justify-center">{badge(f.can_format)}</div></td>
                    <td className="py-2.5 px-2 text-center"><div className="flex justify-center">{badge(f.can_check)}</div></td>
                  </tr>
                );
              })}
            </tbody>
          </table>

          <section className="flex flex-col gap-2">
            <h3 className="text-[12px] font-semibold uppercase tracking-wider" style={{ color: "var(--text-muted)" }}>
              Detected System & Userspace Utilities
            </h3>
            <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
              {capabilities.tools.map((t) => (
                <div
                  key={t.name}
                  className="mac-group px-3 py-2 flex flex-col gap-0.5"
                >
                  <div className="flex items-center justify-between">
                    <span className="text-[12px] font-mono-num font-semibold">{t.name}</span>
                    <span
                      className="text-[10px] font-semibold px-1.5 py-0.5 rounded"
                      style={{
                        backgroundColor: t.installed ? "var(--success-soft)" : "var(--warning-soft)",
                        color: t.installed ? "var(--success)" : "var(--warning)",
                      }}
                    >
                      {t.installed ? "Installed" : "Missing"}
                    </span>
                  </div>
                  <div className="text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
                    {t.installed ? t.path : t.install_hint}
                  </div>
                </div>
              ))}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
