import { isEn } from "@/lib/i18n";

/**
 * Kılavuzdaki "Ne yapmak istiyorsunuz?" tarifleri (Sadeleştirme Aşama 4) için ⌘K girdileri.
 * `title` kılavuzdaki `###` başlığıyla birebir aynı olmalı: palet seçilince yardım o başlığa kayar.
 * `keywords` iki dilde de aranır; kullanıcının ağzından çıkacak sözcükler ("gece", "yavaş").
 */
export type Recipe = { id: string; tr: string; en: string; keywords: string };

export const RECIPE_TOPIC = "tarifler";

export const RECIPES: Recipe[] = [
  { id: "one", tr: "Bir dosya indirmek", en: "Download a file", keywords: "indir bağlantı link yapıştır paste download" },
  { id: "many", tr: "Birden çok dosya indirmek", en: "Download several files", keywords: "toplu çok liste bulk many multiple" },
  { id: "night", tr: "Gece indirsin, sabah hazır olsun", en: "Download overnight, ready in the morning", keywords: "gece sabah zamanla saat zamanlama schedule night later timer" },
  { id: "slow", tr: "İndirirken internetim yavaşlamasın", en: "Keep my internet usable while downloading", keywords: "yavaş yavaşlat hız sınır internet bant genişliği slow speed limit bandwidth throttle" },
  { id: "slow-one", tr: "Yalnızca bu indirmeyi yavaşlatmak", en: "Slow down only this download", keywords: "yavaş hız sınır tek indirme slow speed limit one download" },
  { id: "pause", tr: "Duraklatıp sonra sürdürmek", en: "Pause and resume later", keywords: "duraklat durdur sürdür devam pause resume stop continue" },
  { id: "changed", tr: "\"Dosya sunucuda değişmiş\" hatası", en: "\"The file changed on the server\" error", keywords: "değişmiş hata baştan yeniden changed error restart scratch" },
  { id: "parallel", tr: "Aynı anda kaç dosya insin", en: "How many files download at once", keywords: "aynı anda eşzamanlı paralel kuyruk at once parallel concurrent queue" },
  { id: "shutdown", tr: "Hepsi bitince bilgisayar kapansın", en: "Shut down the computer when everything is done", keywords: "bitince kapat uyut kapansın shut down sleep when done finish" },
  { id: "http", tr: "Şifresiz (http://) bir siteden indirmek", en: "Download from an unencrypted (http://) site", keywords: "http şifresiz güvensiz izin insecure unencrypted allow" },
  { id: "language", tr: "Dili değiştirmek", en: "Change the language", keywords: "dil türkçe ingilizce language english turkish" },
  { id: "clear", tr: "Bitenleri listeden temizlemek", en: "Clear finished downloads from the list", keywords: "biten temizle kaldır liste clear remove finished" },
  { id: "find", tr: "İnen dosyayı bulmak", en: "Find a downloaded file", keywords: "bul klasör dosya nerede finder find folder where" },
];

/** Tarifin bu dildeki başlığı (kılavuzdaki `###` ile aynı). */
export const recipeTitle = (r: Recipe) => (isEn() ? r.en : r.tr);
