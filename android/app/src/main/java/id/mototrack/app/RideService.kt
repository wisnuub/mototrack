package id.mototrack.app

import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import java.text.NumberFormat
import java.util.Locale

/**
 * Keeps GPS, intercom and connection alive with the screen off. Runs exactly
 * while the core says there is a reason to ("active").
 */
class RideService : Service() {
    companion object {
        private var running: RideService? = null
        private const val MUTE = "mute"
        private const val LEAVE = "leave"
        private const val ID = 1

        /** Main thread, after every state change. */
        fun sync(app: App) {
            val s = running
            when {
                !app.state.optBoolean("active") -> s?.stopSelf()
                s != null -> s.apply()
                // Android only allows this while the UI is visible.
                app.ui != null && wanted(app) != 0 -> try {
                    app.startForegroundService(Intent(app, RideService::class.java))
                } catch (e: RuntimeException) {
                    Log.w("moto", "service not started", e)
                }
            }
        }

        private fun wanted(app: App): Int {
            var t = 0
            if (app.located && app.has(ACCESS_FINE_LOCATION)) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION
            if (!app.state.isNull("voice") && app.canTalk) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
            return t
        }
    }

    private val app get() = App.it
    private lateinit var gps: Gps
    private lateinit var awake: PowerManager.WakeLock
    private var types = 0
    private var shown: Any? = null

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        gps = Gps(this)
        awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "moto:ride")
            .apply { setReferenceCounted(false) }
        running = this
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        when (i?.action) {
            MUTE -> Core.voiceMute(app.state.optJSONObject("voice")?.optBoolean("muted") == false)
            LEAVE -> Core.voiceLeave()
        }
        apply()
        return START_STICKY
    }

    private fun apply() {
        val want = wanted(app)
        val s = app.state
        val note = note()
        val key = listOf(note.extras.getString(Notification.EXTRA_TITLE), note.extras.getString(Notification.EXTRA_TEXT), s.optJSONObject("voice")?.optBoolean("muted"))
        try {
            if (want != types || types == 0) {
                // Android demands a notification within seconds, whatever happens next.
                if (Build.VERSION.SDK_INT >= 30 && want != 0) startForeground(ID, note, want)
                else if (Build.VERSION.SDK_INT >= 29) startForeground(ID, note, want and ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION)
                else startForeground(ID, note)
                types = want
            } else if (shown != key) {
                getSystemService(NotificationManager::class.java).notify(ID, note)
            }
            shown = key
        } catch (e: RuntimeException) {
            // Restarted by the system in the background without the right to
            // use location or microphone. The UI starts it again when opened.
            Log.w("moto", "no foreground", e)
            return stopSelf()
        }
        if (want == 0 || !s.optBoolean("active")) return stopSelf()
        val riding = !s.isNull("ride")
        val moving = riding || !s.isNull("nav")
        gps.run(moving && app.has(ACCESS_FINE_LOCATION), s.optBoolean("sharing") && app.has(ACCESS_FINE_LOCATION))
        app.audio.run(!s.isNull("voice") && app.canTalk)
        if (moving || !s.isNull("voice")) awake.acquire(24 * 3600_000L) else if (awake.isHeld) awake.release()
    }

    private fun note(): Notification {
        val ride = app.state.optJSONObject("ride")
        val voice = app.state.optJSONObject("voice")
        val nav = app.state.optJSONObject("nav")
        val km = NumberFormat.getNumberInstance(Locale("id", "ID")).apply { maximumFractionDigits = 1; minimumFractionDigits = 1 }
        val title = when {
            nav != null -> nav.optString("text")
            ride != null -> "Riding, ${km.format(ride.optDouble("km"))} km"
            voice != null -> "Intercom aktif"
            else -> "Lokasimu dibagikan ke grup"
        }
        val text = when {
            nav != null && ride != null -> "Navigasi, ${km.format(ride.optDouble("km"))} km sudah direkam"
            nav != null -> "Navigasi berjalan"
            ride != null && voice != null -> "Intercom aktif, posisi dibagikan ke grup"
            ride != null -> "Posisi dibagikan ke grup"
            else -> "Ketuk untuk membuka peta"
        }
        return Notification.Builder(this, App.ONGOING).setSmallIcon(R.drawable.ic_note).setColor(getColor(R.color.accent))
            .setContentTitle(title).setContentText(text).setContentIntent(app.open()).setOngoing(true).setOnlyAlertOnce(true)
            .apply {
                if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                if (voice != null) {
                    addAction(action(MUTE, if (voice.optBoolean("muted")) "Nyalakan mikrofon" else "Matikan mikrofon"))
                    addAction(action(LEAVE, "Keluar intercom"))
                }
            }.build()
    }

    private fun action(name: String, label: String): Notification.Action {
        val i = Intent(this, RideService::class.java).setAction(name)
        val p = PendingIntent.getService(this, name.hashCode(), i, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Action.Builder(Icon.createWithResource(this, R.drawable.ic_note), label, p).build()
    }

    override fun onDestroy() {
        running = null
        gps.close()
        app.audio.run(false)
        if (awake.isHeld) awake.release()
        super.onDestroy()
    }
}
