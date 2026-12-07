package vip.danidev.uschool.ui

import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import okhttp3.Request
import vip.danidev.uschool.Api
import java.io.ByteArrayInputStream

/**
 * Loads what HTML of the services asks for only from the uschool server, through the app's client so the token goes
 * along; remote images and trackers stay out. Links open outside.
 */
class ServerOnlyClient(private val api: Api) : WebViewClient() {
    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
        if (request.isForMainFrame) return null
        val url = request.url.toString()
        if (!url.startsWith(api.session.server + "/")) return blocked()
        return try {
            val res = api.http.newCall(Request.Builder().url(url).build()).execute()
            val type = res.body.contentType()
            WebResourceResponse(
                type?.let { "${it.type}/${it.subtype}" } ?: "application/octet-stream",
                type?.charset()?.name(),
                res.code,
                res.message.ifBlank { "OK" },
                emptyMap(),
                res.body.byteStream(),
            )
        } catch (_: Exception) {
            blocked()
        }
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        openLink(view.context, request.url.toString())
        return true
    }

    private fun blocked() = WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))
}
