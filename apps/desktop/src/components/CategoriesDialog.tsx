import { useEffect, useId, useState } from "react";
import { ArrowDown, ArrowUp, Pencil, Plus, RotateCcw, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { area, Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type Category, type Preferences } from "@/lib/engine";
import { plural, t } from "@/lib/i18n";
import { categoryName } from "@/lib/names";

type Draft = { index: number; name: string; extensions: string; sites: string; dir: string; base: Category | null };

/** Kategoriler (F01, F02): ad, dosya türleri, siteler, klasör; yerleşikleri geri yükleme. */
export function CategoriesDialog({ onClose }: { onClose: () => void }) {
  const [list, setList] = useState<Category[]>([]);
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ids = { name: useId(), ext: useId(), sites: useId(), dir: useId(), folders: useId(), remember: useId() };

  useEffect(() => {
    engine.categories().then(setList);
    engine.getPreferences().then(setPrefs);
  }, []);

  async function save(next: Category[]) {
    setError(null);
    try {
      setList(await engine.setCategories(next));
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    }
  }

  const edit = (index: number) => {
    const c = list[index] ?? null;
    setDraft({ index, name: c?.name ?? "", extensions: c?.extensions.join(" ") ?? "", sites: c?.sites.join("\n") ?? "", dir: c?.dir ?? "", base: c });
  };

  async function commit(e: React.FormEvent) {
    e.preventDefault();
    if (!draft) return;
    const c: Category = {
      id: draft.base?.id ?? "",
      builtin: draft.base?.builtin ?? false,
      name: draft.name,
      extensions: draft.extensions.split(/[\s,;]+/).filter(Boolean),
      sites: draft.sites.split(/\s+/).filter(Boolean),
      dir: draft.dir.trim() || null,
    };
    // Yeni kategori Genel'in üstüne (Genel her zaman son çare).
    const next = draft.base ? list.map((x, i) => (i === draft.index ? c : x)) : [...list.filter((x) => x.id !== "general"), c, ...list.filter((x) => x.id === "general")];
    if (await save(next)) setDraft(null);
  }

  const move = (i: number, d: -1 | 1) => {
    const next = [...list];
    [next[i], next[i + d]] = [next[i + d], next[i]];
    save(next);
  };

  return (
    <Dialog title={t("Kategoriler", "Categories")} onClose={onClose} className="max-w-xl">
      {prefs && (
        <div className="mb-4 grid gap-2.5">
          <label htmlFor={ids.folders} className="flex items-start gap-2 text-sm">
            <input
              id={ids.folders}
              type="checkbox"
              className="mt-1"
              checked={prefs.category_folders}
              onChange={async (e) => {
                const p = { ...prefs, category_folders: e.target.checked };
                await engine.setPreferences(p);
                setPrefs(p);
              }}
            />
            <span>
              {t("Kategorinin klasörü varsa oraya kaydet", "Save to the category folder when it has one")}
              <span className="block text-xs text-muted-foreground">{t("Kapalıyken her şey genel indirme klasörüne gider.", "When off, everything goes to the general download folder.")}</span>
            </span>
          </label>
          <label htmlFor={ids.remember} className={`flex items-start gap-2 pl-6 text-sm ${prefs.category_folders ? "" : "opacity-50"}`}>
            <input
              id={ids.remember}
              type="checkbox"
              className="mt-1"
              disabled={!prefs.category_folders}
              checked={prefs.remember_category_folder}
              onChange={async (e) => {
                const p = { ...prefs, remember_category_folder: e.target.checked };
                await engine.setPreferences(p);
                setPrefs(p);
              }}
            />
            <span>
              {t("Son seçilen klasör kategorinin klasörü olsun", "Use the last chosen folder as the category folder")}
              <span className="block text-xs text-muted-foreground">{t("Dosya bilgisi penceresinde bir kategori için başka klasör seçtiğinizde o kategori bu klasörü hatırlar.", "When you pick another folder for a category in the file info window, that category remembers it for later downloads.")}</span>
            </span>
          </label>
        </div>
      )}
      <p className="mb-2 text-xs text-muted-foreground">{t("Önce sitesi tutan, sonra uzantısı tutan ilk kategori seçilir; hiçbiri tutmazsa Genel. Sıra önemlidir.", "The first category whose site matches is chosen, then the first whose extension matches; if none match, General. Order matters.")}</p>
      <ul className="max-h-72 divide-y divide-border overflow-y-auto rounded-md border border-border">
        {list.map((c, i) => (
          <li key={c.id} className="flex items-center gap-1 px-3 py-1.5">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm">{categoryName(c)}</p>
              <p className="truncate text-xs text-muted-foreground">
                {[c.sites.length ? `${c.sites.length} ${plural(c.sites.length, "site", "site", "sites")}` : null, c.extensions.slice(0, 8).join(" ") + (c.extensions.length > 8 ? " …" : ""), c.dir].filter(Boolean).join(" · ") || t("her şey", "everything")}
              </p>
            </div>
            <Button variant="ghost" size="icon" disabled={i === 0} onClick={() => move(i, -1)} aria-label={t(`${categoryName(c)} yukarı`, `Move ${categoryName(c)} up`)}><ArrowUp /></Button>
            <Button variant="ghost" size="icon" disabled={i === list.length - 1} onClick={() => move(i, 1)} aria-label={t(`${categoryName(c)} aşağı`, `Move ${categoryName(c)} down`)}><ArrowDown /></Button>
            <Button variant="ghost" size="icon" onClick={() => edit(i)} aria-label={t(`${categoryName(c)} düzenle`, `Edit ${categoryName(c)}`)}><Pencil /></Button>
            <Button variant="ghost" size="icon" onClick={() => save(list.filter((_, j) => j !== i))} aria-label={t(`${categoryName(c)} sil`, `Delete ${categoryName(c)}`)}><Trash2 /></Button>
          </li>
        ))}
      </ul>
      <div className="mt-2 flex gap-2">
        <Button size="sm" variant="secondary" onClick={() => edit(list.length)}><Plus aria-hidden /> {t("Yeni kategori", "New category")}</Button>
        <Button
          size="sm"
          variant="ghost"
          className="ml-auto"
          onClick={async () => {
            try {
              setList(await engine.restoreCategories());
            } catch (e) {
              setError(errorText(e));
            }
          }}
        >
          <RotateCcw aria-hidden /> {t("Yerleşikleri geri getir", "Restore built-in categories")}
        </Button>
      </div>

      {draft && (
        <form onSubmit={commit} className="mt-3 grid gap-3 rounded-md border border-border p-3">
          <div>
            <label htmlFor={ids.name} className="mb-1 block text-xs font-medium">{t("Ad", "Name")}</label>
            <input id={ids.name} className={field} autoFocus value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
          </div>
          <div>
            <label htmlFor={ids.ext} className="mb-1 block text-xs font-medium">{t("Dosya türleri", "File types")} <span className="font-normal text-muted-foreground">{t("(boşlukla: zip 7z tar.gz)", "(separated by spaces: zip 7z tar.gz)")}</span></label>
            <textarea id={ids.ext} className={area} value={draft.extensions} spellCheck={false} onChange={(e) => setDraft({ ...draft, extensions: e.target.value })} />
          </div>
          <div>
            <label htmlFor={ids.sites} className="mb-1 block text-xs font-medium">{t("Siteler", "Sites")} <span className="font-normal text-muted-foreground">{t("(satır başına: ornek.com, *.ornek.com)", "(one per line: example.com, *.example.com)")}</span></label>
            <textarea id={ids.sites} className={area} value={draft.sites} spellCheck={false} onChange={(e) => setDraft({ ...draft, sites: e.target.value })} />
          </div>
          <div>
            <label htmlFor={ids.dir} className="mb-1 block text-xs font-medium">{t("Klasör", "Folder")} <span className="font-normal text-muted-foreground">{t("(tam yol; boş: genel indirme klasörü)", "(full path; empty: general download folder)")}</span></label>
            <input id={ids.dir} className={field} value={draft.dir} spellCheck={false} placeholder={t("/Users/…/Downloads/Arşivler", "/Users/…/Downloads/Archives")} onChange={(e) => setDraft({ ...draft, dir: e.target.value })} />
          </div>
          <div className="flex gap-2">
            <Button type="button" variant="ghost" className="ml-auto" onClick={() => setDraft(null)}>{t("Vazgeç", "Cancel")}</Button>
            <Button type="submit" disabled={!draft.name.trim()}>{t("Kaydet", "Save")}</Button>
          </div>
        </form>
      )}
      <div aria-live="polite" className="mt-3 min-h-5 text-sm">{error && <span role="alert" className="text-destructive">{error}</span>}</div>
    </Dialog>
  );
}
