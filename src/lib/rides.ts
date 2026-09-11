import { apiFetch, getToken } from './api'
import type { RideSession, RideWaypoint, PrivateZone } from '../types'

/**
 * Grid resolution used to blank out sensitive areas, matching the finest rung
 * of the server's heatmap ladder.
 *
 * Cutting at a fixed radius from home is the obvious approach and the wrong
 * one: every uploaded track then ends on a circle of that radius, and a handful
 * of rides is enough to trilaterate the centre. Snapping the cut to a shared
 * lattice instead means the removed area is identical no matter where inside
 * the cell the rider actually lives.
 */
const PRIVACY_CELL_DEG = 0.002  // ~220m

export interface CommunityHeatCell {
  lat: number
  lng: number
  rides: number
}

const cellKey = (lat: number, lng: number) =>
  `${Math.floor(lat / PRIVACY_CELL_DEG)}:${Math.floor(lng / PRIVACY_CELL_DEG)}`

/** The cell containing each point, plus its eight neighbours. */
function blockedCells(points: { lat: number; lng: number }[]): Set<string> {
  const blocked = new Set<string>()
  for (const p of points) {
    const gy = Math.floor(p.lat / PRIVACY_CELL_DEG)
    const gx = Math.floor(p.lng / PRIVACY_CELL_DEG)
    for (let dy = -1; dy <= 1; dy++) {
      for (let dx = -1; dx <= 1; dx++) blocked.add(`${gy + dy}:${gx + dx}`)
    }
  }
  return blocked
}

/**
 * Drops waypoints that fall near a private zone or near where the ride began
 * and ended.
 *
 * A community heatmap aggregated from raw tracks converges on where riders
 * start and finish — their homes. Filtering the whole route rather than just
 * its ends matters: a rider who doubles back for a forgotten wallet would
 * otherwise upload points sitting directly on top of the place being hidden.
 */
export function trimPrivacyZones(
  route: RideWaypoint[],
  zones: PrivateZone[] = [],
): RideWaypoint[] {
  if (route.length < 3) return []

  const anchors = [...zones, route[0], route[route.length - 1]]
  const blocked = blockedCells(anchors)

  return route.filter(w => !blocked.has(cellKey(w.lat, w.lng)))
}

/** Replaces a geocoded label with the zone's own name when it falls inside one. */
function labelFor(
  point: RideWaypoint | undefined,
  fallback: string | undefined,
  zones: PrivateZone[],
): string | undefined {
  if (!point) return fallback
  const key = cellKey(point.lat, point.lng)
  const zone = zones.find(z => blockedCells([z]).has(key))
  return zone?.label ?? fallback
}

/**
 * Rides finished out of signal would otherwise exist only on the device — and a
 * motorcycle ride is a fairly good predictor of being out of signal. Payloads
 * are already trimmed, so nothing sensitive sits in the queue.
 */
const QUEUE_KEY = 'mototrack_ride_queue'
const MAX_QUEUED = 20

function readQueue(): unknown[] {
  try {
    const raw = JSON.parse(localStorage.getItem(QUEUE_KEY) ?? '[]')
    return Array.isArray(raw) ? raw : []
  } catch {
    return []
  }
}

function writeQueue(queue: unknown[]) {
  localStorage.setItem(QUEUE_KEY, JSON.stringify(queue.slice(-MAX_QUEUED)))
}

/** Drains queued rides oldest-first, keeping any that still fail. */
export async function flushRideQueue(): Promise<void> {
  if (!getToken()) return
  const queue = readQueue()
  if (queue.length === 0) return

  const stillFailing: unknown[] = []
  for (const body of queue) {
    try {
      await apiFetch<{ id: string }>('/rides', { method: 'POST', body: JSON.stringify(body) })
    } catch {
      stillFailing.push(body)
    }
  }
  writeQueue(stillFailing)
}

export async function saveRideToApi(
  session: RideSession,
  zones: PrivateZone[] = [],
): Promise<string | null> {
  if (!getToken()) return null

  const route = trimPrivacyZones(session.route, zones).map(w => ({
    lat: w.lat,
    lng: w.lng,
    speed: w.speed,
    heading: w.heading,
    timestamp: w.timestamp,
  }))

  const body = {
    bikeName: session.bikeName,
    startTime: session.startTime,
    endTime: session.endTime,
    durationMs: session.durationMs,
    distanceKm: session.distanceKm,
    maxSpeedKmh: session.maxSpeedKmh,
    avgSpeedKmh: session.avgSpeedKmh,
    startLocation: labelFor(session.route[0], session.startLocation, zones),
    endLocation: labelFor(session.route[session.route.length - 1], session.endLocation, zones),
    route,
  }

  await flushRideQueue()

  try {
    const { id } = await apiFetch<{ id: string }>('/rides', {
      method: 'POST',
      body: JSON.stringify(body),
    })
    return id
  } catch (err) {
    writeQueue([...readQueue(), body])
    throw err
  }
}

export async function fetchShareRides(): Promise<boolean> {
  if (!getToken()) return false
  const { shareRides } = await apiFetch<{ shareRides: boolean }>('/profile/privacy')
  return shareRides
}

export async function setShareRidesOnApi(shareRides: boolean): Promise<void> {
  if (!getToken()) return
  await apiFetch<void>('/profile/privacy', {
    method: 'PATCH',
    body: JSON.stringify({ shareRides }),
  })
}

export interface CommunityHeatmap {
  /** Grid resolution the server chose for this viewport, in degrees. */
  cell: number
  cells: CommunityHeatCell[]
}

export async function fetchCommunityHeatmap(bounds: {
  minLat: number
  minLng: number
  maxLat: number
  maxLng: number
}): Promise<CommunityHeatmap> {
  if (!getToken()) return { cell: PRIVACY_CELL_DEG, cells: [] }
  const params = new URLSearchParams({
    minLat: String(bounds.minLat),
    minLng: String(bounds.minLng),
    maxLat: String(bounds.maxLat),
    maxLng: String(bounds.maxLng),
  })
  return apiFetch<CommunityHeatmap>(`/rides/heatmap?${params}`)
}
