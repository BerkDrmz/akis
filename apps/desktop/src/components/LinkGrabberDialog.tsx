import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Archive,
  CheckCircle2,
  ClipboardPaste,
  Clock,
  FileUp,
  Folder,
  FolderOpen,
  Globe,
  Link2,
  Loader2,
  Lock,
  Maximize2,
  Minimize2,
  Package,
  Play,
  Plus,
  SearchCheck,
  ShieldCheck,
  TriangleAlert,
  XCircle,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { area, Dialog, field } from "@/components/ui/dialog";
import {
  engine,
  errorText,
  type CnlSubmission,
  type GrabItem,
  type GrabPackage,
  type GrabPackageSubmit,
  type LinkStatus,
  type PackageKind,
  type Queue,
} from "@/lib/engine";
import { t } from "@/lib/i18n";
import { queueName } from "@/lib/names";
import { cn, formatBytes } from "@/lib/utils";

interface EditablePackage {
  id: string;
  name: string;
  kind: PackageKind;
  note: string | null;
  dir: string;
  useCategoryFolders: boolean;
  archivePassword: string;
  extractAfter: boolean;
  trashArchives: boolean;
  items: GrabItem[];
}

function kindLabel(kind: PackageKind): string {
  switch (kind) {
    case "archive":
      return t("Arşiv", "Archive");
    case "folder":
      return t("Klasör", "Folder");
    case "page":
      return t("Sayfa", "Page");
    case "hugging_face":
      return "Hugging Face";
    case "github_release":
      return "GitHub Release";
    case "google_drive":
      return "Google Drive";
    case "click_n_load":
      return "Click'n'Load";
    case "misc":
      return t("Çeşitli", "Misc");
  }
}

function statusBadge(status: LinkStatus) {
  switch (status) {
    case "online":
      return (
        <span className="inline-flex items-center gap-1 text-[11px] text-emerald-600 dark:text-emerald-400">
          <CheckCircle2 className="h-3 w-3" />
          {t("Çevrimiçi", "Online")}
        </span>
      );
    case "offline":
      return (
        <span className="inline-flex items-center gap-1 text-[11px] text-destructive">
          <XCircle className="h-3 w-3" />
          {t("Çevrimdışı (404)", "Offline (404)")}
        </span>
      );
    case "login_required":
      return (
        <span className="inline-flex items-center gap-1 text-[11px] text-amber-600 dark:text-amber-400">
          <Lock className="h-3 w-3" />
          {t("Giriş gerekli", "Login required")}
        </span>
      );
    case "busy":
      return (
        <span className="inline-flex items-center gap-1 text-[11px] text-amber-600 dark:text-amber-400">
          <Clock className="h-3 w-3" />
          {t("Meşgul", "Busy")}
        </span>
      );
    default:
      return <span className="text-[11px] text-muted-foreground">{t("Denetlenmedi", "Unchecked")}</span>;
  }
}

function isMixedExtensions(items: GrabItem[]): boolean {
  const exts = new Set(
    items
      .map((it) => {
        const dot = it.name.lastIndexOf(".");
        return dot > 0 ? it.name.slice(dot + 1).toLowerCase() : "";
      })
      .filter(Boolean),
  );
  return exts.size >= 2;
}

function toEditable(pkg: GrabPackage, defaultDir: string): EditablePackage {
  const mixed = isMixedExtensions(pkg.items);
  return {
    id: pkg.id,
    name: pkg.name,
    kind: pkg.kind,
    note: pkg.note,
    dir: defaultDir,
    useCategoryFolders: pkg.kind === "misc" && mixed,
    archivePassword: "",
    extractAfter: pkg.kind === "archive",
    trashArchives: false,
    items: pkg.items,
  };
}

