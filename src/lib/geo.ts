export type LatLngTuple = [number, number]

const R_EARTH = 6371000
const toRad = (d: number) => (d * Math.PI) / 180
const toDeg = (r: number) => (r * 180) / Math.PI

export function haversineMeters(a: LatLngTuple, b: LatLngTuple): number {
  const dLat = toRad(b[0] - a[0])
  const dLon = toRad(b[1] - a[1])
  const x =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(toRad(a[0])) * Math.cos(toRad(b[0])) * Math.sin(dLon / 2) ** 2
  return R_EARTH * 2 * Math.atan2(Math.sqrt(x), Math.sqrt(1 - x))
}

/** Initial great-circle bearing from a to b, in degrees clockwise from north. */
export function bearingDeg(a: LatLngTuple, b: LatLngTuple): number {
  const dLon = toRad(b[1] - a[1])
  const lat1 = toRad(a[0])
  const lat2 = toRad(b[0])
  const y = Math.sin(dLon) * Math.cos(lat2)
  const x = Math.cos(lat1) * Math.sin(lat2) - Math.sin(lat1) * Math.cos(lat2) * Math.cos(dLon)
  return (toDeg(Math.atan2(y, x)) + 360) % 360
}

/** Shortest signed difference between two bearings, in (-180, 180]. */
export function bearingDelta(from: number, to: number): number {
  return ((to - from + 540) % 360) - 180
}

/**
 * Smooths heading across the 0/360 wrap. Without this the map spins the long
 * way round whenever a rider crosses due north.
 */
export function smoothBearing(prev: number, next: number, factor = 0.25): number {
  return (prev + bearingDelta(prev, next) * factor + 360) % 360
}

export function totalDistanceMeters(route: LatLngTuple[]): number {
  let sum = 0
  for (let i = 1; i < route.length; i++) sum += haversineMeters(route[i - 1], route[i])
  return sum
}

/** Distance from route start to each vertex. Index-aligned with `route`. */
export function cumulativeDistances(route: LatLngTuple[]): number[] {
  const out = new Array<number>(route.length)
  out[0] = 0
  for (let i = 1; i < route.length; i++) {
    out[i] = out[i - 1] + haversineMeters(route[i - 1], route[i])
  }
  return out
}

export interface SnapResult {
  /** Index of the vertex at or before the snapped point. */
  index: number
  /** Perpendicular distance from the position to the route, in metres. */
  offsetMeters: number
  /** Distance travelled along the route to reach the snapped point. */
  alongMeters: number
  point: LatLngTuple
}

/**
 * Projects a position onto the nearest segment of a route.
 *
 * Drives both route progress and off-route detection, replacing the previous
 * approach of inferring progress from elapsed time — which drew a rider as
 * "arrived" after 30 minutes regardless of where they actually were.
 */
export function snapToRoute(pos: LatLngTuple, route: LatLngTuple[], cumulative?: number[]): SnapResult | null {
  if (route.length === 0) return null
  if (route.length === 1) {
    return { index: 0, offsetMeters: haversineMeters(pos, route[0]), alongMeters: 0, point: route[0] }
  }

  const cum = cumulative ?? cumulativeDistances(route)
  // Equirectangular projection is accurate enough over single segments and far
  // cheaper than haversine inside this loop, which runs on every GPS fix.
  const latScale = Math.cos(toRad(pos[0]))
  const project = (p: LatLngTuple): [number, number] => [p[1] * latScale, p[0]]
  const [px, py] = project(pos)

  let best: SnapResult | null = null

  for (let i = 0; i < route.length - 1; i++) {
    const [ax, ay] = project(route[i])
    const [bx, by] = project(route[i + 1])
    const dx = bx - ax
    const dy = by - ay
    const lenSq = dx * dx + dy * dy

    const t = lenSq === 0 ? 0 : Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lenSq))
    const snapped: LatLngTuple = [
      route[i][0] + (route[i + 1][0] - route[i][0]) * t,
      route[i][1] + (route[i + 1][1] - route[i][1]) * t,
    ]
    const offset = haversineMeters(pos, snapped)

    if (!best || offset < best.offsetMeters) {
      const segLen = cum[i + 1] - cum[i]
      best = { index: i, offsetMeters: offset, alongMeters: cum[i] + segLen * t, point: snapped }
    }
  }

  return best
}
