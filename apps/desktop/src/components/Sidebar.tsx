import type { ReactNode } from "react";
import { CheckCircle2, CircleDashed, Clock, Folder, Layers, ListOrdered, Pencil, Play, Plus, RefreshCw, Square, Tags } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { Category, Queue } from "@/lib/engine";
import { inView, sameView, type Item, type View } from "@/lib/view";
import { cn } from "@/lib/utils";
import { whenText } from "@/components/QueueDialog";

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
  /** Satırlar kenar çubuğundaki bir kuyruğa bırakılınca (sürükle-bırak ile kuyruğa taşıma). */
  onDropToQueue: (q: Queue, ids: number[]) => void;
};

/** Kategori ağacı (B04): Tümü / Bitmemiş / Bitmiş, kuyruklar ve kategoriler; her düğümde sayı. */
export function Sidebar({ width, items, queues, categories, view, onView, onStartQueue, onStopQueue, onEditQueue, onEditCategories, onDropToQueue }: Props) {
  const count = (v: View) => items.reduce((n, it) => n + (inView(it, v, queues) ? 1 : 0), 0);
  const node = (v: View, icon: ReactNode, label: string, extra?: ReactNode, drop?: (ids: number[]) => void) => {
    const active = sameView(view, v);
    return (
      <li
        data-queue={drop && v.kind === "queue" ? v.id : undefined}
        className={cn("group flex min-w-0 items-center rounded-md pr-1 text-sm", active ? "bg-accent text-accent-foreground" : "hover:bg-accent/60")}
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
        <button type="button" className="flex min-w-0 flex-1 items-center gap-2 px-2 py-1.5 text-left" aria-current={active ? "page" : undefined} onClick={() => onView(v)}>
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
      <h2 className="text-[11px] font-semibold tracking-wide text-muted-foreground uppercase">{text}</h2>
      <span className="ml-auto">{action}</span>
    </div>
  );

  return (
    <nav aria-label="Görünümler" style={{ width }} className="flex shrink-0 flex-col overflow-y-auto border-r border-border px-2 py-3">
      <ul className="grid gap-0.5">
        {node({ kind: "all" }, <Layers />, "Tümü")}
        {node({ kind: "unfinished" }, <CircleDashed />, "Bitmemiş")}
        {node({ kind: "finished" }, <CheckCircle2 />, "Bitmiş")}
      </ul>

      {heading(
        "Kuyruklar",
        <Button variant="ghost" size="icon" className="size-6" onClick={() => onEditQueue(null)} aria-label="Yeni kuyruk" title="Yeni kuyruk">
          <Plus />
        </Button>,
      )}
      <ul className="grid gap-0.5">
        {queues.map((q) =>
          node(
            { kind: "queue", id: q.id },
            q.kind === "sync" ? <RefreshCw /> : <ListOrdered />,
            q.name,
            <span className="flex items-center">
              {(q.schedule.on_launch || q.next_start !== null) && (
                <span
                  className="mr-0.5 text-muted-foreground"
                  title={q.next_start !== null ? `Zamanlandı: ${whenText(q.next_start)}` : "Akış açılınca başlar"}
                  aria-label={q.next_start !== null ? `Zamanlandı: ${whenText(q.next_start)}` : "Akış açılınca başlar"}
                >
                  <Clock className="size-3.5" aria-hidden />
                </span>
              )}
              <Button
                variant="ghost"
                size="icon"
                className="size-6 opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                onClick={() => onEditQueue(q)}
                aria-label={`${q.name} kuyruğunu düzenle`}
                title="Düzenle"
              >
                <Pencil />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className={cn("size-6", q.running && "text-primary")}
                onClick={() => (q.running ? onStopQueue(q) : onStartQueue(q))}
                aria-label={q.running ? `${q.name} kuyruğunu durdur` : `${q.name} kuyruğunu başlat`}
                title={q.running ? `Durdur (aynı anda ${q.max_active})` : `Başlat (aynı anda ${q.max_active})`}
              >
                {q.running ? <Square /> : <Play />}
              </Button>
            </span>,
            (ids) => onDropToQueue(q, ids),
          ),
        )}
      </ul>

      {heading(
        "Kategoriler",
        <Button variant="ghost" size="icon" className="size-6" onClick={onEditCategories} aria-label="Kategorileri düzenle" title="Kategorileri düzenle">
          <Tags />
        </Button>,
      )}
      <ul className="grid gap-0.5">
        {categories.map((c) => node({ kind: "category", id: c.id }, <Folder />, c.name))}
      </ul>
    </nav>
  );
}
