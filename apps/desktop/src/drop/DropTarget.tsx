import { useEffect, useState } from "react";
import { ArrowDownToLine, Check, X } from "lucide-react";
import { engine } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const LIST_FILE = /\.(ef2|txt|lst)$/i;

/**
 * Yüzen bırakma hedefi penceresi (A10): her zaman üstte durur; tarayıcıdan sürüklenen
 * bağlantıları ya da .ef2/.txt/.lst liste dosyalarını kabul edip ana pencereye aktarır.
 */
export function DropTarget() {
  const [over, setOver] = useState(false);
  const [flash, setFlash] = useState(false);

  useEffect(() => {
    let off: (() => void) | undefined;
    import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent((ev) => {
          const p = ev.payload;
          if (p.type === "enter" || p.type === "over") setOver(true);
          else if (p.type === "leave") setOver(false);
          else if (p.type === "drop") {
            setOver(false);
            const file = p.paths.find((x) => LIST_FILE.test(x));
            if (file) {
              setFlash(true);
              setTimeout(() => setFlash(false), 900);
              void engine.dropTargetSubmit(null, file);
            }
          }
        })
        .then((f) => (off = f)),
    );
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") void engine.dropTargetClose();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      off?.();
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  const onDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setOver(false);
    const raw = e.dataTransfer.getData("text/uri-list") || e.dataTransfer.getData("text/plain");
    const cleaned = raw
      .split(/\r?\n/)
      .filter((l) => l.trim() && !l.startsWith("#"))
      .join("\n");
    if (!cleaned) return;
    setFlash(true);
    setTimeout(() => setFlash(false), 900);
    void engine.dropTargetSubmit(cleaned, null);
  };

  return (
    <main
      aria-label={t("Akış bırakma hedefi", "Akış drop target")}
      data-tauri-drag-region
      onDragOver={(e) => {
        const types = e.dataTransfer.types;
        if (types.includes("text/uri-list") || types.includes("text/plain")) {
          e.preventDefault();
          setOver(true);
        }
      }}
      onDragLeave={(e) => e.currentTarget === e.target && setOver(false)}
      onDrop={onDrop}
      onDoubleClick={() => void engine.panelOpenMain()}
      className={cn(
        "relative flex h-screen w-screen flex-col items-center justify-center gap-1.5 overflow-hidden border-2 border-dashed bg-background p-3 text-center transition-colors select-none",
        over ? "border-primary bg-primary/10" : flash ? "border-success bg-success/10" : "border-border/80",
      )}
    >
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {flash
          ? t("Bağlantı Akış'a gönderildi.", "Link sent to Akış.")
          : t("Akış bırakma hedefi hazır. Bağlantı ya da liste dosyası bırakın.", "Akış drop target ready. Drop links or a list file.")}
      </span>
      <button
        type="button"
        aria-label={t("Bırakma hedefini kapat", "Close drop target")}
        title={t("Kapat (Esc)", "Close (Esc)")}
        onClick={(e) => {
          e.stopPropagation();
          void engine.dropTargetClose();
        }}
        className="absolute top-1.5 right-1.5 inline-flex size-5 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
      >
        <X className="size-3.5" aria-hidden />
      </button>
      <span
        data-tauri-drag-region
        className={cn(
          "grid size-9 place-items-center rounded-xl transition-transform",
          over ? "scale-110 bg-primary text-primary-foreground" : flash ? "bg-success text-white" : "bg-primary/12 text-primary",
        )}
        aria-hidden
      >
        {flash ? <Check className="size-4.5" /> : <ArrowDownToLine className="size-4.5" />}
      </span>
      <p data-tauri-drag-region className="text-xs font-medium leading-tight text-foreground">
        {over ? t("Bırak!", "Drop!") : flash ? t("Gönderildi", "Sent") : t("Akış'a bırak", "Drop to Akış")}
      </p>
      <p data-tauri-drag-region className="text-10h leading-tight text-muted-foreground">
        {t("Bağlantı · .ef2 · .txt", "Link · .ef2 · .txt")}
      </p>
    </main>
  );
}
