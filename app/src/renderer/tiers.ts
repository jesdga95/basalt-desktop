// The expert tiers of the last request, as the console's legend reckons them (the engine page draws them).
import type { StateFrame } from "./store";

const ok = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
const okp = (v: unknown): v is number => ok(v) && v > 0;

/** The expert tiers of the last request in percent, as the console's legend reckons them; null for a dense model. */
export function tiers(M: StateFrame): { vram: number; peer: number | null; cpu: number; ssd: number | null } | null {
  const eng = M.engine || {}, r = (M.requests || [])[0];
  if (M.experts_map?.kind === "weights") return null;
  const resident = !eng.spill && okp(eng.expert_slots) && okp(eng.expert_total) && eng.expert_slots >= eng.expert_total;
  const peer = r && ok(r.pcie_share) ? r.pcie_share : null, hit = resident ? 1 : r && ok(r.hit_rate) ? r.hit_rate : null;
  if (hit == null) return null;
  const ssd = eng.spill && r && ok(r.ssd_share) ? r.ssd_share : 0;
  return { vram: hit * (1 - (peer || 0)) * 100, peer: peer == null ? null : peer * 100, cpu: Math.max(0, (1 - hit) * (1 - (peer || 0)) - ssd) * 100, ssd: eng.spill ? ssd * 100 : null };
}
