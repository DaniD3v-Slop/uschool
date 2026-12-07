package vip.danidev.uschool.ui

import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalContext
import vip.danidev.uschool.Notify
import vip.danidev.uschool.Alert
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Forward
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.ReplyAll
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Flag
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Badge
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.RequestBody.Companion.toRequestBody
import vip.danidev.uschool.Address
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Mail
import vip.danidev.uschool.MailSummary
import vip.danidev.uschool.MailThread
import vip.danidev.uschool.Mails
import vip.danidev.uschool.Upload

private val folders = listOf("inbox" to "Inbox", "sent" to "Sent", "archive" to "Archive")

@Composable
fun MailList(nav: NavHostController, back: () -> Unit) {
    var folder by rememberSaveable { mutableStateOf("inbox") }
    var query by rememberSaveable { mutableStateOf("") }
    var searched by rememberSaveable { mutableStateOf("") }
    val more = remember { mutableStateOf<String?>(null) }
    val base = "/api/v1/microsoft/mail?folder=$folder&q=${enc(searched)}"
    val load = rememberLoad(folder, searched) { fresh ->
        val page = fetch<Mails>(base, fresh)
        more.value = page.value.cursor
        Fetched(page.value.messages, page.stale)
    }
    val act = rememberAction()
    Screen(
        "Mail",
        back,
        fab = {
            ExtendedFloatingActionButton(
                onClick = { nav.navigate(Nav.Compose("new")) },
                icon = { Icon(Icons.Filled.Edit, null) },
                text = { Text("Write") },
            )
        },
    ) { modifier ->
        Column(modifier) {
            OutlinedTextField(
                value = query,
                onValueChange = { query = it },
                placeholder = { Text("Search mail") },
                leadingIcon = { Icon(Icons.Filled.Search, null) },
                trailingIcon = if (searched.isNotEmpty()) { { IconButton(onClick = { query = ""; searched = "" }) { Icon(Icons.Filled.Close, "Clear") } } } else null,
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { searched = query.trim() }),
                shape = MaterialTheme.shapes.extraLarge,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
            )
            Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                folders.forEach { (key, label) -> FilterChip(folder == key, { folder = key }, label = { Text(label) }) }
            }
            Loaded(load) { mails ->
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 88.dp)) {
                    items(mails, key = { it.id }) { m -> MailRow(m, folder == "sent") { nav.navigate(Nav.MailThread(m.id)) } }
                    if (mails.isEmpty()) item { Empty(if (searched.isEmpty()) "No mail" else "Nothing found") }
                    more.value?.let { cursor ->
                        item {
                            TextButton(onClick = {
                                act {
                                    val page = get<Mails>("$base&cursor=${enc(cursor)}")
                                    more.value = page.cursor
                                    load.value = (load.value ?: emptyList()) + page.messages
                                }
                            }, Modifier.fillMaxWidth()) { Text("More") }
                        }
                    }
                }
            }
        }
    }
}

private fun who(a: Address) = a.name.ifBlank { a.address }

private fun people(list: List<Address>) =
    list.take(3).joinToString { who(it) } + if (list.size > 3) " and ${list.size - 3} more" else ""

@Composable
private fun MailRow(m: MailSummary, sent: Boolean, onClick: () -> Unit) {
    val bold = if (m.read) FontWeight.Normal else FontWeight.Bold
    val name = if (sent) m.to.joinToString { who(it) } else who(m.from)
    ListItem(
        modifier = Modifier.clickable(onClick = onClick),
        leadingContent = { Avatar(name) },
        headlineContent = { Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = bold) },
        supportingContent = {
            Column {
                Text(m.subject.ifBlank { "(no subject)" }, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = bold)
                Text(m.preview, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
            }
        },
        trailingContent = {
            Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(short(m.time), style = MaterialTheme.typography.labelSmall)
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (m.flagged) Icon(Icons.Filled.Flag, "Flagged", tint = MaterialTheme.colorScheme.error)
                    if (m.attachments) Icon(Icons.Filled.AttachFile, "Attachments")
                    if (!m.read) Badge()
                }
            }
        },
    )
}

/** A conversation, oldest first; the newest mail is open and answers go to it. */
@Composable
fun MailThreadScreen(route: Nav.MailThread, nav: NavHostController) {
    val load = rememberLoad(route.id) { fetch<MailThread>("/api/v1/microsoft/mail/${enc(route.id)}/thread", it) }
    val context = LocalContext.current
    LaunchedEffect(load.value) { load.value?.messages?.forEach { Notify.clear(context, Alert.Mail, it.id) } }
    val last = load.value?.messages?.lastOrNull()
    val subject = load.value?.subject.orEmpty()
    fun answer(mode: String) {
        val m = last ?: return
        val to = when (mode) {
            "reply" -> listOf(m.from)
            "replyAll" -> listOf(m.from) + m.to + m.cc
            else -> emptyList()
        }.map { it.address }.distinct()
        nav.navigate(Nav.Compose(mode, m.id, to.joinToString(", "), ""))
    }
    Screen(
        subject.ifBlank { "Mail" },
        { nav.popBackStack() },
        actions = {
            if (last != null) {
                IconButton(onClick = { answer("reply") }) { Icon(Icons.AutoMirrored.Filled.Reply, "Reply") }
                IconButton(onClick = { answer("replyAll") }) { Icon(Icons.AutoMirrored.Filled.ReplyAll, "Reply all") }
                IconButton(onClick = { answer("forward") }) { Icon(Icons.AutoMirrored.Filled.Forward, "Forward") }
            }
        },
    ) { modifier ->
        Loaded(load, modifier) { thread ->
            val open = remember(thread) { mutableStateListOf(thread.messages.lastOrNull()?.id) }
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                thread.messages.forEach { m -> MailCard(m, m.id in open) { if (m.id in open) open.remove(m.id) else open.add(m.id) } }
            }
        }
    }
}

