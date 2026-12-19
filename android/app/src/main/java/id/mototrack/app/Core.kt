package id.mototrack.app

/** What the Rust core needs from Android. Called from its own threads. */
interface CoreHost {
    /** New hardware key for this challenge; its certificate chain as base64, leaf first. */
    fun attest(challenge: ByteArray): Array<String>?
    fun sign(msg: ByteArray): ByteArray?
    fun state(json: String)
    fun event(json: String)
}

/** The Rust core, see crates/device. */
object Core {
    init {
        System.loadLibrary("moto")
    }

    @JvmStatic external fun start(host: CoreHost, dir: String, server: String, version: String)
    @JvmStatic external fun state(): String
    @JvmStatic external fun session(token: String)
    /** Fields only Android knows, merged into the state. */
    @JvmStatic external fun host(json: String)
    @JvmStatic external fun startRide()
    @JvmStatic external fun stopRide()
    @JvmStatic external fun share(on: Boolean)
    /** A trip as JSON, or "" to stop. */
    @JvmStatic external fun navigate(trip: String)
    @JvmStatic external fun autostart(lines: String)
    @JvmStatic external fun navMute(muted: Boolean)
    @JvmStatic external fun navTrip(): String
    @JvmStatic external fun voiceJoin(group: String)
    @JvmStatic external fun voiceLeave()
    @JvmStatic external fun voiceMute(muted: Boolean)
    @JvmStatic external fun mic(pcm: ShortArray, n: Int)
    @JvmStatic external fun speaker(pcm: ShortArray)

    /** NaN and -1 mean "not available". */
    @JvmStatic external fun fix(
        t: Long, e: Long, lat: Double, lng: Double, alt: Float, spd: Float, brg: Float, acc: Float,
        sats: Int, cn0: Float, cn0Sd: Float, mock: Boolean, vib: Float, yaw: Float, battery: Int, charging: Boolean,
    )
}
