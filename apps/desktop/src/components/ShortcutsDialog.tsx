import { Fragment, useEffect, useState } from "react";
import { Dialog } from "@/components/ui/dialog";
import { engine } from "@/lib/engine";
import { display } from "@/lib/shortcut";

const mac = navigator.platform.includes("Mac");

/** Tuş adı: platforma göre ("mod" macOS'ta ⌘, diğerlerinde Ctrl). */
const KEY: Record<string, [mac: string, pc: string]> = {
  mod: ["⌘", "Ctrl"],
  alt: ["⌥", "Alt"],
  shift: ["⇧", "Shift"],
  enter: ["↵", "Enter"],
  del: ["⌫", "Delete"],
  esc: ["Esc", "Esc"],
  space: ["Boşluk", "Boşluk"],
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
    title: "Genel",
    rows: [
      { keys: [["mod", "L"]], what: "Bağlantı kutusuna git" },
      { keys: [["mod", "N"]], what: "Bağlantı ekle penceresi" },
      { keys: [["mod", "F"]], what: "Listede ara" },
      { keys: [["alt", "mod", "S"]], what: "Kenar çubuğunu göster / gizle" },
      { keys: [["mod", "+"], ["mod", "−"]], what: "Arayüzü büyüt / küçült" },
      { keys: [["mod", "0"]], what: "Arayüzü gerçek boyuta döndür" },
      { keys: [["mod", ","]], what: "Genel ayarlar" },
      { keys: [["mod", "/"]], what: "Klavye kısayolları" },
      { keys: [["mod", "W"]], what: "Pencereyi kapat", only: "mac" },
      { keys: [["mod", "Q"]], what: "Akış'tan çık", only: "mac" },
      { keys: [["esc"]], what: "Açık pencereyi kapat" },
    ],
  },
  {
    title: "İndirme listesi",
    rows: [
      { keys: [["up"], ["down"]], what: "Satırlar arasında gezin (⇧ ile seçimi genişletir)" },
      { keys: [["pgup"], ["pgdn"], ["home"], ["end"]], what: "Sayfa sayfa, başa, sona" },
      { keys: [["mod", "A"]], what: "Tümünü seç" },
      { keys: [["enter"]], what: "Çift tıklama eylemi (aç, klasörde göster ya da özellikler)" },
      { keys: [["alt", "enter"]], what: "Özellikler" },
      { keys: [["F2"]], what: "Yeniden adlandır" },
      { keys: [["space"]], what: "Seçilileri durdur / sürdür" },
      { keys: [["del"]], what: "Listeden kaldır" },
      { keys: [["shift", "del"]], what: "Dosyasıyla birlikte sil" },
      { keys: [["shift", "F10"]], what: "Sağ tık menüsü" },
      { keys: [["esc"]], what: "Seçimi kaldır" },
      { keys: [], what: "Harf yazmak, adı o harflerle başlayan indirmeye atlar" },
    ],
  },
  {
    title: "Ekleme",
    rows: [{ keys: [["mod", "enter"]], what: "Dosya bilgisi penceresinde hemen başlat" }],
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
    <Dialog title="Klavye kısayolları" onClose={onClose} className="max-w-xl">
      <div className="grid max-h-[min(560px,calc(100vh-9rem))] gap-5 overflow-y-auto pr-1">
        {GROUPS.map((g) => (
          <section key={g.title}>
            <h3 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{g.title}</h3>
            <dl className="grid grid-cols-[12rem_1fr] items-center gap-x-4 gap-y-1.5 text-sm">
              {g.rows
                .filter((r) => !r.only || (r.only === "mac") === mac)
                .map((r) => (
                  <Fragment key={r.what}>
                    <dt className="flex flex-wrap items-center gap-1">
                      {r.keys.length === 0 ? <span className="text-xs text-muted-foreground">—</span> : r.keys.map((seq, i) => (
                        <Fragment key={i}>
                          {i > 0 && <span className="text-xs text-muted-foreground">ya da</span>}
                          <Keys seq={seq} />
                        </Fragment>
                      ))}
                    </dt>
                    <dd className="text-muted-foreground">{r.what}</dd>
                  </Fragment>
                ))}
              {g.title === "Genel" && (
                <>
                  <dt>{toggle ? <kbd className="rounded-md border border-border bg-muted px-1.5 py-0.5 font-sans text-11h font-medium text-foreground">{display(toggle)}</kbd> : <span className="text-xs text-muted-foreground">tanımlı değil</span>}</dt>
                  <dd className="text-muted-foreground">Pencereyi göster / gizle, her uygulamadayken (Genel ayarlarda değişir)</dd>
                </>
              )}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
