package vip.danidev.uschool.ui

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.MenuBook
import androidx.compose.material.icons.filled.EventBusy
import androidx.compose.material.icons.filled.Chat
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.Button
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import vip.danidev.uschool.Chat
import vip.danidev.uschool.Device
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Me
import vip.danidev.uschool.Notify

@Composable
fun MoreList(nav: NavHostController) {
    val unread = rememberLoad { fetch<List<Chat>>("/api/v1/microsoft/chats", it) }.value?.count { it.unread } ?: 0
    Screen("More") { modifier ->
        Column(modifier) {
            listOf(
                Triple("Chats", Icons.Filled.Chat, Nav.ChatList),
                Triple("Subjects", Icons.Filled.Palette, Nav.SubjectList),
                Triple("Absences", Icons.Filled.EventBusy, Nav.Absences),
                Triple("Books", Icons.AutoMirrored.Filled.MenuBook, Nav.Books),
                Triple("Settings", Icons.Filled.Settings, Nav.Settings),
            ).forEach { (label, icon, route) ->
                ListItem(
                    modifier = Modifier.clickable { nav.navigate(route) },
                    leadingContent = { Icon(icon, null) },
                    headlineContent = { Text(label) },
                    trailingContent = {
                        if (route == Nav.ChatList && unread > 0) Badge { Text(if (unread > 99) "99+" else "$unread") }
                        else Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
                    },
                )
            }
        }
    }
}

private data class Field(val key: String, val label: String, val value: String = "", val secret: Boolean = false)

@Composable
fun SettingsScreen(back: () -> Unit) {
    val api = LocalApi.current
    val load = rememberLoad { Fetched(get<Me>("/api/v1/me"), false) }
    val act = rememberAction()
    var form by remember { mutableStateOf<Pair<String, List<Field>>?>(null) }
    var device by remember { mutableStateOf<Device?>(null) }

    LaunchedEffect(device) {
        while (device != null) {
            delay(3000)
            act {
                val me = get<Me>("/api/v1/me")
                load.value = me
                if (me.connections.microsoft.connected || me.connections.microsoft.device?.state != "pending") device = null
            }
        }
    }

    Screen("Settings", back) { modifier ->
        Loaded(load, modifier) { me ->
            val c = me.connections
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                ElevatedCard(Modifier.fillMaxWidth()) {
                    ListItem(
                        headlineContent = { Text(me.account.name.ifBlank { "Signed in" }) },
                        supportingContent = { Text(listOf(me.account.email, api.session.server).filter { it.isNotBlank() }.joinToString("\n")) },
                    )
                }
                val context = LocalContext.current
                ElevatedCard(Modifier.fillMaxWidth()) {
                    ListItem(
                        modifier = Modifier.clickable {
                            context.startActivity(Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, context.packageName))
                        },
                        headlineContent = { Text("Notifications") },
                        supportingContent = { Text("Chats, mail, assignments and timetable changes, checked every 15 minutes. Mute each kind here.") },
                        trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                    )
                    TextButton(onClick = { Notify.now(context) }, modifier = Modifier.padding(start = 8.dp, bottom = 8.dp)) { Text("Check now") }
                }
                Text("Connections", style = MaterialTheme.typography.titleMedium)
                Connection(
                    "Microsoft",
                    "Teams, assignments and mail",
                    when {
                        c.microsoft.connected -> "Connected"
                        c.microsoft.device?.state == "pending" -> "Waiting for the code"
                        c.microsoft.device?.state == "failed" -> "Sign-in failed"
                        c.microsoft.device?.state == "expired" -> "Code expired"
                        else -> "Not connected"
                    },
                    c.microsoft.connected,
                    connect = { act { device = send<Device>("POST", "/api/v1/connections/microsoft/device") } },
                    disconnect = { act { run("DELETE", "/api/v1/connections/microsoft"); load.refresh() } },
                )
                Connection(
                    "WebUntis",
                    "Absences",
                    status(c.untis.connected, c.untis.blocked, c.untis.user),
                    c.untis.connected,
                    connect = {
                        form = "untis" to listOf(
                            Field("server", "Server or login URL", c.untis.server),
                            Field("school", "School", c.untis.school),
                            Field("user", "User", c.untis.user),
                            Field("password", "Password", secret = true),
                        )
                    },
                    disconnect = { act { run("DELETE", "/api/v1/connections/untis"); load.refresh() } },
                )
                Connection(
                    "Moodle",
                    "Courses and assignments",
                    status(c.moodle.connected, c.moodle.blocked, c.moodle.user),
                    c.moodle.connected,
                    connect = { form = "moodle" to listOf(Field("user", "User", c.moodle.user), Field("password", "Password", secret = true)) },
                    disconnect = { act { run("DELETE", "/api/v1/connections/moodle"); load.refresh() } },
                )
                Connection(
                    "digi4school",
                    "Books",
                    status(c.digi4school.connected, c.digi4school.blocked, c.digi4school.user),
                    c.digi4school.connected,
                    connect = { form = "digi4school" to listOf(Field("user", "Email", c.digi4school.user), Field("password", "Password", secret = true)) },
                    disconnect = { act { run("DELETE", "/api/v1/connections/digi4school"); load.refresh() } },
                )
                OutlinedButton(onClick = { api.session.signOut() }, Modifier.fillMaxWidth()) {
                    Icon(Icons.AutoMirrored.Filled.Logout, null)
                    Text("Sign out of this phone", Modifier.padding(start = 8.dp))
                }
            }
        }
    }

    form?.let { (service, fields) -> LoginDialog(service, fields, { form = null }) { values ->
        act {
            run("PUT", "/api/v1/connections/$service", buildJsonObject { values.forEach { (k, v) -> put(k, JsonPrimitive(v)) } })
            form = null
            load.refresh()
        }
    } }

    device?.let { d -> DeviceDialog(d) { device = null } }
}

