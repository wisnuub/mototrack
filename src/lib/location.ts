import { Capacitor, registerPlugin } from '@capacitor/core'

/**
 * One location source for both targets.
 *
 * The browser can only report position while the page is foregrounded and
 * awake, which is exactly the limitation the native build exists to remove:
 * Android keeps delivering fixes to a backgrounded app only from a foreground
 * service, and the community plugin owns that service. Callers should not care
 * which one they got.
 */

export interface Fix {
  lat: number
  lng: number
  /** Metres. */
  accuracy: number
  /** Null when the platform can't derive it — common at a standstill. */
  speedKmh: number | null
  headingDeg: number | null
  timestamp: number
}

export type FixReason = 'denied' | 'unavailable' | 'timeout'

export interface LocationWatch {
  stop: () => void
}

interface NativePosition {
  latitude: number
  longitude: number
  accuracy: number
  speed: number | null
  bearing: number | null
  time: number | null
}

interface NativeError {
  code?: string
  message?: string
}

interface BackgroundGeolocationPlugin {
  addWatcher(
    options: {
      backgroundTitle?: string
      backgroundMessage?: string
      requestPermissions?: boolean
      stale?: boolean
      distanceFilter?: number
    },
    callback: (position?: NativePosition, error?: NativeError) => void,
  ): Promise<string>
  removeWatcher(options: { id: string }): Promise<void>
  openSettings(): Promise<void>
}

const BackgroundGeolocation =
  registerPlugin<BackgroundGeolocationPlugin>('BackgroundGeolocation')

export const isNativeApp = Capacitor.isNativePlatform()

const MS_PER_S_TO_KMH = 3.6

export function watchLocation(
  onFix: (fix: Fix) => void,
  onError: (reason: FixReason) => void,
  { highAccuracy = true }: { highAccuracy?: boolean } = {},
): LocationWatch {
  if (!isNativeApp) {
    if (!navigator.geolocation) {
      onError('unavailable')
      return { stop: () => {} }
    }
    const id = navigator.geolocation.watchPosition(
      pos =>
        onFix({
          lat: pos.coords.latitude,
          lng: pos.coords.longitude,
          accuracy: pos.coords.accuracy,
          speedKmh: pos.coords.speed == null ? null : pos.coords.speed * MS_PER_S_TO_KMH,
          headingDeg: pos.coords.heading,
          timestamp: pos.timestamp,
        }),
      err =>
        onError(
          err.code === err.PERMISSION_DENIED
            ? 'denied'
            : err.code === err.TIMEOUT
              ? 'timeout'
              : 'unavailable',
        ),
      {
        enableHighAccuracy: highAccuracy,
        timeout: 15000,
        maximumAge: highAccuracy ? 0 : 3000,
      },
    )
    return { stop: () => navigator.geolocation.clearWatch(id) }
  }

  // addWatcher resolves after the watcher is live, so a stop() arriving first
  // has nothing to cancel yet — hence the flag rather than an early return.
  let watcherId: string | null = null
  let stopped = false

  BackgroundGeolocation.addWatcher(
    {
      backgroundTitle: 'Recording your ride',
      backgroundMessage: 'MotoTrack is tracking your route.',
      requestPermissions: true,
      stale: false,
      distanceFilter: highAccuracy ? 5 : 25,
    },
    (position, error) => {
      if (error) {
        onError(error.code === 'NOT_AUTHORIZED' ? 'denied' : 'unavailable')
        return
      }
      if (!position) return
      onFix({
        lat: position.latitude,
        lng: position.longitude,
        accuracy: position.accuracy,
        speedKmh: position.speed == null ? null : position.speed * MS_PER_S_TO_KMH,
        headingDeg: position.bearing,
        timestamp: position.time ?? Date.now(),
      })
    },
  )
    .then(id => {
      watcherId = id
      if (stopped) BackgroundGeolocation.removeWatcher({ id })
    })
    .catch(() => onError('unavailable'))

  return {
    stop: () => {
      stopped = true
      if (watcherId) BackgroundGeolocation.removeWatcher({ id: watcherId })
    },
  }
}

/**
 * Android routes the background-location grant through system settings rather
 * than an in-app prompt, so a denial can only be recovered there.
 */
export async function openLocationSettings(): Promise<void> {
  if (isNativeApp) await BackgroundGeolocation.openSettings()
}
