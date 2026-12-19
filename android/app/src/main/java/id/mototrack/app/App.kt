package id.mototrack.app

import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.Manifest.permission.RECORD_AUDIO
import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.location.LocationManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.widget.Toast
import org.json.JSONObject

fun Context.has(permission: String) = checkSelfPermission(permission) == PERMISSION_GRANTED

class App : Application(), CoreHost {
    companion object {
        lateinit var it: App
            private set
        const val ONGOING = "ongoing"
        const val CHAT = "chat"
        const val SOS = "sos"
        const val RIDERS = "riders"
    }

    val main = Handler(Looper.getMainLooper())
    lateinit var audio: Audio
        private set
    /** Latest state from the core. Main thread only. */
    var state = JSONObject()
        private set
    /** Set while the UI is on screen. */
    var ui: ((String) -> Unit)? = null
    private val voice by lazy { Speech(this) }
    private lateinit var notes: NotificationManager
    private var lastHost = ""

    override fun onCreate() {
        super.onCreate()
        it = this
        notes = getSystemService(NotificationManager::class.java)
        notes.createNotificationChannel(NotificationChannel(ONGOING, "Ride dan intercom", NotificationManager.IMPORTANCE_LOW))
        notes.createNotificationChannel(NotificationChannel(CHAT, "Obrolan grup", NotificationManager.IMPORTANCE_DEFAULT))
        notes.createNotificationChannel(NotificationChannel(SOS, "SOS", NotificationManager.IMPORTANCE_HIGH))
        notes.createNotificationChannel(NotificationChannel(RIDERS, "Status rider", NotificationManager.IMPORTANCE_LOW))
        audio = Audio(this)
        Core.start(this, filesDir.path, BuildConfig.SERVER, BuildConfig.VERSION_NAME)
        state = JSONObject(Core.state())
        refresh()
    }

    // ---- What the rider has to fix ----

    val located get() = state.optBoolean("sharing") || !state.isNull("ride") || !state.isNull("nav")
    private val gpsOn get() = getSystemService(LocationManager::class.java).isProviderEnabled(LocationManager.GPS_PROVIDER)
    val unrestricted get() = getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)

    enum class Problem(val text: String) {
        LOCATION("Izin lokasi belum diberikan"),
        GPS("GPS HP mati. Nyalakan dulu"),
        BATTERY("Supaya ride tidak terputus, izinkan jalan di latar belakang"),
    }

    fun problem() = when {
        located && !has(ACCESS_FINE_LOCATION) -> Problem.LOCATION
        located && !gpsOn -> Problem.GPS
        // Sharing too: a killed app vanishes from the group map.
        located && !unrestricted -> Problem.BATTERY
        else -> null
    }

    /** Sends the Android side of the state to the core. */
    fun refresh() {
        main.post {
            val j = JSONObject().put("model", "${Build.MANUFACTURER} ${Build.MODEL}".replaceFirstChar(Char::uppercase))
                .put("problem", problem()?.text ?: JSONObject.NULL)
            audio.describe(j)
            val s = j.toString()
            if (s != lastHost) {
                lastHost = s
                Core.host(s)
            }
        }
    }

    // ---- Called by the core ----

    override fun attest(challenge: ByteArray) = Keys.create(challenge)
    override fun sign(msg: ByteArray) = Keys.sign(msg)

    override fun state(json: String) {
        main.post {
            state = JSONObject(json)
            ui?.invoke(json)
            RideService.sync(this)
            refresh()
        }
    }

    override fun event(json: String) {
        main.post {
            val e = JSONObject(json)
            when (e.getString("t")) {
                "toast" -> toast(e.getString("text"))
                "speak" -> voice.say(e.getString("text"))
                "chat" -> if (ui == null) note(CHAT, e.getString("group"), e.getString("name"), e.getString("body"))
                "sos" -> if (ui == null) note(SOS, e.getString("user"), "SOS: ${e.getString("name")} butuh bantuan", "Buka peta untuk melihat posisinya")
                "sos_end" -> notes.cancel(e.getString("user"), 2)
                // Arrivals ring like chat; lost and back stay silent.
                "rider" -> if (ui == null) note(
                    if (e.getBoolean("quiet")) RIDERS else CHAT, e.getString("user"), e.getString("title"), e.getString("text"),
                )
            }
        }
    }

    fun toast(text: String) = Toast.makeText(this, text, Toast.LENGTH_LONG).show()

    fun open(): PendingIntent = PendingIntent.getActivity(
        this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE,
    )

    private fun note(channel: String, tag: String, title: String, text: String) {
        val n = Notification.Builder(this, channel).setSmallIcon(R.drawable.ic_note).setColor(getColor(R.color.accent))
            .setContentTitle(title).setContentText(text).setStyle(Notification.BigTextStyle().bigText(text))
            .setCategory(if (channel == SOS) Notification.CATEGORY_ALARM else Notification.CATEGORY_MESSAGE)
            .setContentIntent(open()).setAutoCancel(true).build()
        notes.notify(tag, 2, n)
    }

    val canTalk get() = has(RECORD_AUDIO)
}
