import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";

/**
 * Tepside bellek (P01): gizli ana pencere bir süre sonra kapatılıp belleği geri verilir. Açık bir
 * pencere (diyalog) ya da yazılmış bir bağlantı varken kapatılmaz; kullanıcının girdisi kaybolmaz.
 * Her bileşen kendi payını bildirir, sayı sıfırdan çıkınca / sıfıra inince çekirdeğe yazılır.
 */
let holders = 0;
let reported = false;

function report() {
  const busy = holders > 0;
  if (busy === reported) return;
  reported = busy;
  invoke("set_ui_busy", { busy }).catch(() => {});
}

/** `active` doğruyken ana pencere park edilmez. */
export function useUiBusy(active = true) {
  useEffect(() => {
    if (!active) return;
    holders += 1;
    report();
    return () => {
      holders -= 1;
      report();
    };
  }, [active]);
}
