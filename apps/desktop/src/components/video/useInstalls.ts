import { useEffect, useState } from "react";
import { engine, type ToolInstall } from "@/lib/engine";

/** Süren araç kurulumları. Pencere kapanıp açılsa da sekme değişse de çekirdekten okunur. */
export function useInstalls(onDone: () => void): ToolInstall[] {
  const [list, setList] = useState<ToolInstall[]>([]);
  useEffect(() => {
    let last = "[]";
    let kinds: string[] = [];
    const tick = () =>
      void engine.toolsInstalling().then(
        (now) => {
          const text = JSON.stringify(now);
          if (text === last) return;
          last = text;
          setList(now);
          const next = now.map((x) => x.kind as string);
          if (kinds.some((k) => !next.includes(k))) onDone();
          kinds = next;
        },
        () => {},
      );
    tick();
    const id = window.setInterval(tick, 400);
    return () => window.clearInterval(id);
  }, [onDone]);
  return list;
}

/** "%42"; toplam bilinmiyorsa ya da dosya indi ve denetleniyorsa boş. */
export function percent(x: ToolInstall | undefined): number | null {
  return x?.total && x.done < x.total ? Math.floor((x.done / x.total) * 100) : null;
}
