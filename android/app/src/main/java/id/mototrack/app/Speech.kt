package id.mototrack.app

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import java.util.Locale

/** Reads directions into the helmet. Music gets quieter while it speaks. */
class Speech(private val app: App) {
    private val am = app.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var ready = false
    private var waiting: String? = null
    private var focus: AudioFocusRequest? = null
    private val tts: TextToSpeech = TextToSpeech(app) { status -> app.main.post { started(status) } }

    private fun started(status: Int) {
        if (status != TextToSpeech.SUCCESS) return
        val ok = tts.setLanguage(Locale("id", "ID"))
        if (ok == TextToSpeech.LANG_MISSING_DATA || ok == TextToSpeech.LANG_NOT_SUPPORTED) {
            app.toast("HP ini belum punya suara bahasa Indonesia. Pasang lewat pengaturan Text-to-speech.")
        }
        tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String?) {}
            override fun onDone(id: String?) = release()
            @Deprecated("Abstract")
            override fun onError(id: String?) = release()
        })
        ready = true
        waiting?.let(::say)
        waiting = null
    }

    fun say(text: String) {
        if (!ready) {
            waiting = text
            return
        }
        // During an intercom call only the call stream reaches the headset.
        val calling = !app.state.isNull("voice")
        val how = AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).setUsage(
            if (calling) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_ASSISTANCE_NAVIGATION_GUIDANCE,
        ).build()
        tts.setAudioAttributes(how)
        release()
        if (!calling) {
            focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK).setAudioAttributes(how).build()
                .also { am.requestAudioFocus(it) }
        }
        tts.speak(text, TextToSpeech.QUEUE_FLUSH, null, "nav")
    }

    @Synchronized
    private fun release() {
        focus?.let { am.abandonAudioFocusRequest(it) }
        focus = null
    }
}
