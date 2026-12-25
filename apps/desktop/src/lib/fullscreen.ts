import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

const isMac = navigator.platform.includes("Mac");

/** Tam ekranda mı: macOS'ta pencere düğmeleri orada gizlenir, yerleri boş kalmasın. */
export function useFullscreen(): boolean {
  const [full, setFull] = useState(false);
  useEffect(() => {
    if (!isMac) return;
    const w = getCurrentWindow();
    const read = () => void w.isFullscreen().then(setFull, () => {});
    read();
    const off = w.onResized(read);
    return () => void off.then((f) => f(), () => {});
  }, []);
  return full;
}
