import { Router } from 'express'
import { pool } from '../db/pool.js'
import { requireAuth, type AuthedRequest } from '../middleware/auth.js'

export const ridesRouter = Router()

// The grid must never depend on values the caller picks freely. If a client
// could choose an arbitrary cell size, or have its raw viewport used as the
// aggregation window, it could vary them across requests and difference the
// results to isolate a single rider well below the intended resolution. So the
// cell always comes from this fixed ladder and the bbox is snapped onto that
// cell's global grid before anything is counted.
const CELL_LADDER = [0.002, 0.0045, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1] as const
const MAX_CELLS = 2000

// A cell is only returned once this many distinct riders have passed through
// it. Without it an aggregate heatmap still exposes where a single rider lives.
const MIN_RIDERS_PER_CELL = 3

// One rider's daily commute would otherwise dominate a cell's intensity even
// with the k-gate satisfied, turning "popular road" into "someone lives here".
const MAX_RIDES_PER_USER_PER_CELL = 5

/** Coarsest-to-finest: the finest cell that keeps the viewport under the cap. */
function cellForSpan(latSpan: number, lngSpan: number): number {
  for (const cell of CELL_LADDER) {
    if ((latSpan / cell) * (lngSpan / cell) <= MAX_CELLS) return cell
  }
  return CELL_LADDER[CELL_LADDER.length - 1]
}

const MAX_WAYPOINTS = 20_000

interface WaypointInput {
  lat: number
  lng: number
  speed?: number
  heading?: number
  timestamp?: number
}

function isFiniteLatLng(lat: unknown, lng: unknown): boolean {
  return (
    typeof lat === 'number' && Number.isFinite(lat) && lat >= -90 && lat <= 90 &&
    typeof lng === 'number' && Number.isFinite(lng) && lng >= -180 && lng <= 180
  )
}

// ─── Save a completed ride ───────────────────────────────────────────────────

ridesRouter.post('/', requireAuth, async (req: AuthedRequest, res) => {
  const {
    bikeName, startTime, endTime, durationMs,
    distanceKm, maxSpeedKmh, avgSpeedKmh,
    startLocation, endLocation, route,
  } = req.body ?? {}

  if (!startTime) return res.status(400).json({ error: 'startTime is required' })

  const waypoints: WaypointInput[] = Array.isArray(route)
    ? route.filter(w => w && isFiniteLatLng(w.lat, w.lng)).slice(0, MAX_WAYPOINTS)
    : []

  const client = await pool.connect()
  try {
    await client.query('begin')

    const { rows } = await client.query(
      `insert into rides
         (user_id, bike_name, started_at, ended_at, duration_ms,
          distance_km, max_speed_kmh, avg_speed_kmh, start_location, end_location)
       values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
       returning id`,
      [
        req.userId,
        bikeName ?? null,
        new Date(startTime),
        endTime ? new Date(endTime) : null,
        Number.isFinite(durationMs) ? durationMs : null,
        Number.isFinite(distanceKm) ? distanceKm : 0,
        Number.isFinite(maxSpeedKmh) ? Math.round(maxSpeedKmh) : 0,
        Number.isFinite(avgSpeedKmh) ? Math.round(avgSpeedKmh) : 0,
        startLocation ?? null,
        endLocation ?? null,
      ]
    )
    const rideId = rows[0].id

    if (waypoints.length > 0) {
      await client.query(
        `insert into ride_waypoints (ride_id, seq, lat, lng, speed_kmh, heading, recorded_at)
         select $1, s.seq, s.lat, s.lng, s.speed, s.heading, s.rec
           from unnest($2::int[], $3::float8[], $4::float8[], $5::int[], $6::int[], $7::timestamptz[])
             as s(seq, lat, lng, speed, heading, rec)`,
        [
          rideId,
          waypoints.map((_, i) => i),
          waypoints.map(w => w.lat),
          waypoints.map(w => w.lng),
          waypoints.map(w => (Number.isFinite(w.speed) ? Math.round(w.speed as number) : null)),
          waypoints.map(w => (Number.isFinite(w.heading) ? Math.round(w.heading as number) : null)),
          waypoints.map(w => (w.timestamp ? new Date(w.timestamp) : null)),
        ]
      )
    }

    await client.query('commit')
    res.status(201).json({ id: rideId })
  } catch (err) {
    await client.query('rollback')
    console.error('ride insert failed', err)
    res.status(500).json({ error: 'Failed to save ride' })
  } finally {
    client.release()
  }
})

// ─── Community heatmap ───────────────────────────────────────────────────────

ridesRouter.get('/heatmap', requireAuth, async (req: AuthedRequest, res) => {
  const rawMinLat = Number(req.query.minLat)
  const rawMinLng = Number(req.query.minLng)
  const rawMaxLat = Number(req.query.maxLat)
  const rawMaxLng = Number(req.query.maxLng)

  if (![rawMinLat, rawMinLng, rawMaxLat, rawMaxLng].every(Number.isFinite)) {
    return res.status(400).json({ error: 'bbox is required' })
  }
  if (rawMinLat >= rawMaxLat || rawMinLng >= rawMaxLng) {
    return res.status(400).json({ error: 'invalid bbox' })
  }

  const minLat = Math.max(rawMinLat, -90)
  const maxLat = Math.min(rawMaxLat, 90)
  const minLng = Math.max(rawMinLng, -180)
  const maxLng = Math.min(rawMaxLng, 180)

  // Snapping outward means every cell touching the viewport is counted over its
  // full extent, so panning or zooming can change which cells come back but
  // never the rider count within one.
  const cell = cellForSpan(maxLat - minLat, maxLng - minLng)
  const qMinLat = Math.floor(minLat / cell) * cell
  const qMaxLat = Math.ceil(maxLat / cell) * cell
  const qMinLng = Math.floor(minLng / cell) * cell
  const qMaxLng = Math.ceil(maxLng / cell) * cell

  try {
    // Half-open bounds: a waypoint exactly on the upper edge belongs to the
    // next cell up, which sits outside the window and would be undercounted.
    const { rows } = await pool.query(
      `with per_user as (
         select
           floor(w.lat / $1) * $1 as gy,
           floor(w.lng / $1) * $1 as gx,
           r.user_id,
           count(distinct w.ride_id) as rides
         from ride_waypoints w
         join rides r    on r.id = w.ride_id
         join profiles p on p.id = r.user_id
         where p.share_rides
           and w.lat >= $2 and w.lat < $3
           and w.lng >= $4 and w.lng < $5
         group by 1, 2, 3
       )
       select
         gy + $1 / 2 as lat,
         gx + $1 / 2 as lng,
         sum(least(rides, $6)) as rides
       from per_user
       group by gy, gx
       having count(*) >= $7
       order by rides desc
       limit $8`,
      [
        cell, qMinLat, qMaxLat, qMinLng, qMaxLng,
        MAX_RIDES_PER_USER_PER_CELL, MIN_RIDERS_PER_CELL, MAX_CELLS,
      ]
    )

    res.json({
      cell,
      cells: rows.map(r => ({
        lat: Number(r.lat),
        lng: Number(r.lng),
        rides: Number(r.rides),
      })),
    })
  } catch (err) {
    console.error('heatmap query failed', err)
    res.status(500).json({ error: 'Failed to build heatmap' })
  }
})
