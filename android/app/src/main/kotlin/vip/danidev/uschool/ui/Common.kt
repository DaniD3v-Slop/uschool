package vip.danidev.uschool.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.fromHtml
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import vip.danidev.uschool.Api
import vip.danidev.uschool.ApiError
import vip.danidev.uschool.Fetched
import java.io.File
import java.net.URLEncoder
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

val LocalApi = staticCompositionLocalOf<Api> { error("no Api") }
val LocalSnackbar = staticCompositionLocalOf { SnackbarHostState() }

fun enc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

/** A screen's data: shown at once from the server's cache, then again from the service when that copy was stale. */
class Load<T>(private val scope: CoroutineScope, private val load: suspend (fresh: Boolean) -> Fetched<T>) {
    var value by mutableStateOf<T?>(null)
    var error by mutableStateOf<Throwable?>(null)
        private set
    var refreshing by mutableStateOf(false)
        private set
    private var job: Job? = null

    fun refresh(fresh: Boolean = true) {
        job?.cancel()
        job = scope.launch {
            refreshing = true
            try {
                var f = load(fresh)
                value = f.value
                error = null
                if (f.stale && !fresh) {
                    f = load(true)
                    value = f.value
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = e
            } finally {
                refreshing = false
            }
        }
    }
}

@Composable
fun <T> rememberLoad(vararg keys: Any?, load: suspend Api.(fresh: Boolean) -> Fetched<T>): Load<T> {
    val api = LocalApi.current
    val scope = rememberCoroutineScope()
    val state = remember(*keys) { Load(scope) { api.load(it) } }
    LaunchedEffect(state) { state.refresh(false) }
    return state
}

/** Runs a change against the server, telling the user when it fails. */
@Composable
fun rememberAction(): (suspend Api.() -> Unit) -> Unit {
    val api = LocalApi.current
    val scope = rememberCoroutineScope()
    val snackbar = LocalSnackbar.current
    return { block ->
        scope.launch {
            try {
                api.block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                snackbar.showSnackbar(message(e))
            }
        }
    }
}

fun message(e: Throwable): String = when {
    e is ApiError && e.code == "not_connected" -> "${serviceName(e.service)} isn't connected: sign in under More › Settings"
    else -> e.message ?: e.toString()
}

fun serviceName(service: String?) = when (service) {
    "microsoft" -> "Microsoft"
    "untis" -> "WebUntis"
    "moodle" -> "Moodle"
    "digi4school" -> "digi4school"
    else -> "The service"
}

/** Pull to refresh around the loaded content, with a spinner, an error and a retry until the first answer. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun <T> Loaded(load: Load<T>, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) {
    PullToRefreshBox(isRefreshing = load.refreshing && load.value != null, onRefresh = { load.refresh() }, modifier = modifier.fillMaxSize()) {
        val value = load.value
        val error = load.error
        when {
            value != null -> content(value)
            error != null -> Problem(message(error)) { load.refresh() }
            else -> Busy()
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Busy() {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { LoadingIndicator() }
}

@Composable
fun Problem(text: String, retry: (() -> Unit)? = null) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(text, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center)
        if (retry != null) FilledTonalButton(onClick = retry) { Text("Try again") }
    }
}

@Composable
fun Empty(text: String) {
    Box(Modifier.fillMaxWidth().padding(48.dp), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}

/** A screen with a collapsing top bar; [back] adds the back arrow. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Screen(
    title: String,
    back: (() -> Unit)? = null,
    actions: @Composable () -> Unit = {},
    fab: @Composable () -> Unit = {},
    content: @Composable (Modifier) -> Unit,
) {
    val scroll = TopAppBarDefaults.enterAlwaysScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            TopAppBar(
                title = { Text(title, maxLines = 1) },
                navigationIcon = {
                    if (back != null) IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
                actions = { actions() },
                scrollBehavior = scroll,
            )
        },
        floatingActionButton = fab,
        snackbarHost = { SnackbarHost(LocalSnackbar.current) },
    ) { padding -> content(Modifier.padding(padding)) }
}

private val dropped = Regex("<(style|script)[^>]*>.*?</\\1>|<img[^>]*>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))

/** Server HTML (already sanitized) as styled text; images, styles and tables fall away. */
fun html(text: String): AnnotatedString {
    val styled = AnnotatedString.fromHtml(text.replace(dropped, ""))
    val start = styled.text.indexOfFirst { !it.isWhitespace() }.coerceAtLeast(0)
    return styled.subSequence(start, styled.text.trimEnd().length.coerceAtLeast(start))
}

private val zone = ZoneId.systemDefault()

/** A time from the server as short as it can be: the time today, the day this year, else the date. */
fun short(iso: String?): String {
    val t = instant(iso)?.atZone(zone) ?: return ""
    val today = LocalDate.now(zone)
    return when {
        t.toLocalDate() == today -> t.format(DateTimeFormatter.ofPattern("HH:mm"))
        t.year == today.year -> t.format(DateTimeFormatter.ofPattern("d MMM"))
        else -> t.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM))
    }
}

fun long(iso: String?): String =
    instant(iso)?.atZone(zone)?.format(DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)).orEmpty()

fun instant(iso: String?): Instant? = iso?.let { runCatching { Instant.parse(it) }.getOrNull() }

fun minutes(m: Int) = "%d:%02d".format(m / 60, m % 60)

/** Downloads a file of the server into the cache and hands it to the app that shows its type. */
suspend fun openFile(context: Context, api: Api, path: String, name: String) {
    Toast.makeText(context, "Opening $name…", Toast.LENGTH_SHORT).show()
    val (file, type) = withContext(Dispatchers.IO) {
        api.call("GET", path).use { res ->
            val dir = File(context.cacheDir, "files").apply { mkdirs() }
            val file = File(dir, name.replace('/', '_').ifBlank { "file" })
            file.outputStream().use { res.body.byteStream().copyTo(it) }
            file to (res.body.contentType()?.let { "${it.type}/${it.subtype}" } ?: "application/octet-stream")
        }
    }
    val uri = FileProvider.getUriForFile(context, "vip.danidev.uschool.files", file)
    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    try {
        context.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(context, "No app opens $type", Toast.LENGTH_LONG).show()
    }
}

/** Opens files with the snackbar for failures. */
@Composable
fun rememberOpener(): (path: String, name: String) -> Unit {
    val context = androidx.compose.ui.platform.LocalContext.current
    val act = rememberAction()
    return { path, name -> act { openFile(context, this, path, name) } }
}

fun openLink(context: Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url)))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(context, "No app opens this link", Toast.LENGTH_LONG).show()
    }
}