/**
 * Bağlantı Toplayıcı (G01–G08):
 * - Kaynaklar: web sayfası, "Index of" / FTP / WebDAV klasörleri (derinlik 0–10), Hugging Face, GitHub Release,
 *   Google Drive paylaşılan klasörler, pano, yapıştırılan metin, .ef2 / metin dosyaları.
 * - Paket kutusu: ad, klasör (karışık türde kategori klasörü), yalnızca bellekte arşiv parolası, bitince aç / çöpe at.
 * - Bağlantı denetimi (404 otomatik işaretsiz), web sayfalarını gizle, büyütülebilir pencere, Başlat / Kuyruğa ekle / İptal.
 */
export function LinkGrabberDialog({
  initialInput,
  initialCnl,
  defaultDir,
  queues,
  onClose,
  onAdded,
}: {
  initialInput?: string;
  initialCnl?: CnlSubmission;
  defaultDir: string;
  queues: Queue[];
  onClose: () => void;
  onAdded: (summary: { added: number; skipped: number }) => void;
}) {
  const [input, setInput] = useState(initialInput ?? "");
  const [depth, setDepth] = useState(3);
  const [extText, setExtText] = useState("");
  const [hfToken, setHfToken] = useState("");
  const [driveCookie, setDriveCookie] = useState("");
  const [showAdvanced, setShowAdvanced] = useState(false);

  const [packages, setPackages] = useState<EditablePackage[]>([]);
  const [notices, setNotices] = useState<string[]>([]);
  const [hidePages, setHidePages] = useState(true);
  const [expanded, setExpanded] = useState(false);
  const [queueId, setQueueId] = useState<number | null>(queues[0]?.id ?? null);

  const [grabbing, setGrabbing] = useState(false);
  const [checking, setChecking] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const parseExtensions = useCallback(() => {
    return extText
      .split(/[\s,;]+/)
      .map((s) => s.trim().replace(/^\./, "").toLowerCase())
      .filter(Boolean);
  }, [extText]);

  const runGrab = useCallback(
    async (raw?: string) => {
      const text = (raw ?? input).trim();
      if (!text) return;
      setGrabbing(true);
      setError(null);
      try {
        const res = await engine.grabLinks(text, {
          depth,
          extensions: parseExtensions(),
          hf_token: hfToken.trim() || null,
          drive_cookie: driveCookie.trim() || null,
        });
        setPackages(res.packages.map((p) => toEditable(p, defaultDir)));
        setNotices(res.notices);
        if (res.packages.length === 0) {
          setError(t("Bu kaynakta indirilebilir bağlantı bulunamadı.", "No downloadable links were found in this source."));
        }
      } catch (e) {
        setError(errorText(e));
      } finally {
        setGrabbing(false);
      }
    },
    [defaultDir, depth, driveCookie, hfToken, input, parseExtensions],
  );

  useEffect(() => {
    if (initialCnl) {
      // G09: Click'n'Load bağlantıları kendiliğinden denetlenmez; doğrudan paket olarak gelir.
      const items: GrabItem[] = initialCnl.urls.map((u) => {
        let fname = u.split("/").pop()?.split("?")[0] || "indirme";
        try {
          fname = decodeURIComponent(fname);
        } catch {
          // ham ad kalsın
        }
        return {
          url: u,
          name: fname,
          size: null,
          sha256: null,
          status: "unchecked",
          is_html: false,
          checked: true,
          package_hint: initialCnl.package,
          package_kind: "click_n_load",
        };
      });
      setPackages([
        {
          id: `cnl-${initialCnl.id}`,
          name: initialCnl.package,
          kind: "click_n_load",
          note: initialCnl.site !== "unknown" ? initialCnl.site : null,
          dir: defaultDir,
          useCategoryFolders: false,
          archivePassword: initialCnl.password ?? "",
          extractAfter: Boolean(initialCnl.password),
          trashArchives: false,
          items,
        },
      ]);
      const notes: string[] = [];
      if (initialCnl.dropped_local > 0) {
        notes.push(
          t(
            `${initialCnl.dropped_local} yerel/özel ağ bağlantısı güvenlik gereği atıldı.`,
            `${initialCnl.dropped_local} local/private network links were dropped for security.`,
          ),
        );
      }
      if (initialCnl.truncated) {
        notes.push(
          t(
            "Click'n'Load gönderisi en fazla 500 bağlantı ile sınırlandı.",
            "Click'n'Load submission was capped at 500 links.",
          ),
        );
      }
      setNotices(notes);
      return;
    }
    if (initialInput && initialInput.trim()) {
      void runGrab(initialInput);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pasteClipboard = async () => {
    const clip = await engine.clipboardRead();
    if (!clip || !clip.trim()) {
      setError(t("Panoda metin yok.", "Clipboard has no text."));
      return;
    }
    setInput(clip);
    await runGrab(clip);
  };

  const importListFile = async () => {
    try {
      const imp = await engine.importList();
      if (!imp) return;
      const lines = imp.entries.map((e) => e.url).join("\n");
      if (!lines) {
        setError(t("Dosyada geçerli bağlantı bulunamadı.", "No valid links found in the selected file."));
        return;
      }
      setInput(lines);
      await runGrab(lines);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const checkStatuses = async () => {
    const allUrls = packages.flatMap((p) => p.items.map((it) => it.url));
    if (allUrls.length === 0) return;
    setChecking(true);
    setError(null);
    try {
      const checks = await engine.checkGrabLinks(allUrls);
      let idx = 0;
      setPackages((prev) =>
        prev.map((pkg) => ({
          ...pkg,
          items: pkg.items.map((it) => {
            const c = checks[idx++];
            if (!c) return it;
            return {
              ...it,
              status: c.status,
              size: c.size ?? it.size,
              is_html: c.is_html || it.is_html,
              // G06: Çevrimdışı (404) bağlantının işareti otomatik kalkar.
              checked: c.status === "offline" ? false : it.checked,
            };
          }),
        })),
      );
    } catch (e) {
      setError(errorText(e));
    } finally {
      setChecking(false);
    }
  };

  const updatePkg = (id: string, patch: Partial<EditablePackage>) => {
    setPackages((prev) => prev.map((p) => (p.id === id ? { ...p, ...patch } : p)));
  };

  const toggleItem = (pkgId: string, url: string) => {
    setPackages((prev) =>
      prev.map((p) =>
        p.id === pkgId
          ? { ...p, items: p.items.map((it) => (it.url === url ? { ...it, checked: !it.checked } : it)) }
          : p,
      ),
    );
  };

  const toggleAllVisible = (checked: boolean) => {
    setPackages((prev) =>
      prev.map((p) => ({
        ...p,
        items: p.items.map((it) => (hidePages && it.is_html ? it : { ...it, checked })),
      })),
    );
  };

  const pickPackageFolder = async (pkg: EditablePackage) => {
    const picked = await engine.pickFolder(pkg.dir || defaultDir);
    if (picked) {
      updatePkg(pkg.id, { dir: picked, useCategoryFolders: false });
    }
  };

  const stats = useMemo(() => {
    let total = 0;
    let selected = 0;
    let bytes = 0;
    let hiddenHtml = 0;
    for (const p of packages) {
      for (const it of p.items) {
        if (hidePages && it.is_html) {
          hiddenHtml++;
          continue;
        }
        total++;
        if (it.checked) {
          selected++;
          if (it.size) bytes += it.size;
        }
      }
    }
    return { total, selected, bytes, hiddenHtml };
  }, [hidePages, packages]);

  const submit = async (start: boolean) => {
    const payload: GrabPackageSubmit[] = [];
    for (const p of packages) {
      const chosen = p.items.filter((it) => it.checked && !(hidePages && it.is_html));
      if (chosen.length === 0) continue;
      payload.push({
        name: p.name.trim() || t("Paket", "Package"),
        dir: p.useCategoryFolders ? null : p.dir.trim() || defaultDir,
        use_category_folders: p.useCategoryFolders,
        archive_password: p.archivePassword.trim() || null,
        extract_after: p.extractAfter,
        trash_archives: p.extractAfter && p.trashArchives,
        items: chosen.map((it) => ({
          url: it.url,
          name: it.name || null,
          sha256: it.sha256,
        })),
      });
    }
    if (payload.length === 0) return;
    setSubmitting(true);
    setError(null);
    try {
      const sum = await engine.grabAddPackages(payload, start, queueId);
      if (sum.errors.length > 0) {
        setError(sum.errors.slice(0, 3).join("\n"));
      }
      if (sum.added > 0 || sum.errors.length === 0) {
        onAdded({ added: sum.added, skipped: sum.skipped });
        onClose();
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog
      title={t("Bağlantı toplayıcı", "Link grabber")}
      onClose={onClose}
      className={cn(
        "flex flex-col transition-all",
        expanded ? "w-[94vw] max-w-[1200px] h-[90vh]" : "w-[90vw] max-w-[820px] max-h-[86vh]",
      )}
    >
      {/* Kaynak giriş alanı (G01, G03, G04, G05) */}
      <div className="space-y-2.5 border-b border-border/70 pb-3">
        <div className="flex items-start gap-2">
          <textarea
            value={input}
            onChange={(e) => setInput(e.target.value)}
            rows={2}
            placeholder={t(
              "Sayfa, Index of / FTP / WebDAV klasörü, Hugging Face, GitHub Release, Google Drive klasörü veya çoklu bağlantılar yapıştırın…",
              "Paste a page URL, Index of / FTP / WebDAV folder, Hugging Face, GitHub Release, Google Drive folder, or multiple links…",
            )}
            className={cn(area, "min-h-[58px] flex-1 resize-y text-xs")}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                e.preventDefault();
                void runGrab();
              }
            }}
          />
          <div className="flex flex-col gap-1.5">
            <Button size="sm" onClick={() => void runGrab()} disabled={grabbing || !input.trim()}>
              {grabbing ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Link2 className="h-3.5 w-3.5" />}
              {t("Topla", "Grab")}
            </Button>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => setExpanded((v) => !v)}
              title={expanded ? t("Normal boyut", "Normal size") : t("Pencereyi büyüt", "Expand window")}
            >
              {expanded ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
              {expanded ? t("Küçült", "Compact") : t("Büyüt", "Expand")}
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-xs">
          <Button size="sm" variant="secondary" onClick={() => void pasteClipboard()} disabled={grabbing}>
            <ClipboardPaste className="h-3.5 w-3.5" />
            {t("Panodan al", "From clipboard")}
          </Button>
          <Button size="sm" variant="secondary" onClick={() => void importListFile()} disabled={grabbing}>
            <FileUp className="h-3.5 w-3.5" />
            {t(".ef2 / Metin dosyası", ".ef2 / Text file")}
          </Button>
          <label className="ml-auto inline-flex items-center gap-1.5 text-muted-foreground">
            <span>{t("Klasör derinliği:", "Folder depth:")}</span>
            <input
              type="number"
              min={0}
              max={10}
              value={depth}
              onChange={(e) => setDepth(Math.max(0, Math.min(10, Number(e.target.value) || 0)))}
              className={cn(field, "h-7 w-14 px-2 text-center text-xs")}
            />
          </label>
          <input
            type="text"
            value={extText}
            onChange={(e) => setExtText(e.target.value)}
            placeholder={t("Uzantı filtresi (ör. zip, gguf)", "Ext filter (e.g. zip, gguf)")}
            className={cn(field, "h-7 w-44 px-2 text-xs")}
          />
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
          >
            {showAdvanced ? t("Kimlik alanlarını gizle", "Hide tokens") : t("HF Token / Drive çerezi", "HF Token / Drive cookie")}
          </button>
        </div>

        {showAdvanced && (
          <div className="grid grid-cols-1 gap-2 rounded-md border border-border/60 bg-muted/30 p-2 sm:grid-cols-2">
            <label className="space-y-1 text-[11px] text-muted-foreground">
              <span>{t("Hugging Face erişim anahtarı (yalnızca bu sorgu)", "Hugging Face token (this lookup only)")}</span>
              <input
                type="password"
                value={hfToken}
                onChange={(e) => setHfToken(e.target.value)}
                placeholder="hf_…"
                className={cn(field, "h-7 w-full px-2 text-xs")}
                autoComplete="off"
              />
            </label>
            <label className="space-y-1 text-[11px] text-muted-foreground">
              <span>{t("Google Drive oturum çerezi (özel klasör)", "Google Drive cookie (private folder)")}</span>
              <input
                type="password"
                value={driveCookie}
                onChange={(e) => setDriveCookie(e.target.value)}
                placeholder="SID=…"
                className={cn(field, "h-7 w-full px-2 text-xs")}
                autoComplete="off"
              />
            </label>
          </div>
        )}
      </div>

      {/* Hata ve Drive / kaynak uyarıları (G05) */}
      {error && (
        <div className="mt-2 flex items-start gap-2 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="whitespace-pre-line">{error}</span>
        </div>
      )}
      {notices.map((n, i) => (
        <div
          key={i}
          className="mt-2 flex items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300"
        >
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>{n}</span>
        </div>
      ))}

      {/* Paket araç çubuğu (G06) */}
      {packages.length > 0 && (
        <div className="mt-2.5 flex flex-wrap items-center gap-2 border-b border-border/60 pb-2 text-xs">
          <Button size="sm" variant="secondary" onClick={() => void checkStatuses()} disabled={checking}>
            {checking ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <SearchCheck className="h-3.5 w-3.5" />}
            {t("Bağlantıları denetle", "Check links")}
          </Button>
          <label className="inline-flex cursor-pointer items-center gap-1.5 select-none">
            <input
              type="checkbox"
              checked={hidePages}
              onChange={(e) => setHidePages(e.target.checked)}
              className="rounded border-border"
            />
            <span>
              {t("Web sayfalarını gizle", "Hide web pages")}
              {stats.hiddenHtml > 0 && ` (${stats.hiddenHtml})`}
            </span>
          </label>
          <div className="ml-auto flex items-center gap-2 text-muted-foreground">
            <button type="button" onClick={() => toggleAllVisible(true)} className="hover:text-foreground hover:underline">
              {t("Tümünü seç", "Select all")}
            </button>
            <span>·</span>
            <button type="button" onClick={() => toggleAllVisible(false)} className="hover:text-foreground hover:underline">
              {t("Hiçbiri", "None")}
            </button>
            <span className="font-medium text-foreground">
              {stats.selected}/{stats.total}
              {stats.bytes > 0 ? ` · ${formatBytes(stats.bytes)}` : ""}
            </span>
          </div>
        </div>
      )}

      {/* Paket kutuları listesi (G02, G07) */}
      <div className="mt-2.5 flex-1 space-y-3 overflow-y-auto pr-1">
        {packages.length === 0 ? (
          <div className="flex flex-col items-center justify-center py-10 text-center text-muted-foreground">
            <Package className="mb-2 h-8 w-8 opacity-40" />
            <p className="text-sm font-medium text-foreground">
              {t("Henüz paket toplanmadı", "No packages grabbed yet")}
            </p>
            <p className="mt-1 max-w-md text-xs">
              {t(
                "Bir web sayfası, FTP, WebDAV (davs://) veya Index of klasörü, Hugging Face deposu, GitHub Release, Google Drive klasörü ya da bağlantı listesi yapıştırıp Topla'ya basın.",
                "Paste a web page, FTP, WebDAV (davs://) or Index of folder, Hugging Face repo, GitHub Release, Google Drive folder, or link list and click Grab.",
              )}
            </p>
          </div>
        ) : (
          packages.map((pkg) => {
            const visibleItems = pkg.items.filter((it) => !(hidePages && it.is_html));
            const mixed = isMixedExtensions(visibleItems);
            return (
              <section key={pkg.id} className="rounded-lg border border-border bg-card/60 p-3">
                {/* Paket üst bilgisi (G07) */}
                <div className="flex flex-wrap items-center gap-2">
                  <span className="inline-flex items-center gap-1 rounded bg-primary/10 px-2 py-0.5 text-[11px] font-medium text-primary">
                    {pkg.kind === "archive" ? <Archive className="h-3 w-3" /> : pkg.kind === "folder" ? <Folder className="h-3 w-3" /> : <Globe className="h-3 w-3" />}
                    {kindLabel(pkg.kind)}
                  </span>
                  <input
                    type="text"
                    value={pkg.name}
                    onChange={(e) => updatePkg(pkg.id, { name: e.target.value })}
                    aria-label={t("Paket adı", "Package name")}
                    className={cn(field, "h-7 min-w-[180px] flex-1 px-2 text-xs font-medium")}
                  />
                  {pkg.note && (
                    <span className="rounded border border-border/70 bg-muted/40 px-2 py-0.5 font-mono text-[11px] text-muted-foreground">
                      {pkg.note}
                    </span>
                  )}
                </div>

                {/* Klasör + arşiv seçenekleri (G07) */}
                <div className="mt-2 grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
                  <div className="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={pkg.useCategoryFolders ? t("Türlere göre kategori klasörleri", "Category folders by file type") : pkg.dir}
                      disabled={pkg.useCategoryFolders}
                      onChange={(e) => updatePkg(pkg.id, { dir: e.target.value })}
                      placeholder={t("Varsayılan indirme klasörü", "Default download folder")}
                      aria-label={t("Kaydetme klasörü", "Save folder")}
                      className={cn(field, "h-7 flex-1 px-2 text-xs")}
                    />
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => void pickPackageFolder(pkg)}
                      title={t("Klasör seç", "Choose folder")}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <input
                      type="password"
                      value={pkg.archivePassword}
                      onChange={(e) => updatePkg(pkg.id, { archivePassword: e.target.value })}
                      placeholder={t("Arşiv parolası (yalnızca bellekte)", "Archive password (memory only)")}
                      className={cn(field, "h-7 flex-1 px-2 text-xs")}
                      autoComplete="off"
                    />
                  </div>
                </div>

                <div className="mt-2 flex flex-wrap items-center gap-4 text-[11px] text-muted-foreground">
                  {mixed && (
                    <label className="inline-flex cursor-pointer items-center gap-1.5 select-none">
                      <input
                        type="checkbox"
                        checked={pkg.useCategoryFolders}
                        onChange={(e) => updatePkg(pkg.id, { useCategoryFolders: e.target.checked })}
                      />
                      <span>{t("Karışık türlerde kategori klasörleri", "Use category folders for mixed types")}</span>
                    </label>
                  )}
                  <label className="inline-flex cursor-pointer items-center gap-1.5 select-none">
                    <input
                      type="checkbox"
                      checked={pkg.extractAfter}
                      onChange={(e) => updatePkg(pkg.id, { extractAfter: e.target.checked })}
                    />
                    <span>{t("Bitince arşivi aç", "Extract after finish")}</span>
                  </label>
                  {pkg.extractAfter && (
                    <label className="inline-flex cursor-pointer items-center gap-1.5 select-none">
                      <input
                        type="checkbox"
                        checked={pkg.trashArchives}
                        onChange={(e) => updatePkg(pkg.id, { trashArchives: e.target.checked })}
                      />
                      <span>{t("Açtıktan sonra arşivi çöpe at", "Move archives to trash after extract")}</span>
                    </label>
                  )}
                </div>

                {/* Paket öğeleri */}
                <div className="mt-2.5 divide-y divide-border/50 rounded-md border border-border/60 bg-background/60">
                  {visibleItems.length === 0 ? (
                    <p className="px-3 py-2 text-xs text-muted-foreground">
                      {t("Bu paketteki tüm öğeler gizlendi.", "All items in this package are hidden.")}
                    </p>
                  ) : (
                    visibleItems.map((it) => (
                      <label
                        key={it.url}
                        className="flex cursor-pointer items-center gap-2.5 px-2.5 py-1.5 text-xs hover:bg-muted/40"
                      >
                        <input
                          type="checkbox"
                          checked={it.checked}
                          onChange={() => toggleItem(pkg.id, it.url)}
                        />
                        <span className="min-w-0 flex-1 truncate font-medium" title={it.url}>
                          {it.name}
                        </span>
                        {it.sha256 && (
                          <span
                            className="inline-flex items-center gap-0.5 rounded bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[10px] text-emerald-700 dark:text-emerald-300"
                            title={`SHA-256: ${it.sha256}`}
                          >
                            <ShieldCheck className="h-3 w-3" />
                            SHA-256
                          </span>
                        )}
                        {it.is_html && (
                          <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">HTML</span>
                        )}
                        <span className="w-16 text-right font-mono text-[11px] text-muted-foreground">
                          {it.size != null ? formatBytes(it.size) : "—"}
                        </span>
                        <span className="w-28 text-right">{statusBadge(it.status)}</span>
                      </label>
                    ))
                  )}
                </div>
              </section>
            );
          })
        )}
      </div>

      {/* Alt eylem çubuğu (G08) */}
      <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-border/70 pt-3">
        {queues.length > 0 && (
          <label className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
            <span>{t("Kuyruk:", "Queue:")}</span>
            <select
              value={queueId ?? ""}
              onChange={(e) => setQueueId(e.target.value ? Number(e.target.value) : null)}
              className={cn(field, "h-8 px-2 text-xs")}
            >
              {queues.map((q) => (
                <option key={q.id} value={q.id}>
                  {queueName(q)}
                </option>
              ))}
            </select>
          </label>
        )}
        <div className="ml-auto flex items-center gap-2">
          <Button variant="ghost" size="sm" onClick={onClose} disabled={submitting}>
            {t("İptal", "Cancel")}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => void submit(false)}
            disabled={submitting || stats.selected === 0}
          >
            <Plus className="h-3.5 w-3.5" />
            {t("Kuyruğa ekle", "Add to queue")}
          </Button>
          <Button size="sm" onClick={() => void submit(true)} disabled={submitting || stats.selected === 0}>
            {submitting ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Play className="h-3.5 w-3.5" />}
            {t("Başlat", "Start")} ({stats.selected})
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

/** G09: Bilinmeyen siteden gelen Click'n'Load gönderisi için site başına onay penceresi. */
export function CnlApprovalDialog({
  submission,
  onDecision,
}: {
  submission: CnlSubmission;
  onDecision: (decision: "allow" | "block" | "not_now") => void;
}) {
  return (
    <Dialog
      title={t("Click'n'Load isteği", "Click'n'Load request")}
      onClose={() => onDecision("not_now")}
      className="max-w-md"
    >
      <div className="space-y-3 text-sm">
        <p>
          {t(
            `"${submission.site}" sitesi Akış'a ${submission.urls.length} bağlantı göndermek istiyor.`,
            `The site "${submission.site}" wants to send ${submission.urls.length} links to Akış.`,
          )}
        </p>
        <div className="rounded-md border border-border/70 bg-muted/30 p-2.5 text-xs space-y-1">
          <div>
            <span className="text-muted-foreground">{t("Paket:", "Package:")}</span>{" "}
            <span className="font-medium">{submission.package}</span>
          </div>
          <div>
            <span className="text-muted-foreground">{t("Bağlantılar:", "Links:")}</span>{" "}
            <span>{submission.urls.length}</span>
          </div>
          {submission.dropped_local > 0 && (
            <div className="text-amber-700 dark:text-amber-300">
              {t(
                `${submission.dropped_local} yerel/özel ağ bağlantısı güvenlik gereği atıldı.`,
                `${submission.dropped_local} local/private network links were dropped.`,
              )}
            </div>
          )}
          <div className="text-muted-foreground">
            {t(
              "Bağlantılar siz onaylamadan kendiliğinden denetlenmez veya indirilmez.",
              "Links will not be probed or downloaded automatically without your approval.",
            )}
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
          <Button variant="ghost" size="sm" onClick={() => onDecision("not_now")}>
            {t("Şimdilik değil", "Not now")}
          </Button>
          <Button variant="destructive" size="sm" onClick={() => onDecision("block")}>
            {t("Engelle", "Block")}
          </Button>
          <Button size="sm" onClick={() => onDecision("allow")}>
            {t("İzin ver", "Allow")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