private fun status(connected: Boolean, blocked: Boolean, user: String) = when {
    blocked -> "Login rejected: sign in again"
    connected -> "Connected as $user"
    else -> "Not connected"
}

@Composable
private fun Connection(name: String, what: String, status: String, connected: Boolean, connect: () -> Unit, disconnect: () -> Unit) {
    var confirm by remember { mutableStateOf(false) }
    ElevatedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(name, style = MaterialTheme.typography.titleMedium)
            Text(what, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(status)
            androidx.compose.foundation.layout.Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top = 8.dp)) {
                Button(onClick = connect) { Text(if (connected) "Change login" else "Connect") }
                if (connected) OutlinedButton(onClick = { confirm = true }) { Text("Disconnect") }
            }
        }
    }
    if (confirm) AlertDialog(
        onDismissRequest = { confirm = false },
        title = { Text("Disconnect $name?") },
        text = { Text("uschool forgets the login. What it fetched stays.") },
        confirmButton = { TextButton(onClick = { confirm = false; disconnect() }) { Text("Disconnect") } },
        dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } },
    )
}

/** One attempt per tap: a login the service rejects is shown, never retried. */
@Composable
private fun LoginDialog(service: String, fields: List<Field>, dismiss: () -> Unit, submit: (Map<String, String>) -> Unit) {
    val values = remember { fields.associate { it.key to mutableStateOf(it.value) } }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Sign in to ${serviceName(service)}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                fields.forEach { f ->
                    var v by values.getValue(f.key)
                    OutlinedTextField(
                        v,
                        { v = it },
                        Modifier.fillMaxWidth(),
                        label = { Text(f.label) },
                        singleLine = true,
                        visualTransformation = if (f.secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
                        keyboardOptions = KeyboardOptions(keyboardType = if (f.secret) KeyboardType.Password else KeyboardType.Text),
                    )
                }
            }
        },
        confirmButton = { TextButton(onClick = { submit(values.mapValues { it.value.value }) }) { Text("Sign in") } },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}

@Composable
private fun DeviceDialog(d: Device, dismiss: () -> Unit) {
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Sign in to Microsoft") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("Enter this code at Microsoft's page and sign in with the school account:")
                Text(d.userCode, style = MaterialTheme.typography.headlineMedium)
            }
        },
        confirmButton = {
            TextButton(onClick = {
                clipboard.nativeClipboard.setPrimaryClip(android.content.ClipData.newPlainText("code", d.userCode))
                openLink(context, d.url)
            }) { Text("Copy code and open") }
        },
        dismissButton = { TextButton(onClick = dismiss) { Text("Close") } },
    )
}
