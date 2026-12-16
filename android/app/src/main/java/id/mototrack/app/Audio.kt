package id.mototrack.app

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.os.Build
import android.os.Process
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * Intercom sound. To Android this is a phone call, so a helmet headset (Sena,
 * Cardo, Ejeas, ...) is used with its microphone, like for any other call.
 */
class Audio(private val ctx: Context) {
    private companion object {
        const val RATE = 48_000
        const val FRAME = 960
    }

    private val am = ctx.getSystemService(AudioManager::class.java)
    private val prefs = ctx.getSharedPreferences("audio", Context.MODE_PRIVATE)
    @Volatile private var on = false
    private var workers = listOf<Thread>()

    private val voice = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .build()
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(voice)
        // After a phone call the route has to be claimed again.
        .setOnAudioFocusChangeListener({ if (it == AudioManager.AUDIOFOCUS_GAIN && on) route() }, App.it.main)
        .build()

    init {
        am.registerAudioDeviceCallback(object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(d: Array<out AudioDeviceInfo>?) = changed()
            override fun onAudioDevicesRemoved(d: Array<out AudioDeviceInfo>?) = changed()
        }, App.it.main)
    }

    private fun changed() {
        if (on) route()
        App.it.refresh()
    }

    // ---- Where the sound goes ----

    private fun kind(d: AudioDeviceInfo) = when (d.type) {
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_HEARING_AID -> "bluetooth"
        AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET -> "wired"
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "speaker"
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "earpiece"
        else -> null
    }

    private fun devices(): List<AudioDeviceInfo> {
        val all = if (Build.VERSION.SDK_INT >= 31) am.availableCommunicationDevices
        else am.getDevices(AudioManager.GET_DEVICES_OUTPUTS).toList()
        val order = listOf("bluetooth", "wired", "speaker", "earpiece")
        return all.filter { kind(it) != null }.distinctBy { kind(it) to it.productName.toString() }.sortedBy { order.indexOf(kind(it)) }
    }

    private fun name(d: AudioDeviceInfo) = when (kind(d)) {
        "speaker" -> "Speaker HP"
        "earpiece" -> "Earpiece HP"
        "wired" -> "Headset kabel"
        else -> d.productName.toString().ifBlank { "Headset Bluetooth" }
    }

    private fun key(d: AudioDeviceInfo) = "${kind(d)}:${name(d)}"

    /** The rider's own choice while it is connected, otherwise the helmet first. */
    private fun chosen(): AudioDeviceInfo? {
        val all = devices()
        val want = prefs.getString("output", null)
        return all.find { key(it) == want } ?: all.firstOrNull()
    }

    fun describe(to: JSONObject) {
        to.put("outputs", JSONArray(devices().map { JSONObject().put("id", it.id).put("name", name(it)).put("kind", kind(it)) }))
        to.put("output", chosen()?.id ?: JSONObject.NULL)
    }

    fun choose(id: Int) {
        val d = devices().find { it.id == id } ?: return
        // Picking the helmet means "automatic" again.
        prefs.edit().apply { if (kind(d) == "bluetooth") remove("output") else putString("output", key(d)) }.apply()
        changed()
    }

    @Suppress("DEPRECATION")
    private fun route() {
        val d = chosen() ?: return
        if (Build.VERSION.SDK_INT >= 31) {
            if (am.communicationDevice?.id != d.id) am.setCommunicationDevice(d)
            return
        }
        val bt = kind(d) == "bluetooth"
        if (bt) am.startBluetoothSco() else am.stopBluetoothSco()
        am.isBluetoothScoOn = bt
        am.isSpeakerphoneOn = kind(d) == "speaker"
    }

    // ---- Streams ----

    fun run(want: Boolean) {
        if (want == on) return
        if (want) start() else stop()
    }

    private fun start() {
        on = true
        am.requestAudioFocus(focus)
        am.mode = AudioManager.MODE_IN_COMMUNICATION
        route()
        workers = listOf(worker("mic", ::record), worker("speaker", ::play))
    }

    private fun stop() {
        on = false
        workers.forEach { it.join(1_500) }
        workers = emptyList()
        @Suppress("DEPRECATION")
        if (Build.VERSION.SDK_INT >= 31) {
            am.clearCommunicationDevice()
        } else {
            am.stopBluetoothSco()
            am.isBluetoothScoOn = false
            am.isSpeakerphoneOn = false
        }
        am.mode = AudioManager.MODE_NORMAL
        am.abandonAudioFocusRequest(focus)
    }

    /** Restarts after errors: headsets come and go mid-ride. */
    private fun worker(name: String, body: () -> Unit) = thread(name = name) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        while (on) {
            try {
                body()
            } catch (e: Exception) {
                Log.w("moto", "$name stopped", e)
            }
            if (on) Thread.sleep(500)
        }
    }

    /** The bridge asks for the permission before joining. */
    @SuppressLint("MissingPermission")
    private fun record() {
        val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val r = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION, RATE, AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT, maxOf(min, FRAME * 8),
        )
        try {
            check(r.state == AudioRecord.STATE_INITIALIZED) { "no microphone" }
            r.startRecording()
            val buf = ShortArray(FRAME)
            while (on) {
                val n = r.read(buf, 0, FRAME)
                check(n >= 0) { "read $n" }
                Core.mic(buf, n)
            }
        } finally {
            r.release()
        }
    }

    private fun play() {
        val format = AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build()
        val min = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val t = AudioTrack.Builder().setAudioAttributes(voice).setAudioFormat(format)
            .setBufferSizeInBytes(maxOf(min, FRAME * 4)).setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY).build()
        try {
            t.play()
            val buf = ShortArray(FRAME / 2)
            while (on) {
                Core.speaker(buf)
                val n = t.write(buf, 0, buf.size)
                check(n >= 0) { "write $n" }
            }
        } finally {
            t.release()
        }
    }
}
