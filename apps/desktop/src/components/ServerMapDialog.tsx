import { useEffect, useMemo, useRef, useState } from "react";
import { Globe, Pause, Play, RotateCcw } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { engine, type Record as DownloadRecord, type ServerLocation } from "@/lib/engine";
import { t } from "@/lib/i18n";

/** ISO-2 ülke kodları için yaklaşık merkez enlem/boylam koordinatları (sunucu haritası #34). */
const COUNTRY_COORDS: Record<string, [number, number]> = {
  TR: [39.9, 32.8],
  US: [39.0, -98.5],
  CA: [56.1, -106.3],
  GB: [54.0, -2.0],
  IE: [53.3, -6.2],
  DE: [50.1, 8.7],
  NL: [52.4, 4.9],
  FR: [48.9, 2.3],
  ES: [40.4, -3.7],
  IT: [41.9, 12.5],
  CH: [46.8, 8.2],
  SE: [59.3, 18.1],
  FI: [60.2, 24.9],
  NO: [59.9, 10.7],
  PL: [52.2, 21.0],
  RU: [55.8, 37.6],
  UA: [50.4, 30.5],
  JP: [35.7, 139.7],
  KR: [37.6, 127.0],
  SG: [1.35, 103.8],
  HK: [22.3, 114.2],
  TW: [25.0, 121.5],
  CN: [35.0, 105.0],
  IN: [20.6, 78.9],
  AU: [-33.9, 151.2],
  BR: [-23.5, -46.6],
  AR: [-34.6, -58.4],
  MX: [19.4, -99.1],
  ZA: [-26.2, 28.0],
  AE: [25.2, 55.3],
};

/** Basitleştirilmiş kıta siluetleri (3D küre arka planı — sıfır dış harita bağımlılığı). */
const CONTINENTS: [number, number][][] = [
  // Avrupa
  [[36, -9], [43, -9], [48, -5], [51, 2], [58, 5], [70, 28], [60, 42], [47, 40], [41, 29], [38, 24], [40, 15], [43, 5], [36, -5]],
  // Afrika
  [[35, -6], [37, 10], [31, 32], [12, 44], [-10, 40], [-34, 20], [-20, 12], [5, -8], [15, -17], [30, -10]],
  // Asya
  [[41, 29], [55, 45], [70, 65], [72, 130], [60, 165], [40, 142], [22, 115], [1, 104], [8, 77], [25, 62], [30, 48], [36, 36]],
  // Kuzey Amerika
  [[70, -165], [70, -85], [52, -55], [40, -73], [25, -80], [18, -90], [10, -83], [24, -110], [48, -125], [60, -150]],
  // Güney Amerika
  [[10, -75], [5, -52], [-8, -35], [-23, -43], [-54, -68], [-40, -73], [-18, -71], [0, -80]],
  // Avustralya
  [[-12, 130], [-18, 146], [-38, 148], [-35, 115], [-20, 118]],
];

type NodePoint = {
  id: number;
  name: string;
  status: DownloadRecord["status"];
  loc: ServerLocation;
  lat: number;
  lon: number;
};

const DEG = Math.PI / 180;
const HOME: [number, number] = [41.0, 29.0]; // İstanbul referans noktası

function project3d(lat: number, lon: number, yaw: number, pitch: number): [number, number, number] {
  const phi = lat * DEG;
  const lam = lon * DEG + yaw;
  const x = Math.cos(phi) * Math.sin(lam);
  const y = Math.sin(phi);
  const z = Math.cos(phi) * Math.cos(lam);
  const cp = Math.cos(pitch);
  const sp = Math.sin(pitch);
  const y2 = y * cp - z * sp;
  const z2 = y * sp + z * cp;
  return [x, -y2, z2];
}

function statusColor(s: DownloadRecord["status"]): string {
  switch (s) {
    case "running":
      return "#10b981";
    case "done":
      return "#3b82f6";
    case "failed":
      return "#f43f5e";
    case "paused":
      return "#f59e0b";
    default:
      return "#94a3b8";
  }
}

/**
 * İsteğe bağlı, `React.lazy` ile tembel yüklenen etkileşimli 3D sunucu haritası (§13 #34).
 */
