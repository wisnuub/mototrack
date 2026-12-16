package id.mototrack.app

import android.annotation.SuppressLint
import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.location.GnssStatus
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.PowerManager
import android.os.SystemClock
import kotlin.math.sqrt

/**
 * Raw satellite fixes plus what the motion sensors saw in between. Uses the
 * GPS chip directly: fused locations hide the satellite data the server checks.
 */
class Gps(private val ctx: Context) {
    private enum class Mode { OFF, SHARE, RIDE }

    private val lm = ctx.getSystemService(LocationManager::class.java)
    private val sm = ctx.getSystemService(SensorManager::class.java)
    private val battery = ctx.getSystemService(BatteryManager::class.java)
    private val thread = HandlerThread("gps").apply { start() }
    private val handler = Handler(thread.looper)
    private val awake = ctx.getSystemService(PowerManager::class.java)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "moto:fix").apply { setReferenceCounted(false) }
    private var mode = Mode.OFF

    // ---- Satellites ----

    private var sats = 0
    private var cn0 = 0f
    private var cn0Sd = 0f
    private val gnss = object : GnssStatus.Callback() {
        override fun onSatelliteStatusChanged(s: GnssStatus) {
            val used = (0 until s.satelliteCount).filter { s.usedInFix(it) }.map { s.getCn0DbHz(it) }
            sats = used.size
            cn0 = if (used.isEmpty()) 0f else used.average().toFloat()
            cn0Sd = if (used.isEmpty()) 0f else sqrt(used.sumOf { ((it - cn0) * (it - cn0)).toDouble() } / used.size).toFloat()
        }
    }

    // ---- Motion ----

    private val accel: Sensor? = sm.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
    private val gyro: Sensor? = sm.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
    /** Low-passed acceleration: points up, whatever way the phone is mounted. */
    private val up = FloatArray(3)
    private var sum = 0.0
    private var n = 0
    private var yaw = 0.0
    private var yawAt = 0L
    private val motion = object : SensorEventListener {
        override fun onAccuracyChanged(s: Sensor?, a: Int) {}
        override fun onSensorChanged(e: SensorEvent) {
            val v = e.values
            if (e.sensor.type == Sensor.TYPE_ACCELEROMETER) {
                if (up.all { it == 0f }) v.copyInto(up, 0, 0, 3)
                for (i in 0..2) {
                    up[i] += (v[i] - up[i]) * 0.02f
                    val d = v[i] - up[i]
                    sum += d * d
                }
                n++
            } else {
                val dt = if (yawAt == 0L) 0.0 else (e.timestamp - yawAt) / 1e9
                yawAt = e.timestamp
                val g = sqrt(up[0] * up[0] + up[1] * up[1] + up[2] * up[2])
                // Seen from above the gyroscope counts counter-clockwise.
                if (g > 1 && dt < 0.5) yaw -= Math.toDegrees((v[0] * up[0] + v[1] * up[1] + v[2] * up[2]) / g * dt)
            }
        }
    }

    // ---- Fixes ----

    private var lastGps = 0L
    private var since = 0L
    private val listener = object : LocationListener {
        override fun onLocationChanged(l: Location) = fix(l)
        override fun onProviderEnabled(p: String) = App.it.refresh()
        override fun onProviderDisabled(p: String) = App.it.refresh()
        @Deprecated("Abstract before Android 11")
        override fun onStatusChanged(p: String?, s: Int, b: Bundle?) {}
    }

    private fun fix(l: Location) {
        val gps = l.provider == LocationManager.GPS_PROVIDER
        val now = SystemClock.elapsedRealtime()
        // Android may hand out an old position first.
        if (l.elapsedRealtimeNanos / 1_000_000 < since) return
        // Cell and Wi-Fi positions only bridge the time without satellites,
        // and never end up in a ride.
        if (!gps && (mode == Mode.RIDE || now - lastGps < 60_000)) return
        if (gps) lastGps = now
        awake.acquire(4_000)
        val vib = if (accel == null || n == 0) Float.NaN else sqrt(sum / n).toFloat()
        val turned = if (gyro == null || yawAt == 0L) Float.NaN else yaw.toFloat()
        sum = 0.0; n = 0; yaw = 0.0
        @Suppress("DEPRECATION")
        val mock = if (Build.VERSION.SDK_INT >= 31) l.isMock else l.isFromMockProvider
        Core.fix(
            l.time, l.elapsedRealtimeNanos / 1_000_000, l.latitude, l.longitude,
            if (l.hasAltitude()) l.altitude.toFloat() else Float.NaN,
            if (l.hasSpeed()) l.speed else 0f,
            if (l.hasBearing()) l.bearing else Float.NaN,
            if (l.hasAccuracy()) l.accuracy else 999f,
            if (gps) sats else 0, if (gps) cn0 else 0f, if (gps) cn0Sd else 0f, mock, vib, turned,
            battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY), battery.isCharging,
        )
    }

    /** Permission is checked by the service before it calls this. */
    @SuppressLint("MissingPermission")
    fun run(riding: Boolean, sharing: Boolean) {
        val next = if (riding) Mode.RIDE else if (sharing) Mode.SHARE else Mode.OFF
        if (next == mode) return
        stop()
        mode = next
        if (next == Mode.OFF) return
        since = SystemClock.elapsedRealtime()
        val every = if (riding) 1_000L else 10_000L
        lm.registerGnssStatusCallback(gnss, handler)
        lm.requestLocationUpdates(LocationManager.GPS_PROVIDER, every, 0f, listener, thread.looper)
        if (!riding && LocationManager.NETWORK_PROVIDER in lm.allProviders) {
            lm.requestLocationUpdates(LocationManager.NETWORK_PROVIDER, 30_000, 0f, listener, thread.looper)
        }
        if (riding) {
            for (s in listOfNotNull(accel, gyro)) sm.registerListener(motion, s, SensorManager.SENSOR_DELAY_GAME, handler)
        }
    }

    private fun stop() {
        lm.removeUpdates(listener)
        lm.unregisterGnssStatusCallback(gnss)
        sm.unregisterListener(motion)
        handler.post { up.fill(0f); sum = 0.0; n = 0; yaw = 0.0; yawAt = 0L }
    }

    fun close() {
        stop()
        thread.quitSafely()
    }
}
