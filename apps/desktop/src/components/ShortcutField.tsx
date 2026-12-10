import { useEffect, useRef, useState } from "react";
import { Keyboard, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";
import { display, fromEvent, hasStrongModifier } from "@/lib/shortcut";

/** Kısayol kaydedici: düğmeye basınca bir sonraki tuş bileşimini yakalar; Esc vazgeçer. */
export function ShortcutField({
  id,
  value,
  onChange,
  disabled,
}: {
  id: string;
  value: string | null;
  onChange: (v: string | null) => Promise<void>;
  disabled?: boolean;
}) {
  const [recording, setRecording] = useState(false);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const button = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!recording) return;
    const onKey = async (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        setRecording(false);
        setPending(null);
        return;
      }
      const s = fromEvent(e);
      if (!s) return setPending(null);
      if (!hasStrongModifier(s)) {
        setPending(s);
        setError(navigator.platform.includes("Mac") ? t("Kısayolda ⌘, ⌥ ya da ⌃ olmalı; yalnızca ⇧ yazmayı bozar.", "The shortcut needs ⌘, ⌥ or ⌃; ⇧ alone would interfere with typing.") : t("Kısayolda Ctrl, Alt ya da Win olmalı; yalnızca ⇧ yazmayı bozar.", "The shortcut needs Ctrl, Alt or Win; Shift alone would interfere with typing."));
        return;
      }
      setRecording(false);
      setPending(null);
      try {
        await onChange(s);
        setError(null);
      } catch (err) {
        setError(String(err));
      }
      button.current?.focus();
    };
    // Yakalama aşamasında: pencerenin kendi kısayolları (⌘L, ⌘F…) tetiklenmesin.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording, onChange]);

  const shown = recording ? (pending ? display(pending) : t("Tuşlara basın…", "Press keys…")) : value ? display(value) : t("Kısayol yok", "No shortcut");
  return (
    <div className="grid gap-1.5">
      <div className="flex items-center gap-2">
        <button
          id={id}
          ref={button}
          type="button"
          disabled={disabled}
          aria-live="polite"
          onClick={() => {
            setError(null);
            setRecording((r) => !r);
          }}
          onBlur={() => setRecording(false)}
          className={cn(
            "inline-flex h-8 min-w-36 items-center gap-2 rounded-md border border-border bg-transparent px-2.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50",
            recording && "border-primary ring-2 ring-primary/30",
            !value && !recording && "text-muted-foreground",
          )}
        >
          <Keyboard className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
          <span className={cn(value && !recording && "font-mono tracking-wide text-foreground")}>{shown}</span>
        </button>
        {value && !recording && (
          <Button
            type="button"
            size="icon"
            variant="ghost"
            className="size-8 text-muted-foreground"
            aria-label={t("Kısayolu kaldır", "Remove shortcut")}
            onClick={async () => {
              try {
                await onChange(null);
                setError(null);
              } catch (err) {
                setError(String(err));
              }
            }}
          >
            <X className="size-3.5" />
          </Button>
        )}
      </div>
      {recording && <p className="text-xs text-muted-foreground">{t("Esc vazgeçer.", "Esc cancels.")}</p>}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
