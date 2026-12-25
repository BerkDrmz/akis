import { useEffect, useId, useState } from "react";
import { ArrowDown, ArrowUp, Pencil, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { ConnectionFields, draftFrom, draftProxy, type ConnectionDraft } from "@/components/ConnectionFields";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, headersFromText, headersToText, type DuplicatePolicy, type HostProfile, type Preferences, type SiteRule } from "@/lib/engine";
import { t } from "@/lib/i18n";

const blankRule = (): SiteRule => ({ site: "", user_agent: null, headers: [], connections: null, proxy: null, trusted_certs: [], allow_http: false });

function describe(r: SiteRule): string {
  const parts: string[] = [];
  if (r.connections) parts.push(t(`${r.connections} bağlantı`, `${r.connections} connections`));
  if (r.user_agent) parts.push(`UA ${r.user_agent}`);
  if (r.headers.length) parts.push(t(`${r.headers.length} başlık`, `${r.headers.length} headers`));
  if (r.proxy?.mode === "direct") parts.push(t("proxy'siz", "no proxy"));
  if (r.proxy?.mode === "manual") parts.push(`proxy ${r.proxy.url}`);
  if (r.trusted_certs.length) parts.push(t(`${r.trusted_certs.length} onaylı sertifika`, `${r.trusted_certs.length} trusted certificates`));
  if (r.allow_http) parts.push(t("şifresiz HTTP'ye izin", "unencrypted HTTP allowed"));
  return parts.join(" · ") || t("ayar yok", "no settings");
}

