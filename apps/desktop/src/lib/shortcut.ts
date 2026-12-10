// Genel kısayol metni (P01). Biçim çekirdekteki gibi: "Alt+Shift+KeyD" (global-hotkey sözdizimi,
// tuş adı KeyboardEvent.code). Görünüm macOS'ta simgelerle: ⌥⇧D.

import { t } from "@/lib/i18n";

const isMac = typeof navigator !== "undefined" && navigator.platform.includes("Mac");

const MODS = ["Control", "Alt", "Shift", "Super"] as const;
const MAC_SYMBOL: Record<(typeof MODS)[number], string> = { Control: "⌃", Alt: "⌥", Shift: "⇧", Super: "⌘" };
const PC_NAME: Record<(typeof MODS)[number], string> = { Control: "Ctrl", Alt: "Alt", Shift: "Shift", Super: "Win" };

const KEY_NAME: Record<string, string> = {
  Space: t("Boşluk", "Space"),
  Enter: "↩",
  Tab: "⇥",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Home: "Home",
  End: "End",
  PageUp: "PgUp",
  PageDown: "PgDn",
};

/** Yalnızca değiştirici tuşa basıldıysa `null`; aksi hâlde kısayol metni. */
export function fromEvent(e: KeyboardEvent | React.KeyboardEvent): string | null {
  if (/^(Shift|Control|Alt|Meta|OS)(Left|Right)?$/.test(e.code) || e.code === "CapsLock" || !e.code) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Control");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  parts.push(e.code);
  return parts.join("+");
}

/** Arayüzde gösterim: macOS'ta ⌃⌥⇧⌘D, diğerlerinde Ctrl+Alt+D. */
export function display(s: string): string {
  const parts = s.split("+");
  const key = parts.pop() ?? "";
  const mods = MODS.filter((m) => parts.some((p) => normalize(p) === m));
  const k = KEY_NAME[key] ?? key.replace(/^Key/, "").replace(/^Digit/, "").replace(/^Numpad/, "Num ");
  return isMac ? mods.map((m) => MAC_SYMBOL[m]).join("") + k : [...mods.map((m) => PC_NAME[m]), k].join("+");
}

function normalize(p: string) {
  const u = p.toUpperCase();
  if (u === "CTRL" || u === "CONTROL") return "Control";
  if (u === "ALT" || u === "OPTION") return "Alt";
  if (u === "SHIFT") return "Shift";
  if (u === "SUPER" || u === "CMD" || u === "COMMAND" || u === "META") return "Super";
  return p;
}

/** Çekirdek de denetler; burada yalnızca anlık uyarı için. */
export function hasStrongModifier(s: string) {
  return s.split("+").slice(0, -1).some((p) => ["Control", "Alt", "Super"].includes(normalize(p)));
}
