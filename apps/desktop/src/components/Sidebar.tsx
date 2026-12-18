import { Fragment, useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { CheckCircle2, ChevronRight, CircleDashed, Clock, FileText, Folder, LogOut, Moon, Power, Layers, ListOrdered, Pencil, Play, Plus, RefreshCw, Square, Tags } from "lucide-react";
import { ICONS } from "@/components/add/parts";
import { Button } from "@/components/ui/button";
import type { Category, Queue } from "@/lib/engine";
import { inView, sameView, type Item, type View } from "@/lib/view";
import { cn } from "@/lib/utils";
import { whenText } from "@/components/QueueDialog";
import { t } from "@/lib/i18n";
import { categoryName, queueName } from "@/lib/names";

type Props = {
  /** Piksel; kullanıcı sürükleyerek değiştirir (P11). */
  width: number;
  items: Item[];
  queues: Queue[];
  categories: Category[];
  view: View;
  onView: (v: View) => void;
  onStartQueue: (q: Queue) => void;
  onStopQueue: (q: Queue) => void;
  onEditQueue: (q: Queue | null) => void;
  onEditCategories: () => void;
  /** Kuyruk satırında sağ tık: başlat/durdur ve "Bitince" menüsü. */
  onQueueMenu?: (q: Queue, x: number, y: number) => void;
  /** Satırlar kenar çubuğundaki bir kuyruğa bırakılınca (sürükle-bırak ile kuyruğa taşıma). */
  onDropToQueue: (q: Queue, ids: number[]) => void;
};

/** Kuyruk bitince yapılacak iş (`Schedule.when_done`) için kısa ad; "nothing" için null. */
export function whenDoneText(q: Queue): string | null {
  switch (q.schedule.when_done.kind) {
    case "quit":
      return t("Akış'tan çık", "quit Akış");
    case "sleep":
      return t("bilgisayarı uyut", "sleep");
    case "hibernate":
      return t("hazırda beklet", "hibernate");
    case "shutdown":
      return t("bilgisayarı kapat", "shut down");
    case "open":
      return t("dosya aç", "open a file");
    default:
      return null;
  }
}

/**
 * Kuyrukta bir "Bitince" işi seçiliyse ▶ düğmesinin yanındaki küçük simge: ayar unutulup bilgisayar
 * beklenmedik anda uyumasın ya da kapanmasın.
 */
export function WhenDoneMark({ q, className }: { q: Queue; className?: string }) {
  const text = whenDoneText(q);
  if (!text) return null;
  const kind = q.schedule.when_done.kind;
  const Icon = kind === "shutdown" ? Power : kind === "quit" ? LogOut : kind === "open" ? FileText : Moon;
  const label = t(`Bitince: ${text}`, `When done: ${text}`);
  return (
    <span className={cn("inline-flex", className)} title={label} aria-label={label} role="img">
      <Icon className="size-3.5" aria-hidden />
    </span>
  );
}

/** Boş kategoriler katlı mı açık mı; pencereler arasında ve yeniden açılışta hatırlanır. */
const EMPTY_KEY = "akis.sidebar.emptyCategoriesOpen";

function readOpen(): boolean {
  try {
    return localStorage.getItem(EMPTY_KEY) === "1";
  } catch {
    return false;
  }
}

/** Kategori ağacı (B04): Tümü / Bitmemiş / Bitmiş, kuyruklar ve kategoriler; her düğümde sayı. */
export function Sidebar({ width, items, queues, categories, view, onView, onStartQueue, onStopQueue, onEditQueue, onEditCategories, onDropToQueue, onQueueMenu }: Props) {
  const count = (v: View) => items.reduce((n, it) => n + (inView(it, v, queues) ? 1 : 0), 0);
  const [emptyOpen, setEmptyOpen] = useState(readOpen);
  const toggleEmpty = () => {
    const next = !emptyOpen;
    setEmptyOpen(next);
    try {
      localStorage.setItem(EMPTY_KEY, next ? "1" : "0");
    } catch {
      /* saklanamazsa yalnızca bu oturumda geçerli */
    }
  };
  // Boş kategoriler "Diğer kategoriler (N)" altında katlanır. Seçili boş kategori, bölüm katlıyken
  // yukarıda görünür kalır; bölüm açıkken yerinde durur (tıklanınca satır imlecin altından kaymaz).
  const catRows = categories.map((c) => ({ c, n: count({ kind: "category", id: c.id }) }));
  const pinned = (id: string) => !emptyOpen && view.kind === "category" && view.id === id;
  const shown = catRows.filter((r) => r.n > 0 || pinned(r.c.id));
  const empty = catRows.filter((r) => r.n === 0 && !pinned(r.c.id));
  const catNode = ({ c }: { c: Category }) => {
    const Icon = ICONS[c.id] ?? Folder;
    return <Fragment key={c.id}>{node({ kind: "category", id: c.id }, <Icon />, categoryName(c))}</Fragment>;
  };
  const node = (v: View, icon: ReactNode, label: string, extra?: ReactNode, drop?: (ids: number[]) => void, onMenu?: (x: number, y: number) => void) => {
    const active = sameView(view, v);
    return (
      <li
        data-queue={drop && v.kind === "queue" ? v.id : undefined}
        className={cn("group flex min-w-0 items-center rounded-md pr-1 text-sm", active ? "bg-accent text-accent-foreground" : "hover:bg-accent/60")}
        onContextMenu={
          onMenu
            ? (e) => {
                e.preventDefault();
                onMenu(e.clientX, e.clientY);
              }
            : undefined
        }
        onDragOver={drop ? (e) => e.dataTransfer.types.includes("application/x-akis-ids") && e.preventDefault() : undefined}
        onDrop={
          drop
            ? (e) => {
                const raw = e.dataTransfer.getData("application/x-akis-ids");
                if (raw) drop(JSON.parse(raw) as number[]);
              }
            : undefined
        }
      >
        <button type="button" data-nav-item className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring" aria-current={active ? "page" : undefined} onClick={() => onView(v)}>
          <span className="shrink-0 text-muted-foreground [&_svg]:size-4" aria-hidden>{icon}</span>
          <span className="min-w-0 flex-1 truncate">{label}</span>
          <span className="text-xs tabular-nums text-muted-foreground">{count(v)}</span>
        </button>
        {extra}
      </li>
    );
  };
  const heading = (text: string, action?: ReactNode) => (
    <div className="mt-4 mb-1 flex items-center px-2">
      <h2 className="text-11 font-semibold tracking-wide text-muted-foreground uppercase">{text}</h2>
      <span className="ml-auto">{action}</span>
    </div>
  );

  const onNavKey = (e: React.KeyboardEvent<HTMLElement>) => {
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    if (!(e.target instanceof HTMLElement) || !e.target.hasAttribute("data-nav-item")) return;
    const navItems = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-nav-item]")];
    const idx = navItems.indexOf(e.target);
    if (idx < 0 || navItems.length === 0) return;
    e.preventDefault();
    const next =
      e.key === "ArrowDown"
        ? (idx + 1) % navItems.length
        : e.key === "ArrowUp"
          ? (idx - 1 + navItems.length) % navItems.length
          : e.key === "Home"
            ? 0
            : navItems.length - 1;
    navItems[next].focus();
  };

  return (
    <nav aria-label={t("Görünümler", "Views")} style={{ width }} onKeyDown={onNavKey} className="flex shrink-0 flex-col overflow-y-auto border-r border-border px-2 py-3">
      <ul className="grid gap-0.5">
        {node({ kind: "all" }, <Layers />, t("Tümü", "All"))}
        {node({ kind: "unfinished" }, <CircleDashed />, t("Bitmemiş", "Unfinished"))}
        {node({ kind: "finished" }, <CheckCircle2 />, t("Bitmiş", "Finished"))}
      </ul>

      {heading(
        t("Kuyruklar", "Queues"),
        <Button variant="ghost" size="icon" className="size-6" onClick={() => onEditQueue(null)} aria-label={t("Yeni kuyruk", "New queue")} title={t("Yeni kuyruk", "New queue")}>
          <Plus />
        </Button>,
      )}
      <ul className="grid gap-0.5">
        {queues.map((q) =>
          node(
            { kind: "queue", id: q.id },
            q.kind === "sync" ? <RefreshCw /> : <ListOrdered />,
            queueName(q),
            <span className="flex items-center">
              <WhenDoneMark q={q} className={cn("mr-0.5", q.schedule.when_done.kind === "shutdown" ? "text-amber-600 dark:text-amber-400" : "text-muted-foreground")} />
              {(q.schedule.on_launch || q.next_start !== null) && (
                <span
                  className="mr-0.5 text-muted-foreground"
                  title={q.next_start !== null ? t(`Zamanlandı: ${whenText(q.next_start)}`, `Scheduled: ${whenText(q.next_start)}`) : t("Akış açılınca başlar", "Starts when Akış opens")}
                  aria-label={q.next_start !== null ? t(`Zamanlandı: ${whenText(q.next_start)}`, `Scheduled: ${whenText(q.next_start)}`) : t("Akış açılınca başlar", "Starts when Akış opens")}
                >
                  <Clock className="size-3.5" aria-hidden />
                </span>
              )}
              <Button
                variant="ghost"
                size="icon"
                className="size-6 opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                onClick={() => onEditQueue(q)}
                aria-label={t(`${queueName(q)} kuyruğunu düzenle`, `Edit queue ${queueName(q)}`)}
                title={t("Düzenle", "Edit")}
              >
                <Pencil />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className={cn("size-6", q.running && "text-primary")}
                onClick={() => (q.running ? onStopQueue(q) : onStartQueue(q))}
                aria-label={q.running ? t(`${queueName(q)} kuyruğunu durdur`, `Pause queue ${queueName(q)}`) : t(`${queueName(q)} kuyruğunu başlat`, `Start queue ${queueName(q)}`)}
                title={
                  q.running
                    ? t(`Durdur (aynı anda ${q.max_active}) · sağ tık: Bitince`, `Pause (${q.max_active} at a time) · right-click: When done`)
                    : t(`Başlat (aynı anda ${q.max_active}) · sağ tık: Bitince`, `Start (${q.max_active} at a time) · right-click: When done`)
                }
              >
                {q.running ? <Square /> : <Play />}
              </Button>
            </span>,
            (ids) => onDropToQueue(q, ids),
            onQueueMenu && ((x, y) => onQueueMenu(q, x, y)),
          ),
        )}
      </ul>

      {heading(
        t("Kategoriler", "Categories"),
        <Button variant="ghost" size="icon" className="size-6" onClick={onEditCategories} aria-label={t("Kategorileri düzenle", "Edit categories")} title={t("Kategorileri düzenle", "Edit categories")}>
          <Tags />
        </Button>,
      )}
      <ul className="grid gap-0.5">{shown.map(catNode)}</ul>
      {empty.length > 0 && (
        <>
          <button
            type="button"
            data-nav-item
            aria-expanded={emptyOpen}
            aria-controls={emptyOpen ? "akis-empty-categories" : undefined}
            onClick={toggleEmpty}
            className="mt-0.5 flex items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm text-muted-foreground outline-none hover:bg-accent/60 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
          >
            <ChevronRight className={cn("size-4 shrink-0 transition-transform duration-150", emptyOpen && "rotate-90")} aria-hidden />
            <span className="min-w-0 flex-1 truncate">
              {shown.length ? t(`Diğer kategoriler (${empty.length})`, `Other categories (${empty.length})`) : t(`Boş kategoriler (${empty.length})`, `Empty categories (${empty.length})`)}
            </span>
          </button>
          <AnimatePresence initial={false}>
            {emptyOpen && (
              <motion.ul
                id="akis-empty-categories"
                className="grid gap-0.5 overflow-hidden"
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.18, ease: [0.2, 0.9, 0.3, 1] }}
              >
                {empty.map(catNode)}
              </motion.ul>
            )}
          </AnimatePresence>
        </>
      )}
    </nav>
  );
}
