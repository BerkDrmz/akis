import { useEffect, useId, useState } from "react";
import { ArrowDown, ArrowUp, Pencil, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { ConnectionFields, draftFrom, draftProxy, type ConnectionDraft } from "@/components/ConnectionFields";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, headersFromText, headersToText, type DuplicatePolicy, type HostProfile, type Preferences, type SiteRule } from "@/lib/engine";

const blankRule = (): SiteRule => ({ site: "", user_agent: null, headers: [], connections: null, proxy: null, trusted_certs: [] });

function describe(r: SiteRule): string {
  const parts: string[] = [];
  if (r.connections) parts.push(`${r.connections} bağlantı`);
  if (r.user_agent) parts.push(`UA ${r.user_agent}`);
  if (r.headers.length) parts.push(`${r.headers.length} başlık`);
  if (r.proxy?.mode === "direct") parts.push("proxy'siz");
  if (r.proxy?.mode === "manual") parts.push(`proxy ${r.proxy.url}`);
  if (r.trusted_certs.length) parts.push(`${r.trusted_certs.length} onaylı sertifika`);
  return parts.join(" · ") || "ayar yok";
}

/** Seçenekler → Bağlantı: genel bağlantı sayısı, site kuralları (C08, C06) ve öğrenilen sunucular. */
export function ConnectionsDialog({ onClose }: { onClose: () => void }) {
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  const [rules, setRules] = useState<SiteRule[]>([]);
  const [hosts, setHosts] = useState<HostProfile[]>([]);
  const [editing, setEditing] = useState<{ index: number; site: string; draft: ConnectionDraft; certs: string[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ids = { conns: useId(), more: useId(), mtime: useId(), site: useId(), dup: useId() };

  useEffect(() => {
    engine.getPreferences().then(setPrefs);
    engine.getRules().then(setRules);
    engine.hosts().then(setHosts).catch(() => setHosts([]));
  }, []);

  async function saveRules(next: SiteRule[]) {
    setError(null);
    try {
      await engine.setRules(next);
      setRules(next);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }

  async function savePrefs(next: Preferences) {
    setError(null);
    try {
      await engine.setPreferences(next);
      setPrefs(await engine.getPreferences());
    } catch (e) {
      setError(String(e));
    }
  }

  function edit(index: number) {
    const r = index < rules.length ? rules[index] : blankRule();
    setEditing({ index, site: r.site, draft: draftFrom(r, headersToText), certs: r.trusted_certs });
  }

  async function commit() {
    if (!editing) return;
    const rule: SiteRule = {
      site: editing.site.trim(),
      user_agent: editing.draft.userAgent.trim() || null,
      headers: headersFromText(editing.draft.headers),
      connections: editing.draft.connections ? Number(editing.draft.connections) : null,
      proxy: draftProxy(editing.draft),
      trusted_certs: editing.certs,
    };
    // Yeni kural en üste: dar kural genişin üstünde olmalı.
    const next = editing.index < rules.length ? rules.map((r, i) => (i === editing.index ? rule : r)) : [rule, ...rules];
    if (await saveRules(next)) setEditing(null);
  }

  const move = (i: number, d: -1 | 1) => {
    const next = [...rules];
    [next[i], next[i + d]] = [next[i + d], next[i]];
    saveRules(next);
  };

  const now = Date.now();
  const max = prefs?.allow_more_connections ? 128 : 32;

  return (
    <Dialog title="Bağlantılar" onClose={onClose} className="max-w-xl">
      {prefs && (
        <section className="mb-5 grid gap-2">
          <div className="flex items-center gap-3">
            <label htmlFor={ids.conns} className="text-sm font-medium">Varsayılan bağlantı sayısı</label>
            <input
              id={ids.conns}
              type="number"
              min={1}
              max={max}
              className={`${field} ml-auto w-20`}
              value={prefs.connections}
              onChange={(e) => setPrefs({ ...prefs, connections: Number(e.target.value) || 1 })}
              onBlur={() => savePrefs(prefs)}
            />
          </div>
          <label htmlFor={ids.more} className="flex items-center gap-2 text-sm">
            <input id={ids.more} type="checkbox" checked={prefs.allow_more_connections} onChange={(e) => savePrefs({ ...prefs, allow_more_connections: e.target.checked })} />
            32'den fazla bağlantıya izin ver (en çok 128)
          </label>
          <label htmlFor={ids.mtime} className="flex items-start gap-2 text-sm">
            <input id={ids.mtime} type="checkbox" className="mt-1" checked={prefs.ignore_mtime} onChange={(e) => savePrefs({ ...prefs, ignore_mtime: e.target.checked })} />
            <span>
              Sürdürürken yalnızca değişiklik tarihi farklıysa dosyayı aynı say
              <span className="block text-xs text-muted-foreground">Boyut ve ETag yine denetlenir. Sunucu dosyaya dokunup içeriği değiştirmediğinde işe yarar.</span>
            </span>
          </label>
          <div className="flex items-center gap-3">
            <label htmlFor={ids.dup} className="text-sm">Aynı bağlantı yeniden eklenince</label>
            <select
              id={ids.dup}
              className={`${field} ml-auto w-48`}
              value={prefs.duplicates}
              onChange={(e) => savePrefs({ ...prefs, duplicates: e.target.value as DuplicatePolicy })}
            >
              <option value="ask">Sor</option>
              <option value="reuse">Var olanı aç / sürdür</option>
              <option value="number">Yeni kopya (numaralı ad)</option>
              <option value="replace">Eskisinin yerine indir</option>
            </select>
          </div>
        </section>
      )}

      <section className="mb-5">
        <div className="mb-2 flex items-center">
          <h3 className="text-sm font-semibold">Site kuralları</h3>
          <Button size="sm" variant="secondary" className="ml-auto" onClick={() => edit(rules.length)}><Plus aria-hidden /> Yeni kural</Button>
        </div>
        <p className="mb-2 text-xs text-muted-foreground">
          Her ayar, siteyi tutan ilk kuraldan gelir; dar kuralı (dl.ornek.com) genişin (*.ornek.com) üstüne koyun. İndirmenin kendi ayarları kurallardan önce gelir.
        </p>
        {rules.length === 0 ? (
          <p className="rounded-md border border-dashed border-border px-3 py-4 text-center text-sm text-muted-foreground">Kural yok.</p>
        ) : (
          <ul className="divide-y divide-border rounded-md border border-border">
            {rules.map((r, i) => (
              <li key={`${r.site}-${i}`} className="flex items-center gap-2 px-3 py-2">
                <div className="min-w-0 flex-1">
                  <p className="truncate font-mono text-sm">{r.site}</p>
                  <p className="flex items-center gap-1 truncate text-xs text-muted-foreground">
                    {r.trusted_certs.length > 0 && <ShieldCheck className="size-3 shrink-0" aria-hidden />}
                    {describe(r)}
                  </p>
                </div>
                <Button variant="ghost" size="icon" disabled={i === 0} onClick={() => move(i, -1)} aria-label="Yukarı taşı"><ArrowUp /></Button>
                <Button variant="ghost" size="icon" disabled={i === rules.length - 1} onClick={() => move(i, 1)} aria-label="Aşağı taşı"><ArrowDown /></Button>
                <Button variant="ghost" size="icon" onClick={() => edit(i)} aria-label={`${r.site} kuralını düzenle`}><Pencil /></Button>
                <Button variant="ghost" size="icon" onClick={() => saveRules(rules.filter((_, j) => j !== i))} aria-label={`${r.site} kuralını sil`}><Trash2 /></Button>
              </li>
            ))}
          </ul>
        )}

        {editing && (
          <form
            className="mt-3 grid gap-3 rounded-md border border-border p-3"
            onSubmit={(e) => {
              e.preventDefault();
              commit();
            }}
          >
            <div>
              <label htmlFor={ids.site} className="mb-1 block text-xs font-medium">Site</label>
              <input id={ids.site} className={field} autoFocus value={editing.site} spellCheck={false} placeholder="ornek.com, *.ornek.com, files*.ornek.net" onChange={(e) => setEditing({ ...editing, site: e.target.value })} />
            </div>
            <ConnectionFields draft={editing.draft} inheritLabel="Genel ayar" onChange={(draft) => setEditing({ ...editing, draft })} />
            {editing.certs.length > 0 && (
              <div>
                <p className="mb-1 text-xs font-medium">Onaylı sertifikalar (yalnızca bu parmak izleri ek olarak kabul edilir)</p>
                <ul className="grid gap-1">
                  {editing.certs.map((c) => (
                    <li key={c} className="flex items-center gap-2">
                      <code className="min-w-0 flex-1 truncate text-xs" title={c}>{c}</code>
                      <Button type="button" size="sm" variant="ghost" onClick={() => setEditing({ ...editing, certs: editing.certs.filter((x) => x !== c) })}>Kaldır</Button>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            <div className="flex gap-2">
              <Button type="button" variant="ghost" className="ml-auto" onClick={() => setEditing(null)}>Vazgeç</Button>
              <Button type="submit" disabled={!editing.site.trim()}>Kaydet</Button>
            </div>
          </form>
        )}
      </section>

      <section>
        <h3 className="mb-2 text-sm font-semibold">Öğrenilen sunucular</h3>
        {hosts.length === 0 ? (
          <p className="text-xs text-muted-foreground">Henüz yok. Bir sunucu fazla bağlantıyı reddedince Akış sınırını buraya yazar ve sonraki indirmelerde uyar.</p>
        ) : (
          <ul className="divide-y divide-border rounded-md border border-border">
            {hosts.map((h) => {
              const rest = h.backoff_until && h.backoff_until > now ? Math.ceil((h.backoff_until - now) / 1000) : 0;
              const parts = [
                h.max_connections ? `en çok ${h.max_connections} bağlantı (otomatik)` : null,
                h.protocol,
                h.ttfb_ms !== null ? `ilk yanıt ${h.ttfb_ms} ms` : null,
                h.ranges === false ? "parça göndermiyor" : null,
                h.cdn ? `${h.cdn} CDN` : null,
                rest ? `${rest} sn dinleniyor` : null,
              ].filter(Boolean);
              return (
                <li key={h.host} className="flex items-center gap-2 px-3 py-2">
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-mono text-sm">{h.host}</p>
                    <p className="truncate text-xs text-muted-foreground">{parts.join(" · ")}</p>
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={async () => {
                      await engine.forgetHost(h.host);
                      setHosts((l) => l.filter((x) => x.host !== h.host));
                    }}
                  >
                    Unut
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <div aria-live="polite" className="mt-3 min-h-5 text-sm">
        {error && <span role="alert" className="text-destructive">{error}</span>}
      </div>
    </Dialog>
  );
}
