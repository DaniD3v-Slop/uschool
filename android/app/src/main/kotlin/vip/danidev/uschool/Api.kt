package vip.danidev.uschool

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.FormBody
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.util.concurrent.TimeUnit

/** An error body of the server (`{error, detail, service}`), or a network failure as `offline`. */
class ApiError(val status: Int, val code: String, detail: String, val service: String? = null) : Exception(detail)

/** A response and whether the server's copy is older than it should be (`Age` above `max-age`). */
class Fetched<T>(val value: T, val stale: Boolean)

class Api(val session: Session) {
    val json = Json {
        ignoreUnknownKeys = true
        explicitNulls = false
        coerceInputValues = true
    }

    /** Without the token: registration and the token endpoint. */
    val plain: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(90, TimeUnit.SECONDS)
        .build()

    /** Sends the access token to the server only, and refreshes it once on a 401. */
    val http: OkHttpClient = plain.newBuilder()
        .addInterceptor { chain ->
            val req = chain.request()
            val token = session.access
            if (token == null || req.url.host != session.server.toHttpUrl().host) return@addInterceptor chain.proceed(req)
            chain.proceed(req.newBuilder().header("Authorization", "Bearer $token").build())
        }
        .authenticator { _, res ->
            val sent = res.request.header("Authorization") ?: return@authenticator null
            if (res.priorResponse != null) return@authenticator null
            val token = synchronized(this) {
                session.access.takeIf { "Bearer $it" != sent } ?: refreshTokens()
            }
            token?.let { res.request.newBuilder().header("Authorization", "Bearer $it").build() }
        }
        .build()

    private fun refreshTokens(): String? {
        val refresh = session.refresh ?: return null
        val form = FormBody.Builder()
            .add("grant_type", "refresh_token")
            .add("refresh_token", refresh)
            .add("client_id", session.clientId.orEmpty())
            .build()
        return try {
            tokens(form)
        } catch (_: java.io.IOException) {
            null
        }
    }

    /** Posts to the token endpoint and stores the answer; a refused grant signs the user out. */
    fun tokens(form: FormBody): String? {
        val req = Request.Builder().url("${session.server}/oauth/token").post(form).build()
        plain.newCall(req).execute().use { res ->
            if (!res.isSuccessful) {
                if (res.code in 400..499) session.signOut()
                return null
            }
            val body = json.parseToJsonElement(res.body.string()).jsonObject
            val access = body["access_token"]!!.jsonPrimitive.content
            session.tokens(access, body["refresh_token"]!!.jsonPrimitive.content)
            return access
        }
    }

    fun url(path: String) = session.server + path

    suspend fun call(method: String, path: String, body: RequestBody? = null, fresh: Boolean = false): Response =
        withContext(Dispatchers.IO) {
            val req = Request.Builder().url(url(path)).method(method, body)
            if (fresh) req.header("Cache-Control", "no-cache")
            val res = try {
                http.newCall(req.build()).execute()
            } catch (e: java.io.IOException) {
                throw ApiError(0, "offline", "Can't reach ${session.server}: ${e.message}")
            }
            if (res.isSuccessful) return@withContext res
            val text = res.use { it.body.string() }
            val err = runCatching { json.parseToJsonElement(text).jsonObject }.getOrNull()
            val code = err?.get("error")?.jsonPrimitive?.content ?: "upstream"
            val detail = err?.get("detail")?.jsonPrimitive?.content ?: "HTTP ${res.code}"
            if (res.code == 401) session.signOut()
            throw ApiError(res.code, code, detail, err?.get("service")?.jsonPrimitive?.content)
        }

    suspend fun text(method: String, path: String, body: JsonElement? = null, fresh: Boolean = false): Fetched<String> {
        // OkHttp refuses a POST, PUT or PATCH without a body
        val empty = if (method == "GET" || method == "DELETE" || method == "HEAD") null else "".toRequestBody()
        val res = call(method, path, body?.toString()?.toRequestBody(JSON) ?: empty, fresh)
        return withContext(Dispatchers.IO) {
            res.use {
                val age = it.header("Age")?.toLongOrNull()
                val maxAge = it.header("Cache-Control")?.let { c -> Regex("max-age=(\\d+)").find(c) }?.groupValues?.get(1)?.toLong()
                Fetched(it.body.string(), age != null && maxAge != null && age > maxAge)
            }
        }
    }

    suspend inline fun <reified T> fetch(path: String, fresh: Boolean = false): Fetched<T> {
        val f = text("GET", path, fresh = fresh)
        return Fetched(json.decodeFromString(f.value), f.stale)
    }

    suspend inline fun <reified T> get(path: String): T = fetch<T>(path).value

    suspend inline fun <reified T> send(method: String, path: String, body: JsonElement? = null): T =
        json.decodeFromString(text(method, path, body).value)

    /** For answers without a body (204). */
    suspend fun run(method: String, path: String, body: JsonElement? = null) {
        text(method, path, body)
    }

    companion object {
        val JSON = "application/json".toMediaType()
    }
}
