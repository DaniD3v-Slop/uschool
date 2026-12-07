package vip.danidev.uschool

import android.content.Intent
import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import vip.danidev.uschool.ui.taskRoute
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Assignment
import androidx.compose.material.icons.automirrored.outlined.Assignment
import androidx.compose.material.icons.filled.CalendarMonth
import androidx.compose.material.icons.filled.Chat
import androidx.compose.material.icons.filled.Mail
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.School
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.Chat
import androidx.compose.material.icons.outlined.Mail
import androidx.compose.material.icons.outlined.MoreHoriz
import androidx.compose.material.icons.outlined.School
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.navigation.NavDestination.Companion.hasRoute
import androidx.navigation.NavDestination.Companion.hierarchy
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import vip.danidev.uschool.ui.LocalApi
import vip.danidev.uschool.ui.LocalSnackbar
import vip.danidev.uschool.ui.Nav
import vip.danidev.uschool.ui.UschoolTheme
import vip.danidev.uschool.ui.message
import kotlin.reflect.KClass

class MainActivity : ComponentActivity() {
    /** An OAuth redirect that came in and is still being handled. */
    private val redirect = MutableStateFlow<android.net.Uri?>(null)

    /** A tapped notification whose screen is still to be opened. */
    private val opened = MutableStateFlow<Intent?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        handle(intent)
        setContent {
            UschoolTheme {
                CompositionLocalProvider(LocalApi provides app.api, LocalSnackbar provides remember { androidx.compose.material3.SnackbarHostState() }) {
                    val signedIn by app.session.signedIn.collectAsState()
                    if (signedIn) Shell(opened) else SignIn(redirect)
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent) {
        intent.data?.takeIf { it.scheme == "vip.danidev.uschool" }?.let { redirect.value = it }
        if (intent.hasExtra(Open.KIND)) opened.value = intent
    }
}

@Composable
private fun SignIn(redirect: MutableStateFlow<android.net.Uri?>) {
    val api = LocalApi.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var server by remember { mutableStateOf(api.session.server) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val back by redirect.collectAsState()

    androidx.compose.runtime.LaunchedEffect(back) {
        val uri = back ?: return@LaunchedEffect
        busy = true
        try {
            OAuth.finish(api, uri)
        } catch (e: Exception) {
            error = message(e)
        } finally {
            redirect.value = null
            busy = false
        }
    }

    Surface(Modifier.fillMaxSize()) {
        Column(
            Modifier.fillMaxSize().imePadding().padding(32.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(Icons.Filled.School, null, Modifier.padding(8.dp), tint = MaterialTheme.colorScheme.primary)
            Text("uschool", style = MaterialTheme.typography.displaySmall)
            Text(
                "Chats, courses, assignments, mail, absences and books of your school, from your uschool server.",
                textAlign = TextAlign.Center,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedTextField(
                value = server,
                onValueChange = { server = it },
                label = { Text("Server") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                modifier = Modifier.widthIn(max = 480.dp).fillMaxWidth(),
            )
            error?.let { Text(it, color = MaterialTheme.colorScheme.error, textAlign = TextAlign.Center) }
            Button(
                enabled = !busy && server.isNotBlank(),
                onClick = {
                    busy = true
                    error = null
                    scope.launch {
                        try {
                            CustomTabsIntent.Builder().build().launchUrl(context, OAuth.start(api, server))
                        } catch (e: Exception) {
                            error = message(e)
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text(if (busy) "Signing in…" else "Sign in") }
        }
    }
}

private data class Tab(val route: Any, val type: KClass<*>, val label: String, val on: ImageVector, val off: ImageVector)

private val tabs = listOf(
    Tab(Nav.Courses, Nav.Courses::class, "Courses", Icons.Filled.School, Icons.Outlined.School),
    Tab(Nav.Schedule, Nav.Schedule::class, "Timetable", Icons.Filled.CalendarMonth, Icons.Outlined.CalendarMonth),
    Tab(Nav.Tasks, Nav.Tasks::class, "Tasks", Icons.AutoMirrored.Filled.Assignment, Icons.AutoMirrored.Outlined.Assignment),
    Tab(Nav.Mail, Nav.Mail::class, "Mail", Icons.Filled.Mail, Icons.Outlined.Mail),
    Tab(Nav.Chats, Nav.Chats::class, "Chats", Icons.Filled.Chat, Icons.Outlined.Chat),
    Tab(Nav.More, Nav.More::class, "More", Icons.Filled.MoreHoriz, Icons.Outlined.MoreHoriz),
)

/** Bottom bar on phones, rail on tablets; each tab keeps its own back stack. */
@Composable
private fun Shell(opened: MutableStateFlow<Intent?>) {
    val nav = rememberNavController()
    val entry by nav.currentBackStackEntryAsState()
    val context = LocalContext.current
    val api = LocalApi.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    val open by opened.collectAsState()
    LaunchedEffect(open) {
        val intent = open ?: return@LaunchedEffect
        opened.value = null
        // on a cold start the NavHost gets its graph after this runs
        nav.currentBackStackEntryFlow.first()
        val id = intent.getStringExtra(Open.ID).orEmpty()
        val (tab, screen) = when (intent.getStringExtra(Open.KIND)) {
            "chat" -> Nav.Chats to Nav.Chat(id, intent.getStringExtra(Open.NAME).orEmpty())
            "mail" -> Nav.Mail to Nav.MailThread(id)
            "task" -> Nav.Tasks to taskRoute(id)
            "timetable" -> Nav.Schedule to Nav.Timetable(date = id)
            else -> return@LaunchedEffect
        }
        nav.navigate(tab) {
            popUpTo(nav.graph.findStartDestination().id) { saveState = true }
            launchSingleTop = true
        }
        nav.navigate(screen)
    }

    val badges = remember { mutableStateMapOf<KClass<*>, Int>() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(Unit) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                runCatching { badges[Nav.Chats::class] = api.get<List<Chat>>("/api/v1/microsoft/chats").count { it.unread } }
                runCatching { badges[Nav.Mail::class] = api.get<Count>("/api/v1/microsoft/mail/unread").count }
                delay(60_000)
            }
        }
    }

    NavigationSuiteScaffold(
        navigationSuiteItems = {
            tabs.forEach { tab ->
                val selected = entry?.destination?.hierarchy?.any { it.hasRoute(tab.type) } == true
                item(
                    selected = selected,
                    onClick = {
                        nav.navigate(tab.route) {
                            popUpTo(nav.graph.findStartDestination().id) { saveState = true }
                            launchSingleTop = true
                            restoreState = !selected
                        }
                    },
                    icon = {
                        val count = badges[tab.type] ?: 0
                        BadgedBox(badge = { if (count > 0) Badge { Text(if (count > 99) "99+" else "$count") } }) {
                            Icon(if (selected) tab.on else tab.off, null)
                        }
                    },
                    label = { Text(tab.label) },
                )
            }
        },
    ) { Nav(nav) }
}
