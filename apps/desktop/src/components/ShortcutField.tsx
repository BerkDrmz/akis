import { useEffect, useRef, useState } from "react";
import { Keyboard, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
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
        setError(`Kısayolda ${navigator.platform.includes("Mac") ? "⌘, ⌥ ya da ⌃" : "Ctrl, Alt ya da Win"} olmalı; yalnızca ⇧ yazmayı bozar.`);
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

  const shown = recording ? (pending ? display(pending) : "Tuşlara basın…") : value ? display(value) : "Kısayol yok";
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
            aria-label="Kısayolu kaldır"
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
      {recording && <p className="text-xs text-muted-foreground">Esc vazgeçer.</p>}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
