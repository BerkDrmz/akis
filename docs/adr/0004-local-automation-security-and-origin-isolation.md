# ADR 0004: Yerel Otomasyon Güvenliği (`Origin` 403, Kapsamlı Jetonlar, RFC 6455 WS, LAN Uzaktan Erişim)

- **Durum:** Kabul edildi
- **Bağlam:** Yerel HTTP/RPC/WebSocket sunucuları tarayıcı tabanlı CSRF ve DNS-rebinding saldırılarının birincil hedefidir.
- **Karar:**
  - Tüm otomasyon sunucuları (REST `/api/v1`, OpenAPI 3.1.0, RFC 6455 WebSocket `/api/v1/ws`, MCP `/mcp`, aria2 JSON-RPC, VLC/mpv torrent akışı) varsayılan kapalıdır ve yalnızca `127.0.0.1` üzerinde dinler.
  - `Origin` başlığı taşıyan her istek anında `403 Forbidden` ile reddedilir.
  - API jetonları `Read` / `Write` / `Admin` kapsamlarını destekler (`Read` yalnızca listeleme ve WebSocket olay akışı; `Write` ekleme/duraklatma; `Admin` silme/kaldırma).
  - Uzaktan kontrol (`remote.rs`) açıldığında yalnızca LAN IP'lerini (`is_lan_ip`) kabul eder, tek kullanımlık 6 haneli kod + parmak izi ile eşleşir ve eşleşme iptalinde bir sonraki istekte `401` döner.
- **Sonuçlar:** Tarayıcıdaki zararlı bir sekme hiçbir yerel Akış ucunu tetikleyemez; otomasyon istemcileri en az ayrıcalıkla (`Read`/`Write`) çalışabilir.
