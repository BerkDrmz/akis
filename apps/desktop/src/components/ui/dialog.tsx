import { useEffect, useId, type ReactNode } from "react";
import { motion } from "motion/react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useUiBusy } from "@/lib/busy";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** Ortak pencere: karartılmış arka plan, Escape ve dışarı tıklama kapatır. `AnimatePresence` içinde kullanın. */
export function Dialog({ title, onClose, children, className, bare }: { title: string; onClose: () => void; children: ReactNode; className?: string; /** Başlık yalnızca ekran okuyucuya; içerik kendi başlığını çizer. */ bare?: boolean }) {
  const titleId = useId();
  useUiBusy();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <motion.div
      className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/35 p-6 backdrop-blur-[2px]"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <motion.section
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className={cn("relative w-full max-w-lg rounded-2xl border border-border bg-background p-5 shadow-[0_24px_64px_-16px_rgb(0_0_0/0.35)]", className)}
        initial={{ y: -10, scale: 0.985, opacity: 0 }}
        animate={{ y: 0, scale: 1, opacity: 1 }}
        transition={{ type: "spring", stiffness: 420, damping: 34, mass: 0.7 }}
      >
        {bare ? (
          <>
            <h2 id={titleId} className="sr-only">{title}</h2>
            <Button variant="ghost" size="icon" className="absolute top-3 right-3 z-10 text-muted-foreground" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
          </>
        ) : (
          <div className="mb-4 flex items-center">
            <h2 id={titleId} className="text-base font-semibold">{title}</h2>
            <Button variant="ghost" size="icon" className="ml-auto" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
          </div>
        )}
        {children}
      </motion.section>
    </motion.div>
  );
}

export const field = "h-9 w-full rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring";
export const area = "min-h-16 w-full rounded-md border border-border bg-transparent px-3 py-2 font-mono text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring";
