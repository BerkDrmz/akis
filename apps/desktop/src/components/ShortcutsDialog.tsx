import { Fragment, useEffect, useState } from "react";
import { Dialog } from "@/components/ui/dialog";
import { engine } from "@/lib/engine";
import { display } from "@/lib/shortcut";
import { t } from "@/lib/i18n";

const mac = navigator.platform.includes("Mac");

/** Tuş adı: platforma göre ("mod" macOS'ta ⌘, diğerlerinde Ctrl). */
const KEY: Record<string, [mac: string, pc: string]> = {
  mod: ["⌘", "Ctrl"],
  alt: ["⌥", "Alt"],
  shift: ["⇧", "Shift"],
  enter: ["↵", "Enter"],
  del: ["⌫", "Delete"],
  esc: ["Esc", "Esc"],
  space: [t("Boşluk", "Space"), t("Boşluk", "Space")],
  up: ["↑", "↑"],
  down: ["↓", "↓"],
  home: ["Home", "Home"],
  end: ["End", "End"],
  pgup: ["Page Up", "Page Up"],
  pgdn: ["Page Down", "Page Down"],
};
const keyName = (k: string) => KEY[k]?.[mac ? 0 : 1] ?? k;

/** Her kısayol tuş dizileri; birden çok seçenek "ya da" ile. */
type Row = { keys: string[][]; what: string; only?: "mac" };
const GROUPS: { title: string; rows: Row[] }[] = [
  {
    title: t("Genel", "General"),
    rows: [
      { keys: [["mod", "L"]], what: t("Bağlantı kutusuna git", "Go to the link field") },
      { keys: [["mod", "K"]], what: t("Komut paleti (tüm eylem ve pencereler)", "Command palette (all actions and windows)") },
      { keys: [["mod", "N"]], what: t("Bağlantı ekle penceresi", "Add link window") },
      { keys: [["shift", "mod", "G"]], what: t("Bağlantı toplayıcı (paket, klasör, HF, GitHub, Drive)", "Link grabber (packages, folders, HF, GitHub, Drive)") },
      { keys: [["mod", "B"]], what: t("Panodan toplu ekle", "Bulk add from clipboard") },
      { keys: [["mod", "F"], ["F3"]], what: t("Listede ara", "Search the list") },
      { keys: [["alt", "mod", "S"]], what: t("Kenar çubuğunu göster / gizle", "Show / hide sidebar") },
      { keys: [["alt", "mod", "D"]], what: t("Bırakma hedefi penceresini aç / kapat", "Show / hide floating drop target") },
      { keys: [["alt", "mod", "M"]], what: t("Mini pencereyi aç / kapat", "Show / hide mini window") },
      { keys: [["F10"]], what: t("Araç çubuğuna odaklan (ok tuşları, F4 / Alt+↓ menü açar)", "Focus toolbar (arrows navigate, F4 / Alt+↓ opens menus)") },
      { keys: [["mod", "+"], ["mod", "−"]], what: t("Arayüzü büyüt / küçült", "Zoom in / out") },
      { keys: [["mod", "0"]], what: t("Arayüzü gerçek boyuta döndür", "Reset zoom") },
      { keys: [["mod", ","]], what: t("Genel ayarlar", "General settings") },
      { keys: [["F1"]], what: t("Kullanım kılavuzu", "User guide") },
      { keys: [["mod", "/"]], what: t("Klavye kısayolları", "Keyboard shortcuts") },
      { keys: [["mod", "W"]], what: t("Pencereyi kapat", "Close window"), only: "mac" },
      { keys: [["mod", "Q"]], what: t("Akış'tan çık", "Quit Akış"), only: "mac" },
      { keys: [["Ctrl", "Tab"]], what: t("Pencere sekmeleri arasında geç", "Switch dialog tabs") },
      { keys: [["esc"]], what: t("Açık pencereyi kapat", "Close the open window") },
    ],
  },
  {
    title: t("İndirme listesi", "Download list"),
    rows: [
      { keys: [["up"], ["down"]], what: t("Satırlar arasında gezin (⇧ ile seçimi genişletir, Ctrl ile yalnız odağı taşır)", "Move between rows (⇧ extends selection, Ctrl moves focus only)") },
      { keys: [["Ctrl", "space"]], what: t("Odaktaki satırın seçimini değiştir", "Toggle selection on focused row") },
      { keys: [["pgup"], ["pgdn"], ["home"], ["end"]], what: t("Sayfa sayfa, başa, sona", "Page by page, to the start, to the end") },
      { keys: [["mod", "A"]], what: t("Tümünü seç", "Select all") },
      { keys: [["enter"]], what: t("Çift tıklama eylemi (aç, klasörde göster ya da özellikler)", "Double-click action (open, show in folder or properties)") },
      { keys: [["alt", "enter"]], what: t("Özellikler", "Properties") },
      { keys: [["F2"]], what: t("Yeniden adlandır", "Rename") },
      { keys: [mac ? ["shift", "mod", "M"] : ["mod", "M"]], what: t("Seçilenleri taşı", "Move selected") },
      { keys: [["space"]], what: t("Seçilileri durdur / sürdür", "Pause / resume selected") },
      { keys: [["del"]], what: t("Listeden kaldır", "Remove from list") },
      { keys: [["shift", "del"]], what: t("Dosyasıyla birlikte sil", "Delete along with the file") },
      { keys: [["shift", "F10"]], what: t("Sağ tık menüsü", "Context menu") },
      { keys: [["esc"]], what: t("Seçimi kaldır", "Clear selection") },
      { keys: [], what: t("Harf yazmak, adı o harflerle başlayan indirmeye atlar", "Typing letters jumps to the download whose name starts with them") },
    ],
  },
  {
    title: t("Ekleme", "Adding"),
    rows: [{ keys: [["mod", "enter"]], what: t("Dosya bilgisi penceresinde hemen başlat", "Start right away in the file info window") }],
  },
];

