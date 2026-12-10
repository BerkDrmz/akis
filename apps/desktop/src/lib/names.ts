import { isEn } from "@/lib/i18n";

/**
 * Yerleşik kuyruk ve kategori adları veritabanında Türkçe durur. İngilizce arayüzde, kullanıcı
 * adı değiştirmediyse (ad hâlâ varsayılansa) İngilizcesi gösterilir. Kullanıcının verdiği adlar
 * olduğu gibi kalır.
 */

const QUEUES: Record<string, [string, string]> = {
  main: ["Ana kuyruk", "Main queue"],
  sync: ["Senkronizasyon", "Synchronization"],
};

const CATEGORIES: Record<string, [string, string]> = {
  compressed: ["Sıkıştırılmış", "Compressed"],
  documents: ["Belgeler", "Documents"],
  ebooks: ["E-kitaplar", "E-books"],
  music: ["Müzik", "Music"],
  video: ["Video", "Video"],
  images: ["Resimler", "Pictures"],
  programs: ["Programlar", "Programs"],
  "disk-images": ["Disk kalıpları", "Disk images"],
  "ai-models": ["Yapay zekâ modelleri ve veri setleri", "AI models and datasets"],
  "3d": ["3D ve CAD", "3D and CAD"],
  torrent: ["Torrent", "Torrent"],
  general: ["Genel", "General"],
};

function pick(table: Record<string, [string, string]>, key: string, name: string): string {
  const pair = table[key];
  return isEn() && pair && pair[0] === name ? pair[1] : name;
}

/** Kuyruğun gösterilecek adı. */
export const queueName = (q: { kind: string; name: string }) => pick(QUEUES, q.kind, q.name);

/** Kategorinin gösterilecek adı (`id` yerleşik kategorinin kimliği). */
export const categoryName = (c: { id: string; name: string }) => pick(CATEGORIES, c.id, c.name);
