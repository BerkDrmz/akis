import { useId, useState } from "react";
import { motion } from "motion/react";
import { Copy, FileCheck2, Replace, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type DuplicatePolicy, type Queue, type Record } from "@/lib/engine";
import { displayName } from "@/lib/view";

/** Yeni kuyruk veya var olanın adı ve aynı anda indirme sayısı (E01, E06). */
export function QueueDialog({ queue, onClose }: { queue: Queue | null; onClose: () => void }) {
  const [name, setName] = useState(queue?.name ?? "");
  const [max, setMax] = useState(String(queue?.max_active ?? 3));
  const [error, setError] = useState<string | null>(null);
  const ids = { name: useId(), max: useId() };

  async function save(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    const n = Math.min(32, Math.max(1, Number(max) || 1));
    try {
      if (queue) await engine.updateQueue(queue.id, name, n);
      else await engine.createQueue(name, n);
      onClose();
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function remove() {
    if (!queue) return;
    try {
      await engine.deleteQueue(queue.id);
      onClose();
    } catch (err) {
      setError(errorText(err));
    }
  }

  return (
    <Dialog title={queue ? "Kuyruğu düzenle" : "Yeni kuyruk"} onClose={onClose} className="max-w-sm">
      <form onSubmit={save} className="grid gap-3">
        <div>
          <label htmlFor={ids.name} className="mb-1 block text-xs font-medium">Ad</label>
          <input id={ids.name} className={field} autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="Gece indirmeleri" />
        </div>
        <div>
          <label htmlFor={ids.max} className="mb-1 block text-xs font-medium">Aynı anda en çok</label>
          <input id={ids.max} className={`${field} w-24`} type="number" min={1} max={32} value={max} onChange={(e) => setMax(e.target.value)} />
          <p className="mt-1 text-xs text-muted-foreground">Kuyruk başlatılınca indirmeler sırayla, en çok bu kadarı aynı anda iner.</p>
        </div>
        {queue?.kind === "sync" && <p className="text-xs text-muted-foreground">Senkronizasyon kuyruğunda bitmiş indirmeler de listede kalır.</p>}
        <div aria-live="polite" className="min-h-5 text-sm">{error && <span role="alert" className="text-destructive">{error}</span>}</div>
        <div className="flex gap-2">
          {queue?.kind === "user" && (
            <Button type="button" variant="ghost" className="text-destructive" onClick={remove} title="İçindeki indirmeler ana kuyruğa geçer">Sil</Button>
          )}
          <Button type="button" variant="ghost" className="ml-auto" onClick={onClose}>Vazgeç</Button>
          <Button type="submit" disabled={!name.trim()}>Kaydet</Button>
        </div>
      </form>
    </Dialog>
  );
}

const CHOICES: { policy: Exclude<DuplicatePolicy, "ask">; icon: React.ReactNode; title: (done: boolean) => string; text: (done: boolean) => string }[] = [
  {
    policy: "reuse",
    icon: <FileCheck2 aria-hidden />,
    title: (done) => (done ? "Var olanı aç" : "Yarım kalanı sürdür"),
    text: (done) => (done ? "Yeniden indirmez; bitmiş dosyayı açar." : "Yeni kayıt açmaz; var olan indirme kaldığı yerden sürer."),
  },
  { policy: "number", icon: <Copy aria-hidden />, title: () => "Yeni kopya indir", text: () => "Dosya numaralı adla kaydedilir, ör. dosya (1).zip." },
  {
    policy: "replace",
    icon: <Replace aria-hidden />,
    title: () => "Eskisinin yerine indir",
    text: (done) => (done ? "Eski dosya çöpe gider (oradan geri alınabilir), aynı adla yeniden iner." : "Yarım kalan silinir, baştan iner."),
  },
];

/** Aynı bağlantı yeniden eklenince (A13). */
export function DuplicateDialog({ existing, onChoose, onClose }: { existing: Record; onChoose: (p: DuplicatePolicy, remember: boolean) => void; onClose: () => void }) {
  const [remember, setRemember] = useState(false);
  const done = existing.status === "done";
  const rememberId = useId();
  return (
    <Dialog title="Bu bağlantı listede zaten var" onClose={onClose} className="max-w-md">
      <p className="mb-3 truncate text-sm text-muted-foreground" title={existing.url}>{displayName(existing)}</p>
      <div className="grid gap-2">
        {CHOICES.map((c, i) => (
          <button
            key={c.policy}
            type="button"
            autoFocus={i === 0}
            onClick={() => onChoose(c.policy, remember)}
            className="flex items-start gap-3 rounded-lg border border-border px-3 py-2.5 text-left hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0"
          >
            {c.icon}
            <span>
              <span className="block text-sm font-medium">{c.title(done)}</span>
              <span className="block text-xs text-muted-foreground">{c.text(done)}</span>
            </span>
          </button>
        ))}
      </div>
      <label htmlFor={rememberId} className="mt-3 flex items-center gap-2 text-xs">
        <input id={rememberId} type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        Bir daha sorma, hep böyle yap (Bağlantılar penceresinden değişir)
      </label>
    </Dialog>
  );
}

/** Silmeden sonra kısa süre görünen "Geri al" (yeni özellik 4). */
export function UndoToast({ text, onUndo, onClose }: { text: string; onUndo: () => void; onClose: () => void }) {
  return (
    <motion.div
      role="status"
      initial={{ y: 16, opacity: 0 }}
      animate={{ y: 0, opacity: 1 }}
      exit={{ y: 16, opacity: 0 }}
      transition={{ duration: 0.18 }}
      className="fixed bottom-10 left-1/2 z-40 flex -translate-x-1/2 items-center gap-3 rounded-lg border border-border bg-background px-4 py-2 text-sm shadow-xl"
    >
      <span>{text}</span>
      <Button size="sm" variant="secondary" onClick={onUndo}><Undo2 aria-hidden /> Geri al</Button>
      <Button size="sm" variant="ghost" onClick={onClose} aria-label="Kapat">✕</Button>
    </motion.div>
  );
}
