import type { LatLngTuple } from './geo'

export interface HeatCell {
  lat: number
  lng: number
  /** Number of distinct rides passing through this cell. */
  rides: number
  /** `rides` normalised to 0–1 across the whole set. */
  intensity: number
}

export interface HeatmapOptions {
  /** Grid resolution in degrees. ~0.0045 ≈ 500m of latitude. */
  cellDeg?: number
  /** Cells below this ride count are dropped as noise. */
  minRides?: number
  /** Cap on returned cells, keeping the busiest. */
  limit?: number
}

const DEFAULTS: Required<HeatmapOptions> = {
  cellDeg: 0.0045,
  minRides: 1,
  limit: 600,
}

/**
 * Bins GPS tracks into a popularity grid.
 *
 * Each track contributes at most once per cell, so a rider parked for an hour
 * counts the same as one riding through — otherwise idle GPS noise would
 * outrank genuinely popular roads.
 */
export function buildHeatCells(tracks: LatLngTuple[][], options: HeatmapOptions = {}): HeatCell[] {
  const { cellDeg, minRides, limit } = { ...DEFAULTS, ...options }
  if (cellDeg <= 0) return []

  const counts = new Map<string, number>()

  for (const track of tracks) {
    if (track.length === 0) continue
    const seen = new Set<string>()
    for (const [lat, lng] of track) {
      if (!Number.isFinite(lat) || !Number.isFinite(lng)) continue
      const key = `${Math.floor(lat / cellDeg)}:${Math.floor(lng / cellDeg)}`
      seen.add(key)
    }
    for (const key of seen) counts.set(key, (counts.get(key) ?? 0) + 1)
  }

  if (counts.size === 0) return []

  let max = 0
  for (const n of counts.values()) if (n > max) max = n

  const cells: HeatCell[] = []
  for (const [key, rides] of counts) {
    if (rides < minRides) continue
    const [gy, gx] = key.split(':').map(Number)
    cells.push({
      lat: (gy + 0.5) * cellDeg,
      lng: (gx + 0.5) * cellDeg,
      rides,
      // Square-root curve: linear scaling makes everything but the single
      // busiest cell fade to invisible once one route dominates.
      intensity: max <= 1 ? 1 : Math.sqrt(rides / max),
    })
  }

  cells.sort((a, b) => b.rides - a.rides)
  return cells.slice(0, limit)
}

/** Blue → amber → red ramp, matched to the app's accent family. */
export function heatColor(intensity: number): string {
  const t = Math.max(0, Math.min(1, intensity))
  if (t < 0.5) {
    const k = t / 0.5
    return lerpHex('#2b6cb0', '#ffc107', k)
  }
  return lerpHex('#ffc107', '#ff453a', (t - 0.5) / 0.5)
}

function lerpHex(from: string, to: string, t: number): string {
  const a = parseInt(from.slice(1), 16)
  const b = parseInt(to.slice(1), 16)
  const ch = (shift: number) => {
    const av = (a >> shift) & 0xff
    const bv = (b >> shift) & 0xff
    return Math.round(av + (bv - av) * t)
  }
  return `rgb(${ch(16)}, ${ch(8)}, ${ch(0)})`
}
