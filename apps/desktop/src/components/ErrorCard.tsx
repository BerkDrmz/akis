import { useId, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ChevronRight, Clock, LifeBuoy, FileWarning, Globe, HardDrive, ImageOff, KeyRound, Link2Off, ServerCrash, ShieldAlert, Unplug, VideoOff, Wrench, type LucideIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { ErrorCode, Explanation, FixKind } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { openHelp, topicFor } from "@/lib/help";
import { t } from "@/lib/i18n";

const ICON: { [k in ErrorCode]: LucideIcon } = {
  bad_url: Link2Off,
  insecure: ShieldAlert,
  auth: KeyRound,
  forbidden: ShieldAlert,
  not_found: Link2Off,
  proxy_auth: KeyRound,
  rate_limited: Clock,
  server: ServerCrash,
  http: ServerCrash,
  bad_range: FileWarning,
  changed: FileWarning,
  link_mismatch: Link2Off,
  link_expired: Link2Off,
  checksum: FileWarning,
  cert: ShieldAlert,
  cert_time: Clock,
  proxy: Unplug,
  interface: Unplug,
  dns: Globe,
  dns_temp: Globe,
  timeout: Unplug,
  conn_refused: Unplug,
  conn_reset: Unplug,
  offline: Unplug,
  stalled: Unplug,
  network: Unplug,
  disk_full: HardDrive,
  permission: HardDrive,
  bad_path: HardDrive,
  disk: HardDrive,
  video_tool: Wrench,
  video_login: KeyRound,
  video_unavailable: VideoOff,
  video_unsupported: VideoOff,
  video_failed: VideoOff,
  gallery_tool: Wrench,
  gallery_login: KeyRound,
  gallery_empty: ImageOff,
  gallery_partial: ImageOff,
  gallery_failed: ImageOff,
  unknown: FileWarning,
};

/**
 * Hatanın açıklaması (§13 madde 10): ne oldu, neden, ne yapılabilir. İlk öneri birincil düğme;
 * ham hata metni "Ayrıntı"nın altında, seçilip kopyalanabilir.
 */
export function ErrorCard({ x, raw, soft, onFix }: { x: Explanation; raw: string | null; /** Kendiliğinden yeniden denenecek: uyarı tonu. */ soft?: boolean; onFix: (kind: FixKind) => void }) {
  const [open, setOpen] = useState(false);
  const detailId = useId();
  const Icon = ICON[x.code];
  return (
    <motion.section
      key={x.code}
      initial={{ opacity: 0, y: 4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.18, ease: [0.2, 0.9, 0.3, 1] }}
      aria-label={t("Ne oldu", "What happened")}
      className={cn("grid gap-2.5 rounded-xl p-3 ring-1 ring-inset", soft ? "bg-amber-500/8 ring-amber-500/20" : "bg-destructive/6 ring-destructive/15")}
    >
      <div className="flex items-start gap-2.5">
        <span className={cn("grid size-7 shrink-0 place-items-center rounded-lg", soft ? "bg-amber-500/15 text-amber-600 dark:text-amber-400" : "bg-destructive/12 text-destructive")}>
          <Icon className="size-3.5" aria-hidden />
        </span>
        <div className="min-w-0">
          <h3 className="text-13 leading-snug font-semibold">{x.title}</h3>
          <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground">{x.why}</p>
        </div>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {x.fixes.map((f, i) => (
          <Button key={f.kind} size="sm" variant={i === 0 ? "default" : "secondary"} onClick={() => onFix(f.kind)}>
            {f.label}
          </Button>
        ))}
      </div>
      <div>
        <div className="flex items-center gap-3">
          {raw && (
            <button
              type="button"
              aria-expanded={open}
              aria-controls={detailId}
              onClick={() => setOpen((o) => !o)}
              className="flex items-center gap-1 rounded text-11 text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <ChevronRight className={cn("size-3 transition-transform", open && "rotate-90")} aria-hidden /> {t("Ayrıntı", "Details")}
            </button>
          )}
          <button
            type="button"
            onClick={() => openHelp(topicFor(x.code))}
            className="ml-auto flex items-center gap-1 rounded text-11 text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
          >
            <LifeBuoy className="size-3" aria-hidden /> {t("Sorun giderme", "Troubleshooting")}
          </button>
        </div>
        {raw && (
          <AnimatePresence initial={false}>
            {open && (
              <motion.p
                id={detailId}
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.16 }}
                className="overflow-hidden pt-1 font-mono text-11 leading-relaxed break-words text-muted-foreground select-text"
              >
                {raw}
              </motion.p>
            )}
          </AnimatePresence>
        )}
      </div>
    </motion.section>
  );
}