export default function ServerMapDialog({
  items,
  onClose,
}: {
  items: DownloadRecord[];
  onClose: () => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [nodes, setNodes] = useState<NodePoint[]>([]);
  const [loading, setLoading] = useState(true);
  const [spinning, setSpinning] = useState(
    () => typeof window !== "undefined" && !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
  );
  const [selected, setSelected] = useState<NodePoint | null>(null);
  const rotRef = useRef({ yaw: -0.45, pitch: 0.35 });
  const dragRef = useRef<{ x: number; y: number; yaw: number; pitch: number } | null>(null);

  const sample = useMemo(() => {
    const seen = new Set<string>();
    const out: DownloadRecord[] = [];
    for (const r of items) {
      if (out.length >= 28) break;
      try {
        const h = new URL(r.url).host;
        if (!seen.has(h)) {
          seen.add(h);
          out.push(r);
        }
      } catch {
        // Geçersiz URL atlanır.
      }
    }
    return out;
  }, [items]);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    Promise.all(
      sample.map(async (rec) => {
        try {
          const loc = await engine.serverLocation(rec.id);
          const cc = (loc.country ?? "").toUpperCase();
          const coords = COUNTRY_COORDS[cc] ?? (loc.distance === "local" ? HOME : [48.5, 9.0]);
          return {
            id: rec.id,
            name: rec.name ?? loc.host,
            status: rec.status,
            loc,
            lat: coords[0],
            lon: coords[1],
          } satisfies NodePoint;
        } catch {
          return null;
        }
      }),
    ).then((list) => {
      if (!alive) return;
      const valid = list.filter((x): x is NodePoint => x !== null);
      setNodes(valid);
      setSelected(valid[0] ?? null);
      setLoading(false);
    });
    return () => {
      alive = false;
    };
  }, [sample]);

  useEffect(() => {
    let raf = 0;
    const draw = () => {
      const canvas = canvasRef.current;
      if (canvas) {
        const dpr = window.devicePixelRatio || 1;
        const w = canvas.clientWidth;
        const h = canvas.clientHeight;
        if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
          canvas.width = Math.round(w * dpr);
          canvas.height = Math.round(h * dpr);
        }
        const ctx = canvas.getContext("2d");
        if (ctx) {
          ctx.save();
          ctx.scale(dpr, dpr);
          ctx.clearRect(0, 0, w, h);
          const cx = w / 2;
          const cy = h / 2;
          const R = Math.min(w, h) * 0.41;
          const { yaw, pitch } = rotRef.current;

          // Küre gövdesi ve atmosfer parlaması.
          const grad = ctx.createRadialGradient(cx - R * 0.3, cy - R * 0.3, R * 0.1, cx, cy, R);
          grad.addColorStop(0, "rgba(59,130,246,0.18)");
          grad.addColorStop(1, "rgba(15,23,42,0.55)");
          ctx.beginPath();
          ctx.arc(cx, cy, R, 0, Math.PI * 2);
          ctx.fillStyle = grad;
          ctx.fill();
          ctx.strokeStyle = "rgba(148,163,184,0.35)";
          ctx.lineWidth = 1.2;
          ctx.stroke();

          // Enlem & boylam ağı.
          ctx.strokeStyle = "rgba(148,163,184,0.14)";
          ctx.lineWidth = 0.8;
          for (let lat = -60; lat <= 60; lat += 30) {
            ctx.beginPath();
            let started = false;
            for (let lon = -180; lon <= 180; lon += 6) {
              const [x, y, z] = project3d(lat, lon, yaw, pitch);
              if (z >= 0) {
                const px = cx + x * R;
                const py = cy + y * R;
                if (!started) ctx.moveTo(px, py);
                else ctx.lineTo(px, py);
                started = true;
              } else {
                started = false;
              }
            }
            ctx.stroke();
          }
          for (let lon = -180; lon < 180; lon += 30) {
            ctx.beginPath();
            let started = false;
            for (let lat = -84; lat <= 84; lat += 6) {
              const [x, y, z] = project3d(lat, lon, yaw, pitch);
              if (z >= 0) {
                const px = cx + x * R;
                const py = cy + y * R;
                if (!started) ctx.moveTo(px, py);
                else ctx.lineTo(px, py);
                started = true;
              } else {
                started = false;
              }
            }
            ctx.stroke();
          }

          // Kıta siluetleri.
          ctx.fillStyle = "rgba(148,163,184,0.22)";
          ctx.strokeStyle = "rgba(148,163,184,0.35)";
          ctx.lineWidth = 0.9;
          for (const poly of CONTINENTS) {
            ctx.beginPath();
            let vis = 0;
            poly.forEach(([la, lo], i) => {
              const [x, y, z] = project3d(la, lo, yaw, pitch);
              if (z > -0.15) vis++;
              const px = cx + x * R;
              const py = cy + y * R;
              if (i === 0) ctx.moveTo(px, py);
              else ctx.lineTo(px, py);
            });
            ctx.closePath();
            if (vis >= 3) {
              ctx.fill();
              ctx.stroke();
            }
          }

          // Sunucu bağlantı yayları (büyük daire interpolasyonu).
          for (const n of nodes) {
            const col = statusColor(n.status);
            ctx.beginPath();
            let started = false;
            const steps = 24;
            for (let i = 0; i <= steps; i++) {
              const frac = i / steps;
              const la = HOME[0] + (n.lat - HOME[0]) * frac;
              const lo = HOME[1] + (n.lon - HOME[1]) * frac;
              const lift = 1 + Math.sin(frac * Math.PI) * 0.14;
              const [x, y, z] = project3d(la, lo, yaw, pitch);
              if (z >= -0.05) {
                const px = cx + x * R * lift;
                const py = cy + y * R * lift;
                if (!started) ctx.moveTo(px, py);
                else ctx.lineTo(px, py);
                started = true;
              } else {
                started = false;
              }
            }
            ctx.strokeStyle = col;
            ctx.lineWidth = selected?.id === n.id ? 2.2 : 1.3;
            ctx.stroke();

            const [nx, ny, nz] = project3d(n.lat, n.lon, yaw, pitch);
            if (nz >= 0) {
              ctx.beginPath();
              ctx.arc(cx + nx * R, cy + ny * R, selected?.id === n.id ? 5.5 : 3.8, 0, Math.PI * 2);
              ctx.fillStyle = col;
              ctx.fill();
            }
          }
          ctx.restore();
        }
      }
      if (spinning && !dragRef.current) {
        rotRef.current.yaw += 0.004;
      }
      raf = requestAnimationFrame(draw);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [nodes, spinning, selected]);

  return (
    <Dialog title={t("Sunucu haritası (3D)", "Server map (3D)")} onClose={onClose} className="max-w-3xl">
      <div className="grid gap-3 text-xs">
        <div className="flex items-center justify-between gap-2">
          <p className="flex items-center gap-1.5 text-muted-foreground">
            <Globe className="size-3.5" aria-hidden />
            {t(
              "Küreyi sürükleyerek döndürün. Harita yalnızca bu pencere açıldığında tembel yüklenir.",
              "Drag to rotate the globe. Loaded lazily only when opened.",
            )}
          </p>
          <div className="flex items-center gap-1.5">
            <Button type="button" variant="secondary" size="sm" onClick={() => setSpinning((s) => !s)}>
              {spinning ? <Pause className="size-3.5" aria-hidden /> : <Play className="size-3.5" aria-hidden />}
              {spinning ? t("Durdur", "Pause") : t("Döndür", "Spin")}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => {
                rotRef.current = { yaw: -0.45, pitch: 0.35 };
              }}
            >
              <RotateCcw className="size-3.5" aria-hidden />
            </Button>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-[1fr_220px]">
          <canvas
            ref={canvasRef}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              dragRef.current = {
                x: e.clientX,
                y: e.clientY,
                yaw: rotRef.current.yaw,
                pitch: rotRef.current.pitch,
              };
            }}
            onPointerMove={(e) => {
              if (!dragRef.current) return;
              rotRef.current.yaw = dragRef.current.yaw + (e.clientX - dragRef.current.x) * 0.008;
              rotRef.current.pitch = Math.max(
                -1.2,
                Math.min(1.2, dragRef.current.pitch + (e.clientY - dragRef.current.y) * 0.008),
              );
            }}
            onPointerUp={() => {
              dragRef.current = null;
            }}
            className="h-[320px] w-full cursor-grab rounded-xl border border-border bg-slate-950/85 active:cursor-grabbing"
          />

          <div className="flex max-h-[320px] flex-col gap-1.5 overflow-y-auto pr-1">
            {loading && <p className="text-muted-foreground">{t("Sunucular çözümleniyor…", "Resolving servers…")}</p>}
            {!loading && nodes.length === 0 && (
              <p className="text-muted-foreground">
                {t("Haritada gösterilecek indirme sunucusu yok.", "No download servers to display yet.")}
              </p>
            )}
            {nodes.map((n) => (
              <button
                key={n.id}
                type="button"
                onClick={() => {
                  setSelected(n);
                  rotRef.current = { yaw: -(n.lon * DEG), pitch: n.lat * DEG * 0.6 };
                }}
                className={`rounded-md border px-2.5 py-2 text-left transition-colors ${
                  selected?.id === n.id ? "border-primary bg-primary/10" : "border-border hover:bg-muted/60"
                }`}
              >
                <div className="flex items-center justify-between gap-1 font-medium">
                  <span className="truncate">{n.loc.host}</span>
                  <span className="shrink-0 font-mono text-[10px] text-muted-foreground">
                    {n.loc.country ?? "—"}
                  </span>
                </div>
                <div className="mt-0.5 text-[11px] text-muted-foreground">
                  {n.loc.cdn ? `${n.loc.cdn} · ` : ""}
                  {n.loc.rtt_ms !== null ? `${n.loc.rtt_ms} ms` : n.loc.ip ?? "—"}
                </div>
              </button>
            ))}
          </div>
        </div>
      </div>
    </Dialog>
  );
}
