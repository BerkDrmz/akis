import { useCallback, useEffect, useState } from "react";
import { Bot, Check, Copy, Eye, EyeOff, Plus, RefreshCw, Terminal, Trash2, Webhook } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type AutomationStatus } from "@/lib/engine";
import { scopedApi, type IssuedScopedToken, type ScopedTokenRecord, type TokenScope } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Tab = "api" | "aria2" | "mcp";

/**
 * Otomasyon, aria2 JSON-RPC ve MCP ayarları (M03, M04, M05).
 */
export function AutomationDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<Tab>("api");
  const [st, setSt] = useState<AutomationStatus | null>(null);
  const [showToken, setShowToken] = useState(false);
  const [showSecret, setShowSecret] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [scopedTokens, setScopedTokens] = useState<ScopedTokenRecord[]>([]);
  const [newName, setNewName] = useState("");
  const [newScope, setNewScope] = useState<TokenScope>("read");
  const [justIssued, setJustIssued] = useState<IssuedScopedToken | null>(null);

  const load = useCallback(async () => {
    try {
      const [status, toks] = await Promise.all([engine.automationStatus(), scopedApi.listTokens()]);
      setSt(status);
      setScopedTokens(toks);
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const copy = async (key: string, text: string) => {
    await engine.clipboardWrite(text);
    setCopied(key);
    setTimeout(() => setCopied((k) => (k === key ? null : k)), 1800);
  };

  if (!st) return null;

  const mcpSnippet = JSON.stringify(
    {
      mcpServers: {
        akis: {
          command: st.cli_path,
          args: ["mcp"],
        },
      },
    },
    null,
    2,
  );

  return (
    <Dialog title={t("Otomasyon, aria2 ve MCP", "Automation, aria2 & MCP")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3 text-xs">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
          {(
            [
              ["api", t("Yerel API (M03)", "Local API (M03)"), Webhook],
              ["aria2", "aria2 JSON-RPC (M04)", Terminal],
              ["mcp", "MCP (M05)", Bot],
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

        {tab === "api" && (
          <div className="grid gap-3 rounded-lg border border-border p-3">
            <div className="flex items-center justify-between">
              <label className="flex items-center gap-2 text-sm font-medium">
                <input
                  type="checkbox"
                  checked={st.api.enabled}
                  onChange={async (e) => {
                    try {
                      setSt(await engine.automationSetApi({ ...st.api, enabled: e.target.checked }));
                    } catch (err) {
                      setError(errorText(err));
                    }
                  }}
                />
                {t("Yerel otomasyon HTTP API'sini aç (127.0.0.1)", "Enable local automation HTTP API (127.0.0.1)")}
              </label>
              <span className={cn("rounded px-2 py-0.5 text-[11px]", st.api_running ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300" : "bg-muted text-muted-foreground")}>
                {st.api_running ? t("Çalışıyor", "Running") : t("Kapalı", "Stopped")}
              </span>
            </div>
            {st.api_error && <p className="text-destructive">{st.api_error}</p>}

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label className="grid gap-1">
                <span className="text-muted-foreground">{t("Port", "Port")}</span>
                <input
                  type="number"
                  min={1024}
                  max={65535}
                  value={st.api.port}
                  onChange={(e) => setSt({ ...st, api: { ...st.api, port: Number(e.target.value) || 17420 } })}
                  onBlur={() => void engine.automationSetApi(st.api).then(setSt)}
                  className={cn(field, "h-8 px-2 font-mono text-xs")}
                />
              </label>
              <div className="grid gap-1">
                <span className="text-muted-foreground">{t("Şema ucu", "JSON Schema endpoint")}</span>
                <div className="flex items-center gap-1">
                  <input
                    readOnly
                    value={`http://127.0.0.1:${st.api.port}/api/v1/schema`}
                    className={cn(field, "h-8 flex-1 px-2 font-mono text-[11px] text-muted-foreground")}
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      const schema = await engine.automationSchemaJson();
                      await copy("schema", schema);
                    }}
                  >
                    {copied === "schema" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                  </Button>
                </div>
              </div>
            </div>

            <div className="grid gap-1">
              <span className="text-muted-foreground">{t("Bearer erişim jetonu (Anahtar Zinciri'nde saklanır)", "Bearer token (stored in Keychain)")}</span>
              <div className="flex items-center gap-1.5">
                <input
                  readOnly
                  type={showToken ? "text" : "password"}
                  value={st.api_token}
                  className={cn(field, "h-8 flex-1 px-2 font-mono text-[11px]")}
                />
                <Button size="sm" variant="secondary" onClick={() => setShowToken((v) => !v)}>
                  {showToken ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </Button>
                <Button size="sm" variant="secondary" onClick={() => void copy("tok", st.api_token)}>
                  {copied === "tok" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={async () => setSt(await engine.automationRotateApiToken())}
                  title={t("Jetonu yenile", "Rotate token")}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
            <p className="text-[11px] text-muted-foreground">
              {t(
                `Uçlar: OpenAPI 3.1 (http://127.0.0.1:${st.api.port}/api/v1/openapi.json) · Canlı WebSocket (ws://127.0.0.1:${st.api.port}/api/v1/ws). Yalnızca 127.0.0.1 dinlenir; Origin başlığı taşıyan web istekleri 403 ile reddedilir.`,
                `Endpoints: OpenAPI 3.1 (http://127.0.0.1:${st.api.port}/api/v1/openapi.json) · Live WebSocket (ws://127.0.0.1:${st.api.port}/api/v1/ws). Strictly 127.0.0.1; browser Origin requests rejected with 403.`,
              )}
            </p>

            {/* Kapsamlı (Scoped) API Jetonları (§9 / §13 #27) */}
            <div className="grid gap-2 border-t border-border pt-2.5">
              <div className="flex items-center justify-between">
                <span className="font-medium">{t("Kapsamlı erişim jetonları (Read / Write / Admin)", "Scoped access tokens (Read / Write / Admin)")}</span>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => copy("openapi", await scopedApi.openApiJson())}
                >
                  {copied === "openapi" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                  {t("OpenAPI 3.1 kopyala", "Copy OpenAPI 3.1")}
                </Button>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <input
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  placeholder={t("Jeton adı (ör. İzleme paneli)", "Token name (e.g. Dashboard)")}
                  className={cn(field, "h-8 min-w-[160px] flex-1 px-2 text-xs")}
                />
                <select
                  value={newScope}
                  onChange={(e) => setNewScope(e.target.value as TokenScope)}
                  className={cn(field, "h-8 w-36 px-2 text-xs")}
                >
                  <option value="read">{t("Salt okunur (read)", "Read only")}</option>
                  <option value="write">{t("Yazma (write)", "Write")}</option>
                  <option value="admin">{t("Yönetici (admin)", "Admin")}</option>
                </select>
                <Button
                  size="sm"
                  disabled={!newName.trim()}
                  onClick={async () => {
                    try {
                      const issued = await scopedApi.issueToken(newName.trim(), newScope);
                      setJustIssued(issued);
                      setNewName("");
                      setScopedTokens(await scopedApi.listTokens());
                    } catch (err) {
                      setError(errorText(err));
                    }
                  }}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {t("Üret", "Issue")}
                </Button>
              </div>
              {justIssued && (
                <div className="flex items-center justify-between gap-2 rounded-md border border-emerald-500/40 bg-emerald-500/10 px-2.5 py-1.5">
                  <span className="min-w-0 truncate font-mono text-[11px]">
                    {justIssued.record.name} ({justIssued.record.scope}): {justIssued.raw_token}
                  </span>
                  <Button size="sm" variant="secondary" onClick={() => void copy("issued", justIssued.raw_token)}>
                    {copied === "issued" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                  </Button>
                </div>
              )}
              {scopedTokens.length > 0 && (
                <div className="divide-y divide-border/60 rounded-md border border-border">
                  {scopedTokens.map((tok) => (
                    <div key={tok.id} className="flex items-center justify-between gap-2 px-2.5 py-1.5">
                      <div className="min-w-0">
                        <span className="font-medium">{tok.name}</span>{" "}
                        <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] uppercase">{tok.scope}</span>{" "}
                        <span className="font-mono text-[10px] text-muted-foreground">{tok.id}</span>
                      </div>
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={async () => {
                          await scopedApi.revokeToken(tok.id);
                          setScopedTokens(await scopedApi.listTokens());
                        }}
                        aria-label={t("Jetonu iptal et", "Revoke token")}
                      >
                        <Trash2 className="h-3.5 w-3.5 text-destructive" />
                      </Button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}

        {tab === "aria2" && (
          <div className="grid gap-3 rounded-lg border border-border p-3">
            <div className="flex items-center justify-between">
              <label className="flex items-center gap-2 text-sm font-medium">
                <input
                  type="checkbox"
                  checked={st.aria2.enabled}
                  onChange={async (e) => {
                    try {
                      setSt(await engine.automationSetAria2({ ...st.aria2, enabled: e.target.checked }));
                    } catch (err) {
                      setError(errorText(err));
                    }
                  }}
                />
                {t("aria2 JSON-RPC 2.0 uyumluluğunu aç (AriaNg, addMetalink)", "Enable aria2 JSON-RPC 2.0 compatibility (AriaNg, addMetalink)")}
              </label>
              <span className={cn("rounded px-2 py-0.5 text-[11px]", st.aria2_running ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300" : "bg-muted text-muted-foreground")}>
                {st.aria2_running ? t("Çalışıyor", "Running") : t("Kapalı", "Stopped")}
              </span>
            </div>
            {st.aria2_error && <p className="text-destructive">{st.aria2_error}</p>}

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label className="grid gap-1">
                <span className="text-muted-foreground">{t("Port (varsayılan 6800)", "Port (default 6800)")}</span>
                <input
                  type="number"
                  min={1024}
                  max={65535}
                  value={st.aria2.port}
                  onChange={(e) => setSt({ ...st, aria2: { ...st.aria2, port: Number(e.target.value) || 6800 } })}
                  onBlur={() => void engine.automationSetAria2(st.aria2).then(setSt)}
                  className={cn(field, "h-8 px-2 font-mono text-xs")}
                />
              </label>
              <label className="flex items-center gap-2 self-end pb-1.5">
                <input
                  type="checkbox"
                  checked={st.aria2.allow_lan}
                  onChange={async (e) => setSt(await engine.automationSetAria2({ ...st.aria2, allow_lan: e.target.checked }))}
                />
                {t("Yerel ağa (LAN) da aç (0.0.0.0)", "Allow LAN access (0.0.0.0)")}
              </label>
            </div>

            <div className="grid gap-1">
              <span className="text-muted-foreground">{t("Zorunlu RPC gizli anahtarı (token:<anahtar>)", "Mandatory RPC secret (token:<secret>)")}</span>
              <div className="flex items-center gap-1.5">
                <input
                  readOnly
                  type={showSecret ? "text" : "password"}
                  value={st.aria2_secret}
                  className={cn(field, "h-8 flex-1 px-2 font-mono text-[11px]")}
                />
                <Button size="sm" variant="secondary" onClick={() => setShowSecret((v) => !v)}>
                  {showSecret ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </Button>
                <Button size="sm" variant="secondary" onClick={() => void copy("sec", st.aria2_secret)}>
                  {copied === "sec" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={async () => setSt(await engine.automationRotateAria2Secret())}
                  title={t("Anahtarı yenile", "Rotate secret")}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
            <p className="text-[11px] text-muted-foreground">
              {t(
                "Uç: http://127.0.0.1:" + st.aria2.port + "/jsonrpc · Web sayfalarına kapalıdır ve komut çalıştıran on-download-* seçenekleri güvenlik gereği yok sayılır.",
                "Endpoint: http://127.0.0.1:" + st.aria2.port + "/jsonrpc · Closed to web pages; shell-executing on-download-* options are ignored.",
              )}
            </p>
          </div>
        )}

        {tab === "mcp" && (
          <div className="grid gap-3 rounded-lg border border-border p-3">
            <p className="text-muted-foreground">
              {t(
                "Akış MCP sunucusu 16 araç sunar (search_downloads, get_download, add_download, add_torrent, pause, resume, retry, move, remove, queue_*, get_stats, explain_failure, list_rules, dry_run_rule). Yapay zekâ istemcinizin MCP yapılandırmasına şu bloğu ekleyin:",
                "Akış MCP server exposes 16 tools (search_downloads, get_download, add_download, add_torrent, pause, resume, retry, move, remove, queue_*, get_stats, explain_failure, list_rules, dry_run_rule). Add this snippet to your AI client's MCP config:",
              )}
            </p>
            <div className="relative">
              <pre className="overflow-x-auto rounded-md border border-border bg-muted/40 p-3 font-mono text-[11px]">
                {mcpSnippet}
              </pre>
              <Button
                size="sm"
                variant="secondary"
                className="absolute top-2 right-2"
                onClick={() => void copy("mcp", mcpSnippet)}
              >
                {copied === "mcp" ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                {copied === "mcp" ? t("Kopyalandı", "Copied") : t("Kopyala", "Copy")}
              </Button>
            </div>
            <p className="text-[11px] text-muted-foreground">
              {t(
                "Yerel API açıksa Streamable HTTP ucu da aynı Bearer jetonuyla http://127.0.0.1:" + st.api.port + "/mcp adresinde çalışır.",
                "When Local API is enabled, Streamable HTTP MCP is also served at http://127.0.0.1:" + st.api.port + "/mcp using the same Bearer token.",
              )}
            </p>
          </div>
        )}
      </div>
    </Dialog>
  );
}
