/** Pencere içi durumun saklanması (P11): kenar çubuğu, seçili görünüm, sıralama.
 *  Rust tarafında `pencere.json` içinde durur; sütunlar tercihlerde (B02). */
import { engine } from "@/lib/engine";
import { DEF } from "@/lib/columns";
import type { Sort, View } from "@/lib/view";

export const SIDEBAR = { min: 168, max: 360, initial: 224 } as const;

export type SidebarState = { width: number; hidden: boolean };
export type UiState = { sidebar: SidebarState; view: View; sort: Sort };

export const DEFAULT_UI: UiState = { sidebar: { width: SIDEBAR.initial, hidden: false }, view: { kind: "all" }, sort: null };

export const clampSidebar = (w: number) => Math.round(Math.min(SIDEBAR.max, Math.max(SIDEBAR.min, w)));

const isObj = (v: unknown): v is { [k: string]: unknown } => typeof v === "object" && v !== null && !Array.isArray(v);

function parseView(v: unknown): View {
  if (!isObj(v)) return DEFAULT_UI.view;
  if (v.kind === "all" || v.kind === "unfinished" || v.kind === "finished") return { kind: v.kind };
  if (v.kind === "queue" && Number.isInteger(v.id)) return { kind: "queue", id: v.id as number };
  if (v.kind === "category" && typeof v.id === "string" && v.id) return { kind: "category", id: v.id };
  return DEFAULT_UI.view;
}

function parseSort(s: unknown): Sort {
  if (!isObj(s) || typeof s.key !== "string" || !(s.key in DEF) || (s.dir !== 1 && s.dir !== -1)) return null;
  return { key: s.key as keyof typeof DEF, dir: s.dir };
}

/** Kayıtlı durumu doğrular; bozuk ya da eski alanlar varsayılana döner. */
export function parseUi(raw: unknown): UiState {
  if (!isObj(raw)) return DEFAULT_UI;
  const sb = isObj(raw.sidebar) ? raw.sidebar : {};
  return {
    sidebar: {
      width: typeof sb.width === "number" && Number.isFinite(sb.width) ? clampSidebar(sb.width) : SIDEBAR.initial,
      hidden: sb.hidden === true,
    },
    view: parseView(raw.view),
    sort: parseSort(raw.sort),
  };
}

export const loadUi = () => engine.uiState().then(parseUi, () => DEFAULT_UI);

let timer: ReturnType<typeof setTimeout> | undefined;
let pending: UiState | null = null;
const flush = () => {
  if (timer) clearTimeout(timer);
  timer = undefined;
  if (pending) engine.setUiState(pending).catch(() => {});
  pending = null;
};

/** Sürükleme sırasında her adımda yazılmasın diye kısa bir beklemeyle kaydeder. */
export function saveUi(s: UiState) {
  pending = s;
  if (timer) clearTimeout(timer);
  timer = setTimeout(flush, 300);
}

if (typeof window !== "undefined") window.addEventListener("pagehide", flush);