function Keys({ seq }: { seq: string[] }) {
  return (
    <span className="inline-flex items-center gap-0.5">
      {seq.map((k, i) => (
        <kbd key={i} className="min-w-6 rounded-md border border-border bg-muted px-1.5 py-0.5 text-center font-sans text-11h font-medium text-foreground shadow-[inset_0_-1px_0_var(--color-border)]">
          {keyName(k)}
        </kbd>
      ))}
    </span>
  );
}

/** Klavye kısayolları (P12): platformun tuş adlarıyla. */
export function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  const [toggle, setToggle] = useState<string | null>(null);
  useEffect(() => {
    engine.getPreferences().then((p) => setToggle(p.toggle_shortcut), () => {});
  }, []);

  return (
    <Dialog title={t("Klavye kısayolları", "Keyboard shortcuts")} onClose={onClose} className="max-w-xl">
      <div className="grid max-h-[min(560px,calc(100vh-9rem))] gap-5 overflow-y-auto pr-1">
        {GROUPS.map((g, gi) => (
          <section key={gi}>
            <h3 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{g.title}</h3>
            <dl className="grid grid-cols-[12rem_1fr] items-center gap-x-4 gap-y-1.5 text-sm">
              {g.rows
                .filter((r) => !r.only || (r.only === "mac") === mac)
                .map((r) => (
                  <Fragment key={r.what}>
                    <dt className="flex flex-wrap items-center gap-1">
                      {r.keys.length === 0 ? <span className="text-xs text-muted-foreground">—</span> : r.keys.map((seq, i) => (
                        <Fragment key={i}>
                          {i > 0 && <span className="text-xs text-muted-foreground">{t("ya da", "or")}</span>}
                          <Keys seq={seq} />
                        </Fragment>
                      ))}
                    </dt>
                    <dd className="text-muted-foreground">{r.what}</dd>
                  </Fragment>
                ))}
              {gi === 0 && (
                <>
                  <dt>{toggle ? <kbd className="rounded-md border border-border bg-muted px-1.5 py-0.5 font-sans text-11h font-medium text-foreground">{display(toggle)}</kbd> : <span className="text-xs text-muted-foreground">{t("tanımlı değil", "not set")}</span>}</dt>
                  <dd className="text-muted-foreground">{t("Pencereyi göster / gizle, her uygulamadayken (Genel ayarlarda değişir)", "Show / hide the window from any app (change it in General settings)")}</dd>
                </>
              )}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
