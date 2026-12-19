package id.mototrack.app

import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.Manifest.permission.POST_NOTIFICATIONS
import android.Manifest.permission.RECORD_AUDIO
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.GeolocationPermissions
import android.webkit.JavascriptInterface
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import org.json.JSONObject
import java.io.IOException

/** Shows the web UI from the app's own files, so it opens without signal. */
class MainActivity : Activity() {
    private val app get() = App.it
    private lateinit var web: WebView
    private val origin = Uri.parse(BuildConfig.SERVER)
    private var granted: (() -> Unit)? = null
    private var picking: ValueCallback<Array<Uri>>? = null

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        fastestRefresh()
        WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG)
        web = WebView(this)
        web.setBackgroundColor(getColor(R.color.icon))
        web.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            textZoom = 100
        }
        web.webViewClient = Client()
        web.webChromeClient = Chrome()
        web.addJavascriptInterface(Bridge(), "MotoNative")
        val frame = FrameLayout(this)
        frame.setBackgroundColor(getColor(R.color.bar))
        frame.addView(web, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        fitBars(frame)
        setContentView(frame)
        web.loadUrl(start(intent))
    }

    /**
     * Asks for the screen's fastest mode at the current resolution, e.g.
     * 120 Hz, which many phones otherwise keep apps from. The phone's own
     * refresh setting still has the last word.
     */
    private fun fastestRefresh() {
        @Suppress("DEPRECATION")
        val d = if (Build.VERSION.SDK_INT >= 30) display else windowManager.defaultDisplay
        d ?: return
        val now = d.mode
        val best = d.supportedModes
            .filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
            .maxByOrNull { it.refreshRate } ?: return
        window.attributes = window.attributes.apply { preferredDisplayModeId = best.modeId }
    }

    /** Invitation links keep their code. */
    private fun start(i: Intent?): String {
        val code = i?.data?.getQueryParameter("kode")
        return origin.buildUpon().path("/").apply { if (code != null) appendQueryParameter("kode", code) }.build().toString()
    }

    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        if (i.data != null) web.loadUrl(start(i))
    }

    @Suppress("DEPRECATION")
    private fun fitBars(v: View) {
        val light = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK != Configuration.UI_MODE_NIGHT_YES
        if (Build.VERSION.SDK_INT < 30) {
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
            window.statusBarColor = getColor(R.color.bar)
            window.navigationBarColor = getColor(R.color.bar)
            if (light) v.systemUiVisibility = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
            return
        }
        window.setDecorFitsSystemWindows(false)
        v.setOnApplyWindowInsetsListener { _, i ->
            val s = i.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            v.setPadding(s.left, s.top, s.right, s.bottom)
            WindowInsets.CONSUMED
        }
        val bits = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        v.post { window.insetsController?.setSystemBarsAppearance(if (light) bits else 0, bits) }
    }

    override fun onStart() {
        super.onStart()
        web.onResume()
        app.ui = { json ->
            web.evaluateJavascript("window.motoState&&motoState(${JSONObject.quote(json)})", null)
            // The map has to stay visible on the handlebar.
            val on = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
            if (app.state.isNull("nav")) window.clearFlags(on) else window.addFlags(on)
        }
        app.ui?.invoke(Core.state())
        RideService.sync(app)
        app.refresh()
    }

    override fun onStop() {
        app.ui = null
        web.onPause()
        super.onStop()
    }

    override fun onDestroy() {
        web.destroy()
        super.onDestroy()
    }

    @Deprecated("Closes dialogs, then returns to the map, then leaves the app")
    override fun onBackPressed() {
        val js = "(()=>{if(document.querySelector('.modal')){dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}));return true}" +
            "const f=document.querySelector('.shell.full .pill');if(f){f.click();return true}" +
            "const t=document.querySelector('nav button');if(t&&!t.hasAttribute('aria-current')){t.click();return true}return false})()"
        web.evaluateJavascript(js) { if (it != "true") moveTaskToBack(true) }
    }

    // ---- Permissions ----

    /** For whatever keeps running with the app closed, which needs its notification too. */
    private fun ask(vararg p: String, then: (Boolean) -> Unit) {
        val extra = if (Build.VERSION.SDK_INT >= 33) listOf(POST_NOTIFICATIONS) else emptyList()
        request(p.toList() + extra) { then(has(p[0])) }
    }

    private fun request(p: List<String>, then: () -> Unit) {
        val missing = p.filter { !has(it) }
        if (missing.isEmpty()) return then()
        granted = then
        requestPermissions(missing.toTypedArray(), 1)
    }

    override fun onRequestPermissionsResult(code: Int, p: Array<out String>, r: IntArray) {
        val then = granted
        granted = null
        then?.invoke()
        app.refresh()
    }

    private fun located(then: () -> Unit) = ask(ACCESS_FINE_LOCATION, ACCESS_COARSE_LOCATION) { ok ->
        if (ok) {
            then()
            unrestricted()
        } else app.toast("Izinkan lokasi akurat supaya grupmu bisa melihat posisimu")
    }

    private var askedBattery = false

    /** Once per launch: battery saving must not stop a ride or the shared position. */
    @SuppressLint("BatteryLife")
    private fun unrestricted() {
        if (askedBattery || app.unrestricted) return
        askedBattery = true
        open(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
    }

    private fun open(i: Intent) {
        try {
            startActivity(i)
        } catch (_: ActivityNotFoundException) {
            app.toast("Tidak ada aplikasi untuk membuka ini")
        }
    }

    @SuppressLint("BatteryLife") // Rides run for hours with the screen off.
    private fun solve() {
        val self = Uri.parse("package:$packageName")
        when (app.problem()) {
            App.Problem.LOCATION ->
                if (shouldShowRequestPermissionRationale(ACCESS_FINE_LOCATION)) located {}
                else open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, self))
            App.Problem.GPS -> open(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS))
            App.Problem.BATTERY -> open(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, self))
            null -> app.refresh()
        }
    }

    // ---- Photos ----

    private inner class Chrome : WebChromeClient() {
        override fun onShowFileChooser(v: WebView, then: ValueCallback<Array<Uri>>, p: FileChooserParams): Boolean {
            picking?.onReceiveValue(null)
            picking = then
            // The system picker needs no permission and offers the camera roll.
            val i = Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("image/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, p.mode == FileChooserParams.MODE_OPEN_MULTIPLE)
            try {
                @Suppress("DEPRECATION")
                startActivityForResult(i, 2)
            } catch (_: ActivityNotFoundException) {
                picking = null
                return false
            }
            return true
        }

        override fun onGeolocationPermissionsShowPrompt(from: String, answer: GeolocationPermissions.Callback) {
            val ours = Uri.parse(from).authority == origin.authority
            if (!ours) return answer.invoke(from, false, false)
            // Only a look at the map: a rough position will do.
            if (has(ACCESS_COARSE_LOCATION)) return answer.invoke(from, true, false)
            request(listOf(ACCESS_FINE_LOCATION, ACCESS_COARSE_LOCATION)) { answer.invoke(from, has(ACCESS_COARSE_LOCATION), false) }
        }
    }

    @Deprecated("The replacement needs androidx")
    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        if (code != 2) return
        val many = data?.clipData
        val uris = when {
            result != RESULT_OK -> null
            many != null -> Array(many.itemCount) { many.getItemAt(it).uri }
            else -> data?.data?.let { arrayOf(it) }
        }
        picking?.onReceiveValue(uris)
        picking = null
    }

    /** `window.MotoNative`, see crates/web/src/native.rs. */
    private inner class Bridge {
        @JavascriptInterface fun session(token: String) = Core.session(token)
        @JavascriptInterface fun state(): String = Core.state()
        @JavascriptInterface fun startRide() = runOnUiThread { located { Core.startRide() } }
        @JavascriptInterface fun stopRide() = Core.stopRide()
        @JavascriptInterface fun share(on: Boolean) {
            if (on) runOnUiThread { located { Core.share(true) } } else Core.share(false)
        }
        @JavascriptInterface fun navigate(trip: String) {
            if (trip.isEmpty()) Core.navigate("") else runOnUiThread { located { Core.navigate(trip) } }
        }
        @JavascriptInterface fun autostart(lines: String) = Core.autostart(lines)
        @JavascriptInterface fun navMute(muted: Boolean) = Core.navMute(muted)
        @JavascriptInterface fun navTrip(): String = Core.navTrip()
        @JavascriptInterface fun voiceJoin(group: String) = runOnUiThread {
            ask(RECORD_AUDIO) { if (it) Core.voiceJoin(group) else app.toast("Izinkan mikrofon untuk ikut ngobrol") }
        }
        @JavascriptInterface fun voiceLeave() = Core.voiceLeave()
        @JavascriptInterface fun voiceMute(muted: Boolean) = Core.voiceMute(muted)
        @JavascriptInterface fun setOutput(id: Int) = runOnUiThread { app.audio.choose(id) }
        @JavascriptInterface fun fix() = runOnUiThread { solve() }
        @JavascriptInterface fun shareText(text: String) = runOnUiThread {
            open(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null))
        }
    }

    // ---- Files ----

    private inner class Client : WebViewClient() {
        private val types = mapOf(
            "html" to "text/html", "js" to "text/javascript", "css" to "text/css", "wasm" to "application/wasm",
            "json" to "application/json", "webmanifest" to "application/manifest+json", "svg" to "image/svg+xml",
            "webp" to "image/webp", "png" to "image/png", "woff2" to "font/woff2",
        )

        private fun ours(u: Uri) = u.scheme == origin.scheme && u.authority == origin.authority

        override fun shouldInterceptRequest(v: WebView, r: WebResourceRequest): WebResourceResponse? {
            val path = r.url.path ?: return null
            if (!ours(r.url) || path.startsWith("/api") || path.startsWith("/ws") || path.startsWith("/app")) return null
            val file = path.trimStart('/').ifEmpty { "index.html" }
            return try {
                val type = types[file.substringAfterLast('.')] ?: "application/octet-stream"
                val text = type.startsWith("text/") || "json" in type
                WebResourceResponse(type, if (text) "utf-8" else null, assets.open("www/$file")).apply {
                    responseHeaders = mapOf("Cache-Control" to "no-cache", "Access-Control-Allow-Origin" to "*")
                }
            } catch (_: IOException) {
                WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), "".byteInputStream())
            }
        }

        override fun shouldOverrideUrlLoading(v: WebView, r: WebResourceRequest): Boolean {
            if (ours(r.url) && r.url.path?.endsWith(".apk") != true) return false
            open(Intent(Intent.ACTION_VIEW, r.url))
            return true
        }
    }
}
