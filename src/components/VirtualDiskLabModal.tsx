import { useState } from "react";
import { Flask, X } from "@phosphor-icons/react";
import { useDiskStore } from "../store/useDiskStore";
import type { LabPreset } from "../types/disk";

const PRESETS: { id: LabPreset; title: string; desc: string; defaultMib: number }[] = [
  {
    id: "blank_gpt",
    title: "Blank GPT Disk (Unallocated)",
    desc: "Clean empty GPT disk image so you can create and lay out partitions from scratch.",
    defaultMib: 512,
  },
  {
    id: "cross_platform_mix",
    title: "Cross-Platform Mix",
    desc: "exFAT + FAT32 + ext4 with nested sample files and SHA-256 manifest.",
    defaultMib: 384,
  },
  {
    id: "exfat_ntfs_dual",
    title: "exFAT + NTFS Dual",
    desc: "Shared exFAT volume next to a Windows NTFS volume (requires ntfsprogs).",
    defaultMib: 320,
  },
  {
    id: "apple_cross_platform",
    title: "Apple + Windows Mix",
    desc: "APFS container + exFAT + FAT32 on a single GPT disk image.",
    defaultMib: 448,
  },
  {
    id: "exfat_stress",
    title: "exFAT Stress Disk",
    desc: "Large populated exFAT volume ideal for testing shrink, grow, and FAT heap-shift.",
    defaultMib: 256,
  },
  {
    id: "fat32_stress",
    title: "FAT32 Nested Dir Stress",
    desc: "FAT32 volume with deep directories to test '.' / '..' relinking and 65,525 cluster guard.",
    defaultMib: 160,
  },
];

export function VirtualDiskLabModal() {
  const { showLabModal, setModal, createLab, loading } = useDiskStore();
  const [preset, setPreset] = useState<LabPreset>("cross_platform_mix");
  const [name, setName] = useState("Multi-FS Sandbox");
  const [sizeMib, setSizeMib] = useState(384);

  if (!showLabModal) return null;

  return (
    <div className="fixed inset-0 z-50 bg-black/45 flex items-center justify-center p-4">
      <div className="w-full max-w-xl mac-sheet overflow-hidden">
        <div className="px-5 py-4 border-b flex items-center justify-between" style={{ borderColor: "var(--border-subtle)" }}>
          <div className="flex items-center gap-2">
            <Flask size={18} style={{ color: "var(--accent)" }} weight="fill" />
            <h2 className="text-[15px] font-semibold">Virtual Disk Lab</h2>
          </div>
          <button onClick={() => setModal("showLabModal", false)} className="p-1 rounded-lg">
            <X size={18} />
          </button>
        </div>

        <div className="p-5 flex flex-col gap-4">
          <p className="text-[12px] m-0" style={{ color: "var(--text-secondary)" }}>
            Create real GPT <code>.img</code> disk images populated with files and SHA-256 checksums for risk-free resizing, moving, and verification without touching physical drives.
          </p>

          <div className="grid grid-cols-1 gap-2">
            {PRESETS.map((p) => {
              const active = p.id === preset;
              return (
                <button
                  key={p.id}
                  onClick={() => {
                    setPreset(p.id);
                    setSizeMib(p.defaultMib);
                  }}
                  className="text-left px-3.5 py-2.5 rounded-xl border transition-colors"
                  style={{
                    borderColor: active ? "var(--accent)" : "var(--border-subtle)",
                    backgroundColor: active ? "var(--accent-soft)" : "var(--bg-window)",
                  }}
                >
                  <div className="flex items-center justify-between">
                    <span className="text-[13px] font-semibold">{p.title}</span>
                    <span className="text-[11px] font-mono-num" style={{ color: "var(--text-muted)" }}>
                      {p.defaultMib} MiB
                    </span>
                  </div>
                  <div className="text-[11px] mt-0.5" style={{ color: "var(--text-secondary)" }}>
                    {p.desc}
                  </div>
                </button>
              );
            })}
          </div>

          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-secondary)" }}>
                Disk Name
              </label>
              <input
                value={name}
                onChange={(e) => setName(e.target.value)}
                className="px-3 py-1.5 rounded-lg border text-[12px]"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              />
            </div>
            <div className="flex flex-col gap-1">
              <label className="text-[11px] font-medium" style={{ color: "var(--text-secondary)" }}>
                Total Size (MiB)
              </label>
              <input
                type="number"
                min={128}
                max={16384}
                value={sizeMib}
                onChange={(e) => setSizeMib(Math.max(128, Number(e.target.value) || 256))}
                className="px-3 py-1.5 rounded-lg border text-[12px] font-mono-num"
                style={{ backgroundColor: "var(--bg-window)", borderColor: "var(--border-strong)" }}
              />
            </div>
          </div>

          <div className="flex justify-end gap-2 pt-2">
            <button
              onClick={() => setModal("showLabModal", false)}
              className="px-4 py-2 rounded-lg text-[12px] font-medium border"
              style={{ borderColor: "var(--border-strong)" }}
            >
              Cancel
            </button>
            <button
              disabled={loading}
              onClick={() => createLab(preset, name.trim() || "Sandbox Disk", sizeMib)}
              className="px-4 py-2 rounded-lg text-[12px] font-semibold text-white disabled:opacity-50"
              style={{ backgroundColor: "var(--accent)" }}
            >
              {loading ? "Building Image..." : "Create Virtual Disk"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
