import { useId, useState } from "react";
import { KeyRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type Record } from "@/lib/engine";
import { hostOf } from "@/lib/view";

/** Giriş isteyen site için kullanıcı adı ve parola; kaydedilince indirme yeniden dener. */
export function SignInDialog({ record, onClose }: { record: Record; onClose: () => void }) {
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ids = { user: useId(), pass: useId() };
  const host = hostOf(record.url);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await engine.saveLogin(record.url, user.trim(), password);
      setPassword("");
      await engine.resume(record.id);
      onClose();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog title="Site girişi" onClose={onClose} className="max-w-md">
      <form onSubmit={submit} className="grid gap-3">
        <div className="flex items-start gap-3">
          <span className="grid size-8 shrink-0 place-items-center rounded-xl bg-secondary text-secondary-foreground"><KeyRound className="size-4" aria-hidden /></span>
          <p className="text-sm">
            <span className="font-medium">{host}</span> giriş istiyor.
            <span className="block text-xs text-muted-foreground">Parola sistemin anahtar deposunda saklanır ve yalnızca bu siteye, şifreli bağlantıyla gönderilir.</span>
          </p>
        </div>
        <label htmlFor={ids.user} className="grid gap-1 text-xs font-medium">
          Kullanıcı
          <input id={ids.user} className={field} autoFocus autoComplete="username" value={user} onChange={(e) => setUser(e.target.value)} />
        </label>
        <label htmlFor={ids.pass} className="grid gap-1 text-xs font-medium">
          Parola
          <input id={ids.pass} className={field} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>Vazgeç</Button>
          <Button type="submit" disabled={!user.trim() || !password || busy}>{busy ? "Kaydediliyor…" : "Kaydet ve yeniden dene"}</Button>
        </div>
      </form>
    </Dialog>
  );
}
