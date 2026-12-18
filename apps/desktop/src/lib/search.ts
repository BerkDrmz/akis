/**
 * Komut paleti ve Ayarlar araması için ortak eşleştirme. Büyük/küçük harf ve Türkçe işaretler
 * yok sayılır: "hiz" "Hız"ı, "baglanti" "Bağlantı"yı bulur. Her karakter tek karaktere katlanır,
 * böylece katlanmış metindeki konum özgün metindeki konumla aynıdır (vurgu için).
 */
export function foldChar(c: string): string {
  const lower = c.toLocaleLowerCase("tr-TR");
  if (lower === "ı") return "i";
  const bare = lower.normalize("NFD").replace(/\p{M}/gu, "");
  return bare.length === 1 ? bare : lower.length === 1 ? lower : c;
}

export function fold(s: string): string {
  let out = "";
  for (const c of s) out += foldChar(c);
  return out;
}

/** Sorgudaki boşlukla ayrılmış terimler (katlanmış, boşlar atılmış). */
export function queryTerms(query: string): string[] {
  return fold(query.trim()).split(/\s+/).filter(Boolean);
}

/** Her terim metinde geçiyorsa doğru; boş sorgu her şeyle eşleşir. */
export function matchesQuery(hay: string, query: string): boolean {
  const terms = queryTerms(query);
  if (terms.length === 0) return true;
  const h = fold(hay);
  return terms.every((term) => h.includes(term));
}
