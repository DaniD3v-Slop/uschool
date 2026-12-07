package vip.danidev.uschool

import android.app.Application
import android.content.Context
import android.net.Uri
import android.util.Base64
import androidx.core.content.edit
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.svg.SvgDecoder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.FormBody
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.security.MessageDigest
import java.security.SecureRandom

class App : Application(), SingletonImageLoader.Factory {
    lateinit var session: Session
    lateinit var api: Api

    override fun onCreate() {
        super.onCreate()
        session = Session(this)
        api = Api(session)
        Notify.channels(this)
        MainScope().launch { session.signedIn.collect { Notify.schedule(this@App, it) } }
    }

    override fun newImageLoader(context: Context): ImageLoader =
        ImageLoader.Builder(context)
            .components {
                add(OkHttpNetworkFetcherFactory(callFactory = { api.http }))
                add(SvgDecoder.Factory())
            }
            .build()
}

val Context.app get() = applicationContext as App

const val REDIRECT = "vip.danidev.uschool:/oauth"

/** The server and the OAuth tokens of the signed-in user, in the app's private storage. */
class Session(context: Context) {
    private val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)

    val signedIn = MutableStateFlow(prefs.contains("refresh"))

    val server: String get() = prefs.getString("server", null) ?: DEFAULT_SERVER

    val access: String? get() = prefs.getString("access", null)

    val refresh: String? get() = prefs.getString("refresh", null)

    val clientId: String? get() = prefs.getString("client", null)

    fun pending(server: String, client: String, verifier: String, state: String) = prefs.edit {
        putString("server", server)
        putString("client", client)
        putString("verifier", verifier)
        putString("state", state)
    }

    fun verifier(state: String?): String? = prefs.getString("verifier", null).takeIf { state == prefs.getString("state", null) }

    fun tokens(access: String, refresh: String) {
        prefs.edit(commit = true) {
            putString("access", access)
            putString("refresh", refresh)
            remove("verifier")
            remove("state")
        }
        signedIn.value = true
    }

    fun signOut() {
        prefs.edit(commit = true) {
            remove("access")
            remove("refresh")
        }
        signedIn.value = false
    }

    companion object {
        const val DEFAULT_SERVER = "https://school.danidev.vip"
    }
}

/** The app is a public OAuth client of its uschool server (PKCE, scope `app`), registered anew at each sign-in. */
object OAuth {
    private val random = SecureRandom()

    private fun token(bytes: Int): String =
        Base64.encodeToString(ByteArray(bytes).also(random::nextBytes), Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

    /** Registers the app at [server] and returns the page to sign in on. */
    suspend fun start(api: Api, server: String): Uri {
        val base = server.trim().trimEnd('/').let { if ("://" in it) it else "https://$it" }
        val body = """{"client_name":"uschool for Android","redirect_uris":["$REDIRECT"]}"""
        val request = Request.Builder()
            .url("$base/oauth/register")
            .post(body.toRequestBody("application/json".toMediaType()))
            .build()
        val client = withContext(Dispatchers.IO) {
            api.plain.newCall(request).execute().use { res ->
                val text = res.body.string()
                if (!res.isSuccessful) {
                    val old = "invalid_redirect_uri" in text
                    throw ApiError(res.code, "upstream", if (old) "$base runs a uschool too old for the app. Update the server." else "The server refused the app: $text")
                }
                api.json.parseToJsonElement(text).jsonObject["client_id"]!!.jsonPrimitive.content
            }
        }

        val verifier = token(48)
        val state = token(16)
        val challenge = Base64.encodeToString(
            MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray()),
            Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP,
        )
        api.session.pending(base, client, verifier, state)
        return Uri.parse("$base/oauth/authorize").buildUpon()
            .appendQueryParameter("response_type", "code")
            .appendQueryParameter("client_id", client)
            .appendQueryParameter("redirect_uri", REDIRECT)
            .appendQueryParameter("code_challenge", challenge)
            .appendQueryParameter("code_challenge_method", "S256")
            .appendQueryParameter("scope", "app")
            .appendQueryParameter("state", state)
            .build()
    }

    /** Takes the redirect back from the consent page and trades its code for tokens. */
    suspend fun finish(api: Api, uri: Uri) {
        uri.getQueryParameter("error")?.let { throw ApiError(400, it, "The sign-in was cancelled") }
        val verifier = api.session.verifier(uri.getQueryParameter("state"))
            ?: throw ApiError(400, "bad_request", "This sign-in was not started here")
        val code = uri.getQueryParameter("code") ?: throw ApiError(400, "bad_request", "No code in the answer")
        val form = FormBody.Builder()
            .add("grant_type", "authorization_code")
            .add("code", code)
            .add("client_id", api.session.clientId.orEmpty())
            .add("code_verifier", verifier)
            .add("redirect_uri", REDIRECT)
            .build()
        withContext(Dispatchers.IO) { api.tokens(form) } ?: throw ApiError(400, "bad_request", "The server refused the code")
    }
}
