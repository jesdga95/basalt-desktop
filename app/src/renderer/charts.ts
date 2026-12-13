// The engine page's two canvases: a rate's area chart and the experts honeycomb.

function fit(cv: HTMLCanvasElement): { g: CanvasRenderingContext2D; W: number; H: number } {
  const dpr = Math.min(2, devicePixelRatio || 1), W = cv.clientWidth, H = cv.clientHeight;
  if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) { cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr); }
  const g = cv.getContext("2d") as CanvasRenderingContext2D;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, W, H);
  return { g, W, H };
}

/** A rate over the last minute: a line over a filled area, the top of the scale in the corner. */
export function area(cv: HTMLCanvasElement, values: (number | null)[], ember: boolean): void {
  const { g, W, H } = fit(cv);
  const v = values.map((x) => (typeof x === "number" && x > 0 ? x : 0));
  const peak = Math.max(0, ...v), top = niceTop(Math.max(1, peak));
  const pad = 16, h = H - pad;
  g.font = "400 10.5px 'Geist Mono', monospace";
  g.fillStyle = "#7E8993"; g.textAlign = "right";
  if (peak > 0) g.fillText(top >= 1000 ? `${top / 1000}K` : String(top), W, 10);
  g.strokeStyle = "#14191E"; g.lineWidth = 1;
  g.beginPath(); g.moveTo(0, H - 0.5); g.lineTo(W, H - 0.5); g.stroke();
  if (v.length < 2) return;
  const cw = W - 34, step = cw / (v.length - 1);
  const y = (x: number) => pad + h - (x / top) * (h - 2);
  g.beginPath();
  v.forEach((x, i) => (i ? g.lineTo(i * step, y(x)) : g.moveTo(0, y(x))));
  g.lineTo((v.length - 1) * step, H); g.lineTo(0, H); g.closePath();
  g.fillStyle = ember ? "rgba(242,102,43,.16)" : "rgba(154,164,173,.07)"; g.fill();
  g.beginPath();
  v.forEach((x, i) => (i ? g.lineTo(i * step, y(x)) : g.moveTo(0, y(x))));
  g.strokeStyle = ember ? "#F2662B" : "#9AA4AD"; g.lineWidth = 1.4; g.lineJoin = "round"; g.stroke();
}

function niceTop(m: number): number {
  const p = 10 ** Math.floor(Math.log10(m)), f = m / p;
  return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 4 ? 4 : f <= 6 ? 6 : 10) * p;
}

/** The engine's experts map: `tier[i]` is a cell's home (0 VRAM, 1 peer card, 2 RAM, 3 SSD), `recent[i]` its fading count
 * of lookups. A cell is its tier's colour, lifted by how busy it was against the typical cell. */
export interface ExpertMap { kind?: string; total: number; tier: number[]; recent: number[]; routed?: number[] }

const TIER_RGB: [number, number, number][] = [[194, 202, 208], [154, 134, 224], [94, 106, 117], [233, 195, 65]];

export function honeycomb(cv: HTMLCanvasElement, map: ExpertMap | null, split: number[] | null): void {
  const { g, W, H } = fit(cv);
  // without a map the cells show the last request's tier split instead, as the console does
  const n = map ? map.tier.length : 640;
  const R = Math.max(3.2, Math.sqrt((W * H) / (n * 2.6)));
  const w = Math.sqrt(3) * R, rowH = 1.5 * R;
  const cols = Math.max(1, Math.floor((W - w / 2) / w)), rows = Math.ceil(n / cols);
  const rH = Math.min(rowH, (H - 2 * R) / Math.max(1, rows - 1));
  const tierOf = (i: number): number => {
    if (map) return map.tier[i] ?? 2;
    if (!split) return -1;
    let acc = 0;
    const f = i / n;
    for (let t = 0; t < split.length; t++) { acc += split[t]; if (f < acc) return t; }
    return split.length - 1;
  };
  const rec = map?.recent || [];
  const med = [...rec].sort((a, b) => a - b)[rec.length >> 1] || 1;
  for (let i = 0; i < n; i++) {
    const r = Math.floor(i / cols), c = i % cols;
    const x = w / 2 + c * w + (r % 2 ? w / 2 : 0), yy = R + r * rH;
    if (yy > H) break;
    const t = tierOf(i);
    const base = t < 0 ? [40, 48, 56] : TIER_RGB[t] || TIER_RGB[2];
    const lift = map ? 0.14 + 0.26 * (1 - Math.exp(-(rec[i] || 0) / med / 6)) : t < 0 ? 1 : 0.32;
    const hot = map?.routed && map.routed[i] > 0 ? Math.min(1, map.routed[i] / (med * 4 + 1)) : 0;
    g.beginPath();
    for (let k = 0; k < 6; k++) {
      const a = (Math.PI / 3) * k - Math.PI / 2, px = x + Math.cos(a) * (R - 1), py = yy + Math.sin(a) * (R - 1);
      if (k) g.lineTo(px, py); else g.moveTo(px, py);
    }
    g.closePath();
    const bg = [9, 11, 13];
    const col = base.map((v, k) => Math.round(bg[k] + (v - bg[k]) * lift));
    g.fillStyle = hot > 0.15 ? `rgb(${Math.round(242 * hot + col[0] * (1 - hot))},${Math.round(102 * hot + col[1] * (1 - hot))},${Math.round(43 * hot + col[2] * (1 - hot))})` : `rgb(${col.join(",")})`;
    g.fill();
  }
}
