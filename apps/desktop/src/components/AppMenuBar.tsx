import { useEffect, useRef, useState } from "react";
import { t } from "@/lib/i18n";
import type { MenuAction } from "@/lib/engine";

type MenuItem = { label: string; hint?: string; action: () => void } | "sep";
type TopMenu = { id: string; label: string; items: MenuItem[] };

/**
 * Windows ve Linux için uygulama içi üst menü çubuğu (P12).
 * macOS'ta yerel `NSMenu` bulunduğu için bu bileşen yalnızca Windows/Linux'ta çizilir.
 */
export function AppMenuBar({
  onMenu,
  onOpenSettings,
  onOpenPalette,
  onOpenAdd,
  onPauseAll,
  onStartMainQueue,
}: {
  onMenu: (a: MenuAction) => void;
  onOpenSettings: () => void;
  onOpenPalette: () => void;
  onOpenAdd: () => void;
  onPauseAll: () => void;
  onStartMainQueue: () => void;
}) {
  const [open, setOpen] = useState<string | null>(null);
  const barRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (barRef.current && !barRef.current.contains(e.target as Node)) setOpen(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(null);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const menus: TopMenu[] = [
    {
      id: "file",
      label: t("Dosya", "File"),
      items: [
        { label: t("Toplu ekle…", "Bulk add…"), hint: "Ctrl+N", action: onOpenAdd },
        { label: t("Komut paleti…", "Command palette…"), hint: "Ctrl+K", action: onOpenPalette },
        "sep",
        { label: t("Genel ayarlar…", "General settings…"), hint: "Ctrl+,", action: onOpenSettings },
      ],
    },
    {
      id: "view",
      label: t("Görünüm", "View"),
      items: [
        { label: t("Kenar çubuğunu göster/gizle", "Toggle sidebar"), hint: "Ctrl+Alt+S", action: () => onMenu("sidebar") },
        { label: t("Bırakma hedefi penceresi", "Floating drop target"), hint: "Ctrl+Alt+D", action: () => onMenu("drop_target") },
        { label: t("Mini pencere", "Mini window"), hint: "Ctrl+Alt+M", action: () => onMenu("mini") },
      ],
    },
    {
      id: "queues",
      label: t("Kuyruklar", "Queues"),
      items: [
        { label: t("Ana kuyruğu başlat", "Start main queue"), action: onStartMainQueue },
        { label: t("Tümünü duraklat", "Pause all"), action: onPauseAll },
      ],
    },
    {
      id: "help",
      label: t("Yardım", "Help"),
      items: [
        { label: t("Kullanım kılavuzu", "User guide"), hint: "F1", action: () => onMenu("guide") },
        { label: t("Klavye kısayolları", "Keyboard shortcuts"), hint: "Ctrl+/", action: () => onMenu("shortcuts") },
        { label: t("Sorun giderme", "Troubleshooting"), action: () => onMenu("troubleshoot") },
        "sep",
        { label: t("Sorun bildir…", "Report a problem…"), action: () => onMenu("report") },
        { label: t("Güncellemeleri denetle…", "Check for updates…"), action: () => onMenu("updates") },
        "sep",
        { label: t("Akış hakkında", "About Akış"), action: () => onMenu("about") },
      ],
    },
  ];

  return (
    <div
      ref={barRef}
      role="menubar"
      aria-label={t("Uygulama menüsü", "Application menu")}
      className="flex h-7 shrink-0 items-center gap-0.5 border-b border-border bg-muted/40 px-2 text-xs select-none"
    >
      {menus.map((m) => (
        <div key={m.id} className="relative">
          <button
            type="button"
            role="menuitem"
            aria-haspopup="menu"
            aria-expanded={open === m.id}
            onClick={() => setOpen((cur) => (cur === m.id ? null : m.id))}
            onMouseEnter={() => open && setOpen(m.id)}
            className={`rounded px-2 py-0.5 transition-colors ${open === m.id ? "bg-accent text-foreground" : "text-muted-foreground hover:bg-accent/70 hover:text-foreground"}`}
          >
            {m.label}
          </button>
          {open === m.id && (
            <div
              role="menu"
              className="absolute top-full left-0 z-50 mt-0.5 min-w-52 rounded-md border border-border bg-background p-1 shadow-lg"
            >
              {m.items.map((it, idx) =>
                it === "sep" ? (
                  <div key={idx} className="my-1 h-px bg-border" />
                ) : (
                  <button
                    key={it.label}
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setOpen(null);
                      it.action();
                    }}
                    className="flex w-full items-center justify-between gap-4 rounded px-2.5 py-1.5 text-left text-xs hover:bg-accent"
                  >
                    <span>{it.label}</span>
                    {it.hint && <span className="font-mono text-[10px] text-muted-foreground">{it.hint}</span>}
                  </button>
                ),
              )}
            </div>
          )}
        </div>
      ))}
    </div>
  );
}
