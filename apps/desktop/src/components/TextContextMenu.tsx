import { useCallback, useEffect, useState } from "react";
import { AnimatePresence } from "motion/react";
import { ClipboardPaste, Copy, Scissors, TextCursorInput, Trash2 } from "lucide-react";
import { ContextMenu, type MenuEntry } from "@/components/ContextMenu";
import { engine } from "@/lib/engine";
import { t } from "@/lib/i18n";

type Editable = HTMLInputElement | HTMLTextAreaElement;

type MenuState =
  | { kind: "edit"; x: number; y: number; el: Editable; start: number; end: number }
  | { kind: "text"; x: number; y: number; text: string };

const mac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform);
const NON_TEXT_INPUTS = new Set(["checkbox", "radio", "range", "color", "file", "button", "submit", "reset", "hidden", "image"]);

function editableOf(node: EventTarget | null): Editable | null {
  if (!(node instanceof HTMLElement)) return null;
  const el = node.closest("input, textarea");
  if (el instanceof HTMLTextAreaElement) return el;
  if (el instanceof HTMLInputElement && !NON_TEXT_INPUTS.has((el.type || "text").toLowerCase())) return el;
  return null;
}

/** React kontrollü <input>/<textarea> değerini olayı tetikleyerek günceller. */
function replaceRange(el: Editable, start: number, end: number, insert: string) {
  const val = el.value;
  const next = val.slice(0, start) + insert + val.slice(end);
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  if (setter) setter.call(el, next);
  else el.value = next;
  const caret = start + insert.length;
  el.focus();
  try {
    el.setSelectionRange(caret, caret);
  } catch {
    // number/email gibi setSelectionRange desteklemeyen girdilerde yok sayılır.
  }
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

async function writeClip(text: string) {
  try {
    await engine.clipboardWrite(text);
  } catch {
    await navigator.clipboard?.writeText(text).catch(() => {});
  }
}

async function readClip(): Promise<string | null> {
  try {
    const s = await engine.clipboardRead();
    if (s !== null) return s;
  } catch {
    // WebView/tarayıcı yedeği.
  }
  try {
    return await navigator.clipboard.readText();
  } catch {
    return null;
  }
}

/**
 * Her metin kutusunda Kes / Kopyala / Yapıştır / Sil / Tümünü seç bağlam menüsü (O03).
 * Metin alanları dışında seçili metin varsa Kopyala sunar; boş alanda tarayıcı menüsünü bastırır.
 */
export function TextContextMenu() {
  const [menu, setMenu] = useState<MenuState | null>(null);

  const openFor = useCallback((el: Editable, x: number, y: number) => {
    let start = 0;
    let end = 0;
    try {
      start = el.selectionStart ?? el.value.length;
      end = el.selectionEnd ?? start;
    } catch {
      start = 0;
      end = el.value.length;
    }
    setMenu({ kind: "edit", x, y, el, start, end });
  }, []);

  useEffect(() => {
    const onContext = (e: MouseEvent) => {
      if (e.defaultPrevented) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("[data-akis-menu]")) {
        e.preventDefault();
        return;
      }
      const ed = editableOf(target);
      if (ed) {
        e.preventDefault();
        openFor(ed, e.clientX, e.clientY);
        return;
      }
      const sel = window.getSelection()?.toString() ?? "";
      e.preventDefault();
      if (sel) setMenu({ kind: "text", x: e.clientX, y: e.clientY, text: sel });
    };

    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const isMenuKey = e.key === "ContextMenu" || (e.shiftKey && e.key === "F10");
      if (!isMenuKey) return;
      const ed = editableOf(e.target);
      if (!ed) return;
      e.preventDefault();
      e.stopPropagation();
      const r = ed.getBoundingClientRect();
      openFor(ed, Math.min(r.left + 24, r.right - 8), r.bottom + 4);
    };

    window.addEventListener("contextmenu", onContext);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("contextmenu", onContext);
      window.removeEventListener("keydown", onKey);
    };
  }, [openFor]);

  const close = useCallback(() => {
    setMenu((cur) => {
      if (cur?.kind === "edit") requestAnimationFrame(() => cur.el.focus());
      return null;
    });
  }, []);

  const entries = (m: MenuState): MenuEntry[] => {
    const mod = mac ? "⌘" : "Ctrl+";
    if (m.kind === "text") {
      return [{ label: t("Kopyala", "Copy"), icon: Copy, hint: `${mod}C`, onSelect: () => void writeClip(m.text) }];
    }
    const { el, start, end } = m;
    const isPassword = el instanceof HTMLInputElement && el.type.toLowerCase() === "password";
    const writable = !el.readOnly && !el.disabled;
    const hasSel = end > start;
    const selected = hasSel ? el.value.slice(start, end) : "";
    return [
      {
        label: t("Kes", "Cut"),
        icon: Scissors,
        hint: `${mod}X`,
        disabled: !writable || isPassword || !hasSel,
        onSelect: () => {
          void writeClip(selected);
          replaceRange(el, start, end, "");
        },
      },
      {
        label: t("Kopyala", "Copy"),
        icon: Copy,
        hint: `${mod}C`,
        disabled: isPassword || !hasSel,
        onSelect: () => {
          void writeClip(selected);
          requestAnimationFrame(() => {
            el.focus();
            try {
              el.setSelectionRange(start, end);
            } catch {
              // yok say
            }
          });
        },
      },
      {
        label: t("Yapıştır", "Paste"),
        icon: ClipboardPaste,
        hint: `${mod}V`,
        disabled: !writable,
        onSelect: () => {
          void readClip().then((clip) => {
            if (clip !== null) replaceRange(el, start, end, clip);
          });
        },
      },
      {
        label: t("Sil", "Delete"),
        icon: Trash2,
        hint: mac ? "⌫" : "Del",
        disabled: !writable || !hasSel,
        onSelect: () => replaceRange(el, start, end, ""),
      },
      "sep",
      {
        label: t("Tümünü seç", "Select all"),
        icon: TextCursorInput,
        hint: `${mod}A`,
        disabled: el.value.length === 0,
        onSelect: () => {
          requestAnimationFrame(() => {
            el.focus();
            el.select();
          });
        },
      },
    ];
  };

  return (
    <AnimatePresence>
      {menu && <ContextMenu key={`txt:${menu.x}:${menu.y}`} x={menu.x} y={menu.y} label={t("Metin düzenleme", "Text editing")} entries={entries(menu)} onClose={close} />}
    </AnimatePresence>
  );
}