/** Seçenekler → Bağlantı: genel bağlantı sayısı, site kuralları (C08, C06) ve öğrenilen sunucular. */
export function ConnectionsDialog({ onClose }: { onClose: () => void }) {
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  const [rules, setRules] = useState<SiteRule[]>([]);
  const [hosts, setHosts] = useState<HostProfile[]>([]);
  const [editing, setEditing] = useState<{ index: number; site: string; draft: ConnectionDraft; certs: string[]; allowHttp: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ids = { conns: useId(), auto: useId(), more: useId(), mtime: useId(), http: useId(), site: useId(), dup: useId(), siteHttp: useId() };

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
    setEditing({ index, site: r.site, draft: draftFrom(r, headersToText), certs: r.trusted_certs, allowHttp: r.allow_http ?? false });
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
      allow_http: editing.allowHttp,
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
    <Dialog title={t("Bağlantılar", "Connections")} onClose={onClose} className="max-w-xl">
      {prefs && (
        <section className="mb-5 grid gap-2">
          <div className="flex items-center gap-3">
            <label htmlFor={ids.conns} className="text-sm font-medium">{t("Varsayılan bağlantı sayısı", "Default number of connections")}</label>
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
          <label htmlFor={ids.auto} className="flex items-start gap-2 text-sm">
            <input id={ids.auto} type="checkbox" className="mt-1" checked={prefs.auto_connections} onChange={(e) => savePrefs({ ...prefs, auto_connections: e.target.checked })} />
            <span>
              {t("Bağlantı sayısını kendiliğinden ayarla", "Adjust the number of connections automatically")}
              <span className="block text-xs text-muted-foreground">
                {prefs.auto_connections && prefs.connections < 8
                  ? t("Varsayılan sayı 8'den küçük olduğu için artırılmaz.", "The default is below 8, so it won't be raised.")
                  : t("İndirme sürerken bağlantı eklemek hızı artırıyorsa 16'ya kadar çıkar, artırmıyorsa geri döner. Her site için iyi sayıyı hatırlar.", "While downloading, goes up to 16 if more connections make it faster, and back down if they don't. Remembers what works for each site.")}
              </span>
            </span>
          </label>
          <label htmlFor={ids.more} className="flex items-center gap-2 text-sm">
            <input id={ids.more} type="checkbox" checked={prefs.allow_more_connections} onChange={(e) => savePrefs({ ...prefs, allow_more_connections: e.target.checked })} />
            {t("32'den fazla bağlantıya izin ver (en çok 128)", "Allow more than 32 connections (up to 128)")}
          </label>
          <label htmlFor={ids.mtime} className="flex items-start gap-2 text-sm">
            <input id={ids.mtime} type="checkbox" className="mt-1" checked={prefs.ignore_mtime} onChange={(e) => savePrefs({ ...prefs, ignore_mtime: e.target.checked })} />
            <span>
              {t("Sürdürürken yalnızca değişiklik tarihi farklıysa dosyayı aynı say", "When resuming, treat the file as the same if only the modified date differs")}
              <span className="block text-xs text-muted-foreground">{t("Boyut ve ETag yine denetlenir. Sunucu dosyaya dokunup içeriği değiştirmediğinde işe yarar.", "Size and ETag are still checked. Useful when the server touches the file without changing its content.")}</span>
            </span>
          </label>
          <label htmlFor={ids.http} className="flex items-start gap-2 text-sm">
            <input id={ids.http} type="checkbox" className="mt-1" checked={prefs.allow_insecure_http} onChange={(e) => savePrefs({ ...prefs, allow_insecure_http: e.target.checked })} />
            <span>
              {t("Şifresiz HTTP ve FTP bağlantılarına izin ver", "Allow unencrypted HTTP and FTP links")}
              <span className={prefs.allow_insecure_http ? "block text-xs text-amber-600 dark:text-amber-400" : "block text-xs text-muted-foreground"}>
                {t(
                  "Kapalıyken Akış yalnızca şifreli bağlantıyla indirir. Açıkken aynı ağdaki biri ya da aradaki bir sağlayıcı neyi indirdiğini görebilir ve dosyayı değiştirebilir; yalnızca güvendiğin siteler için aç.",
                  "When off, Akış only downloads over encrypted connections. When on, someone on the same network or along the way can see what you download and alter the file; turn it on only for sites you trust.",
                )}
              </span>
            </span>
          </label>
          <div className="flex items-center gap-3">
            <label htmlFor={ids.dup} className="text-sm">{t("Aynı bağlantı yeniden eklenince", "When the same link is added again")}</label>
            <select
              id={ids.dup}
              className={`${field} ml-auto w-48`}
              value={prefs.duplicates}
              onChange={(e) => savePrefs({ ...prefs, duplicates: e.target.value as DuplicatePolicy })}
            >
              <option value="ask">{t("Sor", "Ask")}</option>
              <option value="reuse">{t("Var olanı aç / sürdür", "Open / resume the existing one")}</option>
              <option value="number">{t("Yeni kopya (numaralı ad)", "New copy (numbered name)")}</option>
              <option value="replace">{t("Eskisinin yerine indir", "Download and replace the old one")}</option>
            </select>
          </div>
        </section>
      )}

      <section className="mb-5">
        <div className="mb-2 flex items-center">
          <h3 className="text-sm font-semibold">{t("Site kuralları", "Site rules")}</h3>
          <Button size="sm" variant="secondary" className="ml-auto" onClick={() => edit(rules.length)}><Plus aria-hidden /> {t("Yeni kural", "New rule")}</Button>
        </div>
        <p className="mb-2 text-xs text-muted-foreground">
          {t("Her ayar, siteyi tutan ilk kuraldan gelir; dar kuralı (dl.ornek.com) genişin (*.ornek.com) üstüne koyun. İndirmenin kendi ayarları kurallardan önce gelir.", "Each setting comes from the first rule that matches the site; put the narrow rule (dl.example.com) above the broad one (*.example.com). A download's own settings take precedence over rules.")}
        </p>
        {rules.length === 0 ? (
          <div className="grid justify-items-center gap-1 rounded-md border border-dashed border-border px-4 py-5 text-center text-muted-foreground">
            <p className="text-sm font-medium text-foreground/80">{t("Site kuralı yok", "No site rules yet")}</p>
            <p className="max-w-sm text-xs">{t("Belirli alan adları için bağlantı sayısı, proxy, User-Agent veya özel istek başlıkları tanımlayabilirsiniz.", "Define custom connection limits, proxy, User-Agent, or headers for specific hostnames.")}</p>
          </div>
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
                <Button variant="ghost" size="icon" disabled={i === 0} onClick={() => move(i, -1)} aria-label={t("Yukarı taşı", "Move up")}><ArrowUp /></Button>
                <Button variant="ghost" size="icon" disabled={i === rules.length - 1} onClick={() => move(i, 1)} aria-label={t("Aşağı taşı", "Move down")}><ArrowDown /></Button>
                <Button variant="ghost" size="icon" onClick={() => edit(i)} aria-label={t(`${r.site} kuralını düzenle`, `Edit rule for ${r.site}`)}><Pencil /></Button>
                <Button variant="ghost" size="icon" onClick={() => saveRules(rules.filter((_, j) => j !== i))} aria-label={t(`${r.site} kuralını sil`, `Delete rule for ${r.site}`)}><Trash2 /></Button>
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
              <input id={ids.site} className={field} autoFocus value={editing.site} spellCheck={false} placeholder={t("ornek.com, *.ornek.com, files*.ornek.net", "example.com, *.example.com, files*.example.net")} onChange={(e) => setEditing({ ...editing, site: e.target.value })} />
            </div>
            <ConnectionFields draft={editing.draft} inheritLabel={t("Genel ayar", "General setting")} onChange={(draft) => setEditing({ ...editing, draft })} />
            <label htmlFor={ids.siteHttp} className="flex items-start gap-2 text-sm">
              <input id={ids.siteHttp} type="checkbox" className="mt-1" checked={editing.allowHttp} onChange={(e) => setEditing({ ...editing, allowHttp: e.target.checked })} />
              <span>
                {t("Bu sitede şifresiz HTTP'ye izin ver", "Allow unencrypted HTTP for this site")}
                <span className="block text-xs text-muted-foreground">
                  {t("Genel ayar kapalı kalır; yalnızca bu sitenin http:// bağlantıları kullanılır.", "The general setting stays off; only this site's http:// links are used.")}
                </span>
              </span>
            </label>
            {editing.certs.length > 0 && (
              <div>
                <p className="mb-1 text-xs font-medium">{t("Onaylı sertifikalar (yalnızca bu parmak izleri ek olarak kabul edilir)", "Trusted certificates (only these fingerprints are additionally accepted)")}</p>
                <ul className="grid gap-1">
                  {editing.certs.map((c) => (
                    <li key={c} className="flex items-center gap-2">
                      <code className="min-w-0 flex-1 truncate text-xs" title={c}>{c}</code>
                      <Button type="button" size="sm" variant="ghost" onClick={() => setEditing({ ...editing, certs: editing.certs.filter((x) => x !== c) })}>{t("Kaldır", "Remove")}</Button>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            <div className="flex gap-2">
              <Button type="button" variant="ghost" className="ml-auto" onClick={() => setEditing(null)}>{t("Vazgeç", "Cancel")}</Button>
              <Button type="submit" disabled={!editing.site.trim()}>{t("Kaydet", "Save")}</Button>
            </div>
          </form>
        )}
      </section>

      <section>
        <h3 className="mb-2 text-sm font-semibold">{t("Öğrenilen sunucular", "Learned servers")}</h3>
        {hosts.length === 0 ? (
          <p className="text-xs text-muted-foreground">{t("Henüz yok. Bir sunucu fazla bağlantıyı reddedince Akış sınırını buraya yazar ve sonraki indirmelerde uyar.", "None yet. When a server refuses too many connections, Akış records the limit here and respects it in later downloads.")}</p>
        ) : (
          <ul className="divide-y divide-border rounded-md border border-border">
            {hosts.map((h) => {
              const rest = h.backoff_until && h.backoff_until > now ? Math.ceil((h.backoff_until - now) / 1000) : 0;
              const parts = [
                h.max_connections ? t(`en çok ${h.max_connections} bağlantı (otomatik)`, `up to ${h.max_connections} connections (automatic)`) : null,
                h.protocol,
                h.ttfb_ms !== null ? t(`ilk yanıt ${h.ttfb_ms} ms`, `first response ${h.ttfb_ms} ms`) : null,
                h.ranges === false ? t("parça göndermiyor", "no range support") : null,
                h.cdn ? `${h.cdn} CDN` : null,
                rest ? t(`${rest} sn dinleniyor`, `resting for ${rest} s`) : null,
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
                    {t("Unut", "Forget")}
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
