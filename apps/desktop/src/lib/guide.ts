/**
 * Yardım metinleri (P09): `src/help/*.md` dosyalarının küçük bir Markdown alt kümesi.
 * Aynı dosya depoda belge olarak okunur; uygulamada `akis:` bağlantıları düğme olur.
 *
 * Desteklenen: `# başlık`, `## konu {#kimlik}`, `### alt başlık`, paragraf, `- ` ve `1. `
 * listeleri, `**kalın**`, `` `kod` ``, `[etiket](akis:eylem)`, başka konuya `[etiket](#kimlik)`. Yalnızca eylemlerden oluşan
 * satır düğme sırası olur. HTML yorumlanmaz; metin React ile metin olarak çizilir.
 */

import { locale } from "@/lib/i18n";

export type Inline = { t: "text" | "bold" | "code"; v: string } | { t: "action"; v: string; action: string } | { t: "topic"; v: string; topic: string };
export type Block =
  | { t: "p"; inl: Inline[] }
  | { t: "h3"; text: string }
  | { t: "ul" | "ol"; items: Inline[][] }
  | { t: "actions"; items: { label: string; action: string }[] };
export type Topic = { id: string; title: string; blocks: Block[]; text: string };
export type Guide = { title: string; intro: Block[]; topics: Topic[] };

const INLINE = /\*\*(.+?)\*\*|`([^`]+)`|\[([^\]]+)\]\((akis:[a-z-]+)\)|\[([^\]]+)\]\(#([a-z0-9-]+)\)/g;

export function inline(s: string): Inline[] {
  const out: Inline[] = [];
  let last = 0;
  for (const m of s.matchAll(INLINE)) {
    if (m.index > last) out.push({ t: "text", v: s.slice(last, m.index) });
    if (m[1] !== undefined) out.push({ t: "bold", v: m[1] });
    else if (m[2] !== undefined) out.push({ t: "code", v: m[2] });
    else if (m[3] !== undefined) out.push({ t: "action", v: m[3], action: m[4].slice(5) });
    else out.push({ t: "topic", v: m[5], topic: m[6] });
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push({ t: "text", v: s.slice(last) });
  return out;
}

const ACTIONS_ONLY = /^(\s*\[[^\]]+\]\(akis:[a-z-]+\)\s*)+$/;

function plain(b: Block): string {
  const inl = (x: Inline[]) => x.map((i) => i.v).join("");
  switch (b.t) {
    case "p":
      return inl(b.inl);
    case "h3":
      return b.text;
    case "ul":
    case "ol":
      return b.items.map(inl).join(" ");
    case "actions":
      return b.items.map((i) => i.label).join(" ");
  }
}

export function parseGuide(md: string): Guide {
  const guide: Guide = { title: "", intro: [], topics: [] };
  let blocks = guide.intro;
  let para: string[] = [];
  let list: { t: "ul" | "ol"; items: string[] } | null = null;

  const flush = () => {
    if (para.length) {
      const text = para.join(" ");
      if (ACTIONS_ONLY.test(text)) {
        blocks.push({ t: "actions", items: inline(text).flatMap((i) => (i.t === "action" ? [{ label: i.v, action: i.action }] : [])) });
      } else {
        blocks.push({ t: "p", inl: inline(text) });
      }
      para = [];
    }
    if (list) {
      blocks.push({ t: list.t, items: list.items.map(inline) });
      list = null;
    }
  };

  for (const raw of md.split(/\r?\n/)) {
    const line = raw.trimEnd();
    let m: RegExpMatchArray | null;
    if (!line.trim()) {
      flush();
    } else if ((m = line.match(/^# (.+)$/))) {
      flush();
      guide.title = m[1];
    } else if ((m = line.match(/^## (.+?)(?:\s+\{#([a-z0-9-]+)\})?$/))) {
      flush();
      const topic: Topic = { id: m[2] ?? `konu-${guide.topics.length + 1}`, title: m[1], blocks: [], text: "" };
      guide.topics.push(topic);
      blocks = topic.blocks;
    } else if ((m = line.match(/^### (.+)$/))) {
      flush();
      blocks.push({ t: "h3", text: m[1] });
    } else if ((m = line.match(/^(-|\d+\.) (.+)$/))) {
      const t = m[1] === "-" ? "ul" : "ol";
      if (para.length || (list && list.t !== t)) flush();
      list ??= { t, items: [] };
      list.items.push(m[2]);
    } else if (list && /^\s+\S/.test(line)) {
      // Liste maddesinin devamı ya da iç içe madde: aynı maddeye eklenir.
      const cont = line.trim().replace(/^- /, "· ");
      list.items[list.items.length - 1] += (cont.startsWith("· ") ? "\n" : " ") + cont;
    } else {
      if (list) flush();
      para.push(line.trim());
    }
  }
  flush();
  for (const t of guide.topics) t.text = [t.title, ...t.blocks.map(plain)].join(" ").toLocaleLowerCase(locale());
  return guide;
}

/** Arama: her sözcük konunun başlığında ya da metninde geçmeli (Türkçe küçük harfle). */
export function searchTopics(topics: Topic[], q: string): Topic[] {
  const words = q.toLocaleLowerCase(locale()).split(/\s+/).filter(Boolean);
  if (!words.length) return topics;
  return topics.filter((t) => words.every((w) => t.text.includes(w)));
}
