import { useCallback, useEffect, useState } from "react";
import { Bell, FlaskConical, History, Plus, ShieldCheck, Trash2, Workflow } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import {
  engine,
  errorText,
  type NotifyChannelKind,
  type PipelineAction,
  type PipelineRule,
  type PipelineRunReport,
  type PipelineStateSnapshot,
} from "@/lib/engine";
import { pluginsApi, type InstalledPlugin } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Tab = "rules" | "channels" | "antivirus" | "logs";

/**
 * Bildirime dayalı kural motoru, "tamamlanınca" işlem hattı, bildirim kanalları ve antivirüs (§6, §13 #11–#13).
 */
export function PipelineDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<Tab>("rules");
  const [st, setSt] = useState<PipelineStateSnapshot | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Yeni kural formu
  const [ruleName, setRuleName] = useState("");
  const [condHost, setCondHost] = useState("");
  const [condExt, setCondExt] = useState("");
  const [condRegex, setCondRegex] = useState("");
  const [actVerify, setActVerify] = useState(true);
  const [actAv, setActAv] = useState(false);
  const [actExtract, setActExtract] = useState(false);
  const [actMoveDir, setActMoveDir] = useState("");
  const [actNotifyId, setActNotifyId] = useState("");
  const [actPluginId, setActPluginId] = useState("");
  // Açık işlem hattı eklentileri (#29); yoksa seçim gösterilmez.
  const [stepPlugins, setStepPlugins] = useState<InstalledPlugin[]>([]);

  // Deneme kipi (dry-run)
  const [dryUrl, setDryUrl] = useState("https://huggingface.co/org/model/resolve/main/weights.safetensors");
  const [dryResults, setDryResults] = useState<PipelineRunReport[] | null>(null);

  // Yeni bildirim kanalı formu
  const [chName, setChName] = useState("");
  const [chKind, setChKind] = useState<NotifyChannelKind>("ntfy");
  const [chEndpoint, setChEndpoint] = useState("");
  const [chTarget, setChTarget] = useState("");
  const [chSecret, setChSecret] = useState("");
  const [chSender, setChSender] = useState("");

  const load = useCallback(async () => {
    try {
      setSt(await engine.pipelineState());
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void load();
    pluginsApi.snapshot().then(
      (s) => setStepPlugins(s.installed.filter((p) => p.enabled && p.manifest.kind === "pipeline_step")),
      () => setStepPlugins([]),
    );
  }, [load]);

  if (!st) return null;

  const addRule = async () => {
    const actions: PipelineAction[] = [];
    if (actVerify) actions.push({ kind: "verify_checksum" });
    if (actAv) actions.push({ kind: "scan_antivirus" });
    if (actExtract) actions.push({ kind: "extract_archive", trash_after: false });
    if (actMoveDir.trim()) {
      actions.push({ kind: "rename_move", dest_dir: actMoveDir.trim(), name_template: null });
    }
    if (actPluginId) actions.push({ kind: "plugin", id: actPluginId });
    if (actNotifyId) {
      actions.push({ kind: "notify", channel_id: actNotifyId, message_template: null });
    }
    if (actions.length === 0) {
      setError(t("En az bir eylem seçin.", "Select at least one action."));
      return;
    }
    const nextRule: PipelineRule = {
      id: `rule-${Date.now()}`,
      name: ruleName.trim() || t("İşlem hattı kuralı", "Pipeline rule"),
      enabled: true,
      condition: {
        host: condHost.trim() || null,
        extensions: condExt
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean),
        min_bytes: null,
        max_bytes: null,
        category: null,
        source_contains: null,
        url_regex: condRegex.trim() || null,
        start_hour: null,
        end_hour: null,
      },
      actions,
    };
    try {
      setSt(await engine.pipelineSaveRules([...st.rules, nextRule]));
      setRuleName("");
      setCondHost("");
      setCondExt("");
      setCondRegex("");
      setActMoveDir("");
      setActPluginId("");
      setError(null);
      setNotice(t("Kural kaydedildi.", "Rule saved."));
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <Dialog
      title={t("Kural Motoru, Bildirimler ve Antivirüs", "Rule Pipeline, Notifications & Antivirus")}
      onClose={onClose}
      className="max-w-3xl"
    >
      <div className="grid gap-3 text-xs">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
          {(
            [
              ["rules", t("Kurallar ve Deneme", "Rules & Dry Run"), Workflow],
              ["channels", t("Bildirim Kanalları", "Notify Channels"), Bell],
              ["antivirus", t("Antivirüs", "Antivirus"), ShieldCheck],
              ["logs", t(`Günlük (${st.logs.length})`, `Log (${st.logs.length})`), History],
            ] as const
          ).map(([id, label, Icon]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              onClick={() => setTab(id)}
              className={cn(
                "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
                tab === id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Icon className="mr-1.5 inline h-3.5 w-3.5" />
              {label}
            </button>
          ))}
        </div>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">{error}</p>}
        {notice && (
          <p className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-emerald-700 dark:text-emerald-300">
            {notice}
          </p>
        )}

        {tab === "rules" && (
          <div className="grid gap-3">
            <div className="grid gap-2 rounded-lg border border-border p-3">
              <span className="font-medium">{t("Yeni tamamlanınca kuralı", "New post-download rule")}</span>
              <div className="grid grid-cols-2 gap-2">
                <input value={ruleName} onChange={(e) => setRuleName(e.target.value)} placeholder={t("Kural adı (ör. HF modelleri)", "Rule name")} className={field} />
                <input value={condHost} onChange={(e) => setCondHost(e.target.value)} placeholder={t("Alan adı (ör. huggingface.co)", "Host (e.g. huggingface.co)")} className={field} />
                <input value={condExt} onChange={(e) => setCondExt(e.target.value)} placeholder={t("Uzantılar (safetensors, gguf)", "Extensions (safetensors, gguf)")} className={field} />
                <input value={condRegex} onChange={(e) => setCondRegex(e.target.value)} placeholder={t("URL regex (isteğe bağlı)", "URL regex (optional)")} className={field} />
              </div>
              <div className="flex flex-wrap gap-3 pt-1">
                <label className="flex items-center gap-1.5">
                  <input type="checkbox" checked={actVerify} onChange={(e) => setActVerify(e.target.checked)} />
                  {t("SHA-256 doğrula", "Verify SHA-256")}
                </label>
                <label className="flex items-center gap-1.5">
                  <input type="checkbox" checked={actAv} onChange={(e) => setActAv(e.target.checked)} />
                  {t("Antivirüs tara", "Antivirus scan")}
                </label>
                <label className="flex items-center gap-1.5">
                  <input type="checkbox" checked={actExtract} onChange={(e) => setActExtract(e.target.checked)} />
                  {t("Arşivi çıkar", "Extract archive")}
                </label>
              </div>
              <div className="grid grid-cols-2 gap-2">
                <input
                  value={actMoveDir}
                  onChange={(e) => setActMoveDir(e.target.value)}
                  placeholder={t("Taşıma şablonu (ör. ~/Models/{repo})", "Move template (e.g. ~/Models/{repo})")}
                  className={field}
                />
                <select value={actNotifyId} onChange={(e) => setActNotifyId(e.target.value)} className={field}>
                  <option value="">{t("Bildirim kanalı yok", "No notification channel")}</option>
                  {st.channels.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name} ({c.kind})
                    </option>
                  ))}
                </select>
                {stepPlugins.length > 0 && (
                  <select
                    value={actPluginId}
                    onChange={(e) => setActPluginId(e.target.value)}
                    className={cn(field, "col-span-2")}
                    aria-label={t("Eklenti eylemi", "Plugin action")}
                  >
                    <option value="">{t("Eklenti eylemi yok", "No plugin action")}</option>
                    {stepPlugins.map((p) => (
                      <option key={p.manifest.id} value={p.manifest.id}>
                        {t(`Eklenti: ${p.manifest.name} (yeni ad önerir)`, `Plugin: ${p.manifest.name} (suggests a new name)`)}
                      </option>
                    ))}
                  </select>
                )}
              </div>
              <div className="flex justify-end">
                <Button size="sm" onClick={() => void addRule()}>
                  <Plus className="mr-1 h-3.5 w-3.5" />
                  {t("Kural ekle", "Add rule")}
                </Button>
              </div>
            </div>

            {st.rules.length > 0 && (
              <div className="grid max-h-40 gap-1.5 overflow-y-auto">
                {st.rules.map((r) => (
                  <div key={r.id} className="flex items-center justify-between gap-2 rounded-md border border-border p-2">
                    <div className="min-w-0">
                      <label className="flex items-center gap-2 font-medium">
                        <input
                          type="checkbox"
                          checked={r.enabled}
                          onChange={async (e) => {
                            const next = st.rules.map((x) => (x.id === r.id ? { ...x, enabled: e.target.checked } : x));
                            setSt(await engine.pipelineSaveRules(next));
                          }}
                        />
                        <span className="truncate">{r.name}</span>
                      </label>
                      <p className="truncate text-[11px] text-muted-foreground">
                        {[
                          r.condition.host ? `host:${r.condition.host}` : null,
                          r.condition.extensions.length ? `ext:${r.condition.extensions.join(",")}` : null,
                          `${r.actions.length} ${t("eylem", "actions")}`,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </p>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={async () => setSt(await engine.pipelineSaveRules(st.rules.filter((x) => x.id !== r.id)))}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                ))}
              </div>
            )}

            {/* Deneme kipi (Dry Run) */}
            <div className="grid gap-2 rounded-lg border border-border/80 bg-muted/30 p-3">
              <span className="flex items-center gap-1.5 font-medium">
                <FlaskConical className="h-3.5 w-3.5" />
                {t("Deneme kipi (Dry Run)", "Dry Run Tester")}
              </span>
              <div className="flex gap-2">
                <input value={dryUrl} onChange={(e) => setDryUrl(e.target.value)} className={cn(field, "flex-1")} />
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={async () => {
                    try {
                      const fname = dryUrl.split("/").pop()?.split("?")[0] || "test.bin";
                      setDryResults(await engine.pipelineDryRun(dryUrl, fname, null, 2_000_000));
                    } catch (e) {
                      setError(errorText(e));
                    }
                  }}
                >
                  {t("Sına", "Run")}
                </Button>
              </div>
              {dryResults && (
                <div className="grid gap-1 text-[11px]">
                  {dryResults.map((rep) => (
                    <div key={rep.rule_id} className="rounded bg-background p-2">
                      <span className="font-medium">{rep.rule_name}: </span>
                      <span className={rep.matched ? "text-emerald-600 dark:text-emerald-400" : "text-muted-foreground"}>
                        {rep.matched ? t("Eşleşti", "Matched") : t("Eşleşmedi", "Not matched")}
                      </span>
                      {rep.steps.map((s, i) => (
                        <div key={i} className="pl-2 text-muted-foreground">• {s.action}: {s.detail}</div>
                      ))}
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}

        {tab === "channels" && (
          <div className="grid gap-3">
            <div className="grid gap-2 rounded-lg border border-border p-3">
              <span className="font-medium">{t("Bildirim kanalı ekle (Webhook / ntfy / Telegram / Discord / SMTP)", "Add notification channel")}</span>
              <div className="grid grid-cols-2 gap-2">
                <input value={chName} onChange={(e) => setChName(e.target.value)} placeholder={t("Kanal adı", "Channel name")} className={field} />
                <select value={chKind} onChange={(e) => setChKind(e.target.value as NotifyChannelKind)} className={field}>
                  <option value="ntfy">ntfy</option>
                  <option value="webhook">Webhook</option>
                  <option value="discord">Discord</option>
                  <option value="telegram">Telegram</option>
                  <option value="smtp">SMTP (E-posta)</option>
                </select>
                <input
                  value={chEndpoint}
                  onChange={(e) => setChEndpoint(e.target.value)}
                  placeholder={chKind === "smtp" ? t("smtp.gmail.com:587 (465 = SSL)", "smtp.gmail.com:587 (465 = SSL)") : "https://ntfy.sh/akis"}
                  className={field}
                />
                <input
                  value={chTarget}
                  onChange={(e) => setChTarget(e.target.value)}
                  placeholder={chKind === "smtp" ? t("Alıcı e-posta", "Recipient email") : t("Hedef (Telegram chat_id / e-posta)", "Target (Telegram chat_id / email)")}
                  className={field}
                />
                {chKind === "smtp" && (
                  <input
                    type="email"
                    value={chSender}
                    onChange={(e) => setChSender(e.target.value)}
                    placeholder={t("Gönderen e-posta (oturum açma adı)", "Sender email (login name)")}
                    className={cn(field, "col-span-2")}
                    autoComplete="off"
                  />
                )}
              </div>
              {chKind === "smtp" && (
                <p className="text-[11px] text-muted-foreground">
                  {t(
                    "Bağlantı her zaman şifreli (587'de STARTTLS, 465'te SSL); yalnızca bu bilgisayardaki bir aktarıcıya şifresiz gider. Gmail ve iCloud için hesap parolası değil, uygulamaya özel parola girin.",
                    "The connection is always encrypted (STARTTLS on 587, SSL on 465); only a relay on this computer is used unencrypted. For Gmail and iCloud use an app-specific password, not your account password.",
                  )}
                </p>
              )}
              <div className="flex gap-2">
                <input
                  type="password"
                  value={chSecret}
                  onChange={(e) => setChSecret(e.target.value)}
                  placeholder={
                    chKind === "smtp"
                      ? t("SMTP parolası (isteğe bağlı, Anahtar Zinciri'nde saklanır)", "SMTP password (optional, stored in Keychain)")
                      : t("Jeton / Bot anahtarı (Anahtar Zinciri'nde saklanır)", "Token / Bot key (stored in Keychain)")
                  }
                  autoComplete="new-password"
                  className={cn(field, "flex-1")}
                />
                <Button
                  size="sm"
                  onClick={async () => {
                    try {
                      setSt(
                        await engine.pipelineSaveChannel(
                          {
                            id: "",
                            name: chName.trim() || chKind.toUpperCase(),
                            kind: chKind,
                            endpoint: chEndpoint.trim(),
                            target: chTarget.trim() || null,
                            has_secret: false,
                            sender: chKind === "smtp" ? chSender.trim() || null : null,
                          },
                          chSecret.trim() || null,
                        ),
                      );
                      setChName("");
                      setChEndpoint("");
                      setChTarget("");
                      setChSecret("");
                      setChSender("");
                      setNotice(t("Bildirim kanalı kaydedildi.", "Notification channel saved."));
                    } catch (e) {
                      setError(errorText(e));
                    }
                  }}
                >
                  {t("Kaydet", "Save")}
                </Button>
              </div>
            </div>

            {st.channels.map((c) => (
              <div key={c.id} className="flex items-center justify-between gap-2 rounded-md border border-border p-2.5">
                <div className="min-w-0">
                  <div className="font-medium">{c.name} <span className="text-muted-foreground">({c.kind})</span></div>
                  <div className="truncate text-[11px] text-muted-foreground">{c.endpoint}</div>
                </div>
                <div className="flex gap-1">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      try {
                        setNotice(await engine.pipelineTestChannel(c.id));
                      } catch (e) {
                        setError(errorText(e));
                      }
                    }}
                  >
                    {t("Test et", "Test")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={async () => setSt(await engine.pipelineDeleteChannel(c.id))}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}

        {tab === "antivirus" && (
          <div className="grid gap-3 rounded-lg border border-border p-3">
            <label className="flex items-center gap-2 font-medium">
              <input
                type="checkbox"
                checked={st.antivirus.enabled}
                onChange={async (e) =>
                  setSt(await engine.pipelineSaveAntivirus({ ...st.antivirus, enabled: e.target.checked }))
                }
              />
              {t("Antivirüs taramasını etkinleştir (ClamAV / Defender / Özel)", "Enable antivirus scanning (ClamAV / Defender / Custom)")}
            </label>
            <div className="flex items-center justify-between gap-2 rounded bg-muted/50 p-2.5">
              <div className="min-w-0">
                <div className="font-medium">{t("Etkin tarayıcı", "Active scanner")}</div>
                <div className="truncate text-[11px] text-muted-foreground">
                  {st.detected_scanner ?? t("Sistemde ClamAV/Defender bulunamadı — özel tarayıcı seçebilirsiniz.", "No ClamAV/Defender found — pick a custom scanner.")}
                </div>
              </div>
              <Button
                size="sm"
                variant="secondary"
                onClick={async () => {
                  const picked = await engine.pipelinePickScanner();
                  if (picked) {
                    setSt(await engine.pipelineSaveAntivirus({ ...st.antivirus, custom_scanner_path: picked }));
                  }
                }}
              >
                {t("Tarayıcı seç…", "Pick scanner…")}
              </Button>
            </div>
            <p className="text-[11px] text-muted-foreground">
              {t(
                "macOS'ta indirmelerin karantina etiketi (com.apple.quarantine) korunur ve Gatekeeper denetimine bırakılır.",
                "On macOS, com.apple.quarantine is preserved for Gatekeeper verification.",
              )}
            </p>
          </div>
        )}

        {tab === "logs" && (
          <div className="grid max-h-64 gap-1.5 overflow-y-auto">
            {st.logs.length === 0 ? (
              <p className="text-center text-muted-foreground">{t("Henüz işlem hattı kaydı yok.", "No pipeline log entries yet.")}</p>
            ) : (
              st.logs.map((l, idx) => (
                <div key={idx} className="rounded-md border border-border p-2">
                  <div className="flex items-center justify-between">
                    <span className="font-medium">{l.rule_name} · {l.action}</span>
                    <span className={l.ok ? "text-emerald-600 dark:text-emerald-400" : "text-destructive"}>
                      {l.ok ? t("Tamam", "OK") : t("Hata", "Failed")}
                    </span>
                  </div>
                  <div className="text-[11px] text-muted-foreground">{l.file_name} — {l.detail}</div>
                </div>
              ))
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}
