import { createContext, useContext, useEffect, useId, useRef, type ReactNode } from "react";
import { motion } from "motion/react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useUiBusy } from "@/lib/busy";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/**
 * Ayarlar penceresi gibi bir kabın içinde açılan pencere, kendi katmanı olmadan sayfa olarak çizilir
 * (başlık, içerik, `data-dialog-footer` satırı). İçindeki alt pencereler yine normal açılır.
 */
export const DialogEmbed = createContext(false);

/** Açık pencerelerin sırası: Esc yalnızca en üstteki pencereyi kapatır. */
const dialogStack: string[] = [];

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusablesIn(el: HTMLElement): HTMLElement[] {
  return [...el.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((n) => n.offsetParent !== null || n === document.activeElement);
}

/**
 * Ortak pencere (O03, O04): karartılmış arka plan, odak tuzağı, kapanınca eski odağa dönüş,
 * en üstteki pencere için Escape, sekmeli pencerelerde Ctrl+Tab ve tablist ok tuşları.
 * Pencere ekrandan uzunsa kendi içinde kayar; düğme satırına `data-dialog-footer` verin ki altta sabit kalsın.
 * `AnimatePresence` içinde kullanın.
 */
export function Dialog({ title, onClose, children, className, bare }: { title: string; onClose: () => void; children: ReactNode; className?: string; /** Başlık yalnızca ekran okuyucuya; içerik kendi başlığını çizer. */ bare?: boolean }) {
  const titleId = useId();
  const panelRef = useRef<HTMLElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const embedded = useContext(DialogEmbed);
  useUiBusy();

  useEffect(() => {
    // Gömülü sayfada odak, Esc ve sekme tuşlarını dıştaki pencere yönetir.
    if (embedded) return;
    const prevFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialogStack.push(titleId);
    const raf = requestAnimationFrame(() => {
      const panel = panelRef.current;
      if (!panel) return;
      if (!panel.contains(document.activeElement)) {
        const list = focusablesIn(panel);
        // Kapat (X) düğmesinden önce gerçek içerik denetimine odaklan (varsa).
        const first = list.find((el) => !el.hasAttribute("data-dialog-close")) ?? list[0] ?? panel;
        first.focus();
      }
    });

    const onKey = (e: KeyboardEvent) => {
      if (dialogStack[dialogStack.length - 1] !== titleId) return;
      const panel = panelRef.current;
      if (!panel) return;

      if (e.key === "Escape") {
        // Açık bağlam menüsü varsa önce o kapansın.
        if (document.querySelector("[data-akis-menu]")) return;
        e.preventDefault();
        e.stopPropagation();
        closeRef.current();
        return;
      }

      // Sekmeli pencerelerde Ctrl+Tab / Ctrl+Shift+Tab sekme değiştirir (O03).
      if (e.key === "Tab" && e.ctrlKey) {
        const tabs = [...panel.querySelectorAll<HTMLElement>('[role="tablist"] [role="tab"]:not([disabled])')];
        if (tabs.length > 1) {
          e.preventDefault();
          const cur = Math.max(0, tabs.findIndex((x) => x.getAttribute("aria-selected") === "true"));
          const next = tabs[(cur + (e.shiftKey ? -1 : 1) + tabs.length) % tabs.length];
          next.click();
          next.focus();
          return;
        }
      }

      // Tab odak tuzağı.
      if (e.key === "Tab" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const list = focusablesIn(panel);
        if (list.length === 0) {
          e.preventDefault();
          panel.focus();
          return;
        }
        const first = list[0];
        const last = list[list.length - 1];
        const active = document.activeElement as HTMLElement | null;
        if (e.shiftKey) {
          if (!active || active === first || !panel.contains(active)) {
            e.preventDefault();
            last.focus();
          }
        } else if (!active || active === last || !panel.contains(active)) {
          e.preventDefault();
          first.focus();
        }
        return;
      }

      // Sekme çubuğu (tablist) içinde sol/sağ/Home/End ok tuşları (O03/O04).
      if (e.target instanceof HTMLElement && e.target.getAttribute("role") === "tab") {
        const list = e.target.closest('[role="tablist"]');
        if (list && panel.contains(list)) {
          const tabs = [...list.querySelectorAll<HTMLElement>('[role="tab"]:not([disabled])')];
          const idx = tabs.indexOf(e.target);
          if (idx >= 0 && tabs.length > 1) {
            let next: number | null = null;
            if (e.key === "ArrowRight") next = (idx + 1) % tabs.length;
            else if (e.key === "ArrowLeft") next = (idx - 1 + tabs.length) % tabs.length;
            else if (e.key === "Home") next = 0;
            else if (e.key === "End") next = tabs.length - 1;
            if (next !== null) {
              e.preventDefault();
              tabs[next].click();
              tabs[next].focus();
            }
          }
        }
      }
    };

    window.addEventListener("keydown", onKey, true);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("keydown", onKey, true);
      const idx = dialogStack.lastIndexOf(titleId);
      if (idx >= 0) dialogStack.splice(idx, 1);
      if (prevFocus && document.contains(prevFocus)) {
        requestAnimationFrame(() => prevFocus.focus());
      }
    };
  }, [titleId, embedded]);

  if (embedded) {
    return (
      <section aria-labelledby={titleId} className="grid gap-4">
        <h2 id={titleId} className="text-base font-semibold">{title}</h2>
        <DialogEmbed.Provider value={false}>{children}</DialogEmbed.Provider>
      </section>
    );
  }

  return (
    <motion.div
      className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/30 p-6"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <motion.section
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        className={cn(
          "relative max-h-[calc(100dvh-3rem)] w-full max-w-lg overflow-y-auto overscroll-contain rounded-[26px] bg-background p-5 shadow-[0_0_0_0.5px_rgb(0_0_0/0.16),inset_0_0_0_0.75px_var(--cam-kenar),0_28px_72px_-18px_rgb(0_0_0/0.42)] outline-none",
          // Alçak pencerede içerik kayar; data-dialog-footer ile işaretli düğme satırı hep görünür kalır.
          // Satır panelin alt boşluğuna (p-5) uzanır; altından kayan içerik görünmez.
          "[&_[data-dialog-footer]]:sticky [&_[data-dialog-footer]]:-bottom-5 [&_[data-dialog-footer]]:z-10 [&_[data-dialog-footer]]:-mb-5 [&_[data-dialog-footer]]:bg-background [&_[data-dialog-footer]]:pb-7",
          className,
        )}
        initial={{ y: -10, scale: 0.985, opacity: 0 }}
        animate={{ y: 0, scale: 1, opacity: 1 }}
        transition={{ type: "spring", stiffness: 420, damping: 34, mass: 0.7 }}
      >
        {bare ? (
          <>
            <h2 id={titleId} className="sr-only">{title}</h2>
            <Button data-dialog-close variant="ghost" size="icon" className="absolute top-3 right-3 z-10 text-muted-foreground" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
          </>
        ) : (
          <div className="mb-4 flex items-center">
            <h2 id={titleId} className="text-base font-semibold">{title}</h2>
            <Button data-dialog-close variant="ghost" size="icon" className="ml-auto" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
          </div>
        )}
        {children}
      </motion.section>
    </motion.div>
  );
}

export const field = "h-9 w-full rounded-lg border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring";
export const area = "min-h-16 w-full rounded-lg border border-border bg-transparent px-3 py-2 font-mono text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring";