@Composable
private fun MailCard(m: Mail, expanded: Boolean, toggle: () -> Unit) {
    val opener = rememberOpener()
    ElevatedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.clickable(onClick = toggle).padding(16.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(who(m.from), Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                Text(short(m.time), style = MaterialTheme.typography.labelSmall)
            }
            if (expanded) {
                Text("To ${people(m.to)}", style = MaterialTheme.typography.bodySmall)
                if (m.cc.isNotEmpty()) Text("Cc ${people(m.cc)}", style = MaterialTheme.typography.bodySmall)
            }
        }
        if (expanded) {
            HtmlView(m.html, Modifier.fillMaxWidth().padding(horizontal = 8.dp))
            if (m.files.isNotEmpty()) FlowRow(Modifier.padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                m.files.forEach { f ->
                    AssistChip(
                        onClick = { opener(f.url, f.name) },
                        label = { Text(f.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        leadingIcon = { Icon(Icons.Filled.AttachFile, null) },
                    )
                }
            }
        }
    }
}

private fun escape(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;")

private fun addresses(s: String) = s.split(',', ';', ' ', '\n').map { it.trim() }.filter { it.isNotEmpty() }

@Composable
fun ComposeScreen(route: Nav.Compose, back: () -> Unit) {
    var to by rememberSaveable { mutableStateOf(route.to) }
    var cc by rememberSaveable { mutableStateOf("") }
    var subject by rememberSaveable { mutableStateOf(route.subject) }
    var body by rememberSaveable { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    val files = remember { mutableStateListOf<Pair<String, String>>() }
    val act = rememberAction()
    val attach = rememberUpload { name, type, bytes ->
        val upload = json.decodeFromString<Upload>(
            call("POST", "/api/v1/uploads?name=${enc(name)}", bytes.toRequestBody(type.toMediaTypeOrNull())).use { it.body.string() },
        )
        files.add(upload.id to name)
    }
    val title = when (route.mode) {
        "reply" -> "Reply"
        "replyAll" -> "Reply all"
        "forward" -> "Forward"
        else -> "New mail"
    }
    Screen(
        title,
        back,
        actions = {
            IconButton(onClick = attach) { Icon(Icons.Filled.AttachFile, "Attach") }
            IconButton(
                enabled = addresses(to).isNotEmpty() && !sending,
                onClick = {
                    sending = true
                    act {
                        try {
                            run(
                                "POST",
                                "/api/v1/microsoft/mail/compose",
                                buildJsonObject {
                                    put("mode", JsonPrimitive(route.mode))
                                    route.id?.let { put("id", JsonPrimitive(it)) }
                                    put("to", JsonArray(addresses(to).map(::JsonPrimitive)))
                                    put("cc", JsonArray(addresses(cc).map(::JsonPrimitive)))
                                    put("subject", JsonPrimitive(subject))
                                    put("html", JsonPrimitive(escape(body).replace("\n", "<br>")))
                                    put("files", JsonArray(files.map { JsonPrimitive(it.first) }))
                                },
                            )
                            back()
                        } finally {
                            sending = false
                        }
                    }
                },
            ) { Icon(Icons.AutoMirrored.Filled.Send, "Send") }
        },
    ) { modifier ->
        Column(modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(to, { to = it }, Modifier.fillMaxWidth(), label = { Text("To") })
            OutlinedTextField(cc, { cc = it }, Modifier.fillMaxWidth(), label = { Text("Cc") })
            OutlinedTextField(
                subject,
                { subject = it },
                Modifier.fillMaxWidth(),
                label = { Text("Subject") },
                placeholder = if (route.mode != "new") { { Text("Outlook's RE:/WG: subject") } } else null,
            )
            if (files.isNotEmpty()) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                files.forEach { f ->
                    InputChip(
                        selected = false,
                        onClick = { files.remove(f) },
                        label = { Text(f.second, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        trailingIcon = { Icon(Icons.Filled.Close, "Remove") },
                    )
                }
            }
            OutlinedTextField(body, { body = it }, Modifier.fillMaxWidth(), label = { Text("Message") }, minLines = 10)
            if (route.mode != "new") Text("Outlook adds the quoted mail below.", style = MaterialTheme.typography.bodySmall)
        }
    }
}
