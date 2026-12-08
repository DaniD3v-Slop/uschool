package vip.danidev.uschool.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.Tag
import androidx.compose.material.icons.filled.VideoCall
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Badge
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil3.compose.AsyncImage
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import vip.danidev.uschool.Alert
import vip.danidev.uschool.Chat
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Message
import vip.danidev.uschool.Messages
import vip.danidev.uschool.Notify

@Composable
fun ChatList(open: (Chat) -> Unit, back: (() -> Unit)? = null) {
    val load = rememberLoad { fetch<List<Chat>>("/api/v1/microsoft/chats", it) }
    var showHidden by remember { mutableStateOf(false) }
    Screen("Chats", back) { modifier ->
        Loaded(load, modifier) { chats ->
            // a channel's own name and place belong to its team, so channels only rename and hide here
            val kind = { c: Chat -> if (c.kind == "channel") "channel" else "chat" }
            val (hidden, shown) = chats.prefs("chat") { Pref(kind(it), it.id, it.name, it.original, it.hidden) }.partition { it.second.hidden }
            val order = chats.filter { kind(it) == "chat" }.map { it.id }
            val shownIds = shown.filter { it.second.kind == "chat" }.map { it.second.id }
            LazyColumn(Modifier.fillMaxSize()) {
                items(shown, key = { it.first.id }) { (c, p) ->
                    PrefRow(p, { open(c.copy(name = p.name)) }, { load.refresh() }, order.takeIf { p.kind == "chat" }, shownIds) { ChatRow(c.copy(name = p.name), it) }
                }
                if (shown.isEmpty()) item { Empty("No chats yet") }
                if (hidden.isNotEmpty()) {
                    item { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                    if (showHidden) items(hidden, key = { "h" + it.first.id }) { (c, p) ->
                        PrefRow(p, { open(c.copy(name = p.name)) }, { load.refresh() }) { ChatRow(c.copy(name = p.name), it) }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChatRow(chat: Chat, modifier: Modifier) {
    val bold = if (chat.unread) FontWeight.Bold else FontWeight.Normal
    ListItem(
        modifier = modifier,
        leadingContent = { Avatar(chat.name, chat.kind) },
        headlineContent = { Text(chat.name, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = bold) },
        supportingContent = chat.last?.let { last ->
            {
                val who = if (last.mine) "You" else last.from.substringBefore(' ')
                Text("$who: ${last.text.ifBlank { "Attachment" }}", maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = bold)
            }
        },
        trailingContent = {
            Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(short(chat.last?.time), style = MaterialTheme.typography.labelSmall)
                if (chat.unread) Badge()
            }
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface),
    )
}

@Composable
fun Avatar(name: String, kind: String = "chat") {
    Surface(Modifier.size(44.dp), shape = CircleShape, color = MaterialTheme.colorScheme.primaryContainer) {
        Box(contentAlignment = Alignment.Center) {
            when (kind) {
                "channel" -> Icon(Icons.Filled.Tag, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
                "meeting" -> Icon(Icons.Filled.VideoCall, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
                else -> {
                    val letters = name.split(' ', ',').filter { it.isNotBlank() }.take(2).joinToString("") { it.take(1) }
                    if (letters.isBlank()) Icon(Icons.Filled.Groups, null) else Text(letters.uppercase(), style = MaterialTheme.typography.titleSmall)
                }
            }
        }
    }
}

/** A chat, channel or meeting chat: older pages load at the top, the newest message is marked read. */
@Composable
fun ChatScreen(route: Nav.Chat, back: () -> Unit, team: (String, String) -> Unit = { _, _ -> }) {
    val path = "/api/v1/microsoft/chats/${enc(route.id)}/messages"
    val older = remember { mutableStateOf<String?>(null) }
    val load = rememberLoad(route.id) { _ ->
        val page = get<Messages>(path)
        older.value = page.cursor
        Fetched(page.messages, false)
    }
    val act = rememberAction()
    var draft by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<Message?>(null) }
    // editing borrows the field: the unsent draft comes back afterwards
    var kept by remember { mutableStateOf("") }
    var deleting by remember { mutableStateOf<Message?>(null) }
    val list = rememberLazyListState()

    val context = LocalContext.current
    LaunchedEffect(load.value?.lastOrNull()?.id) {
        val last = load.value?.lastOrNull() ?: return@LaunchedEffect
        list.scrollToItem(load.value!!.size)
        act { run("POST", "/api/v1/microsoft/chats/${enc(route.id)}/read", buildJsonObject { put("messageId", JsonPrimitive(last.id)) }) }
        Notify.clear(context, Alert.Chats, route.id)
    }

    val channels = @Composable {
        if (route.team.isNotEmpty()) {
            androidx.compose.material3.IconButton(onClick = { team(route.team, route.teamName) }) {
                Icon(Icons.Filled.Tag, "Channels and assignments")
            }
        }
    }
    Screen(route.name, back, channels) { modifier ->
        Column(modifier.fillMaxSize().imePadding()) {
            Loaded(load, Modifier.weight(1f)) { messages ->
                LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp)) {
                    older.value?.let { cursor ->
                        item {
                            TextButton(onClick = {
                                act {
                                    val page = get<Messages>("$path?cursor=${enc(cursor)}")
                                    older.value = page.cursor
                                    load.value = page.messages + (load.value ?: emptyList())
                                }
                            }, Modifier.fillMaxWidth()) { Text("Older messages") }
                        }
                    }
                    items(messages, key = { it.id }) { m ->
                        Bubble(m, edit = {
                            if (editing == null) kept = draft
                            editing = m
                            draft = html(m.html).text.trim()
                        }, delete = { deleting = m })
                    }
                }
            }
            HorizontalDivider()
            editing?.let {
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Filled.Edit, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.primary)
                    Text("Editing message", Modifier.weight(1f).padding(start = 8.dp), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                    IconButton(onClick = {
                        editing = null
                        draft = kept
                    }) { Icon(Icons.Filled.Close, "Stop editing") }
                }
            }
            Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = draft,
                    onValueChange = { draft = it },
                    placeholder = { Text("Message") },
                    modifier = Modifier.weight(1f),
                    maxLines = 5,
                    shape = RoundedCornerShape(24.dp),
                )
                FilledIconButton(
                    enabled = draft.isNotBlank() && !sending,
                    modifier = Modifier.padding(start = 8.dp),
                    onClick = {
                        val text = draft
                        val edited = editing
                        sending = true
                        act {
                            try {
                                val body = buildJsonObject { put("text", JsonPrimitive(text)) }
                                if (edited == null) run("POST", path, body) else run("PUT", "$path/${enc(edited.id)}", body)
                                draft = if (edited == null) "" else kept
                                editing = null
                                load.refresh()
                            } finally {
                                sending = false
                            }
                        }
                    },
                ) {
                    if (editing == null) Icon(Icons.AutoMirrored.Filled.Send, "Send") else Icon(Icons.Filled.Check, "Save")
                }
            }
        }
    }

    deleting?.let { m ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete message?") },
            text = { Text("It disappears for everyone in the chat.") },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    act {
                        run("DELETE", "$path/${enc(m.id)}")
                        load.refresh()
                    }
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }
}

private val imgSrc = Regex("<img[^>]*src=\"([^\"]+)\"")

/** One message; a long press on an own one offers editing and deleting it. */
@Composable
private fun Bubble(m: Message, edit: () -> Unit, delete: () -> Unit) {
    val api = LocalApi.current
    val context = LocalContext.current
    val open = rememberOpener()
    val colors = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth().padding(vertical = 4.dp),
        horizontalAlignment = if (m.mine) Alignment.End else Alignment.Start,
    ) {
        if (!m.mine) Text(m.from, style = MaterialTheme.typography.labelMedium, color = colors.primary, modifier = Modifier.padding(start = 12.dp, bottom = 2.dp))
        var menu by remember { mutableStateOf(false) }
        val own = m.mine && !m.deleted
        Surface(
            color = if (m.mine) colors.primaryContainer else colors.surfaceContainerHigh,
            shape = RoundedCornerShape(20.dp),
            modifier = Modifier.widthIn(max = 340.dp).clip(RoundedCornerShape(20.dp)).combinedClickable(enabled = own, onLongClick = { menu = true }) {},
        ) {
            DropdownMenu(menu, { menu = false }) {
                // the new text replaces the whole message, so only text is editable
                if (m.cards.isEmpty() && m.files.isEmpty()) {
                    DropdownMenuItem({ Text("Edit") }, {
                        menu = false
                        edit()
                    }, leadingIcon = { Icon(Icons.Filled.Edit, null) })
                }
                DropdownMenuItem({ Text("Delete") }, {
                    menu = false
                    delete()
                }, leadingIcon = { Icon(Icons.Filled.Delete, null) })
            }
            Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                m.subject?.takeIf { it.isNotBlank() }?.let { Text(it, fontWeight = FontWeight.Bold) }
                when {
                    m.deleted -> Text("Deleted", color = colors.onSurfaceVariant)
                    m.html.isNotBlank() -> Text(html(m.html))
                }
                imgSrc.findAll(m.html).forEach { match ->
                    val src = match.groupValues[1].replace("&amp;", "&")
                    val model = if (src.startsWith("/")) api.url(src) else src
                    var zoomed by remember { mutableStateOf(false) }
                    AsyncImage(
                        model = model,
                        contentDescription = null,
                        contentScale = ContentScale.FillWidth,
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable { zoomed = true },
                    )
                    if (zoomed) ImageViewer(model) { zoomed = false }
                }
                m.cards.forEach { card ->
                    card.blocks.forEach { b ->
                        Text(b.text, fontWeight = if (b.bold) FontWeight.Bold else null, color = if (b.subtle) colors.onSurfaceVariant else colors.onSurface)
                    }
                    card.actions.forEach { a -> AssistChip(onClick = { openLink(context, a.url) }, label = { Text(a.title) }) }
                }
                m.files.forEach { f ->
                    AssistChip(
                        onClick = { f.url?.let { if (it.startsWith("/")) open(it, f.name) else openLink(context, it) } },
                        label = { Text(f.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        leadingIcon = { Icon(Icons.Filled.AttachFile, null) },
                    )
                }
            }
        }
        Text(
            listOfNotNull(short(m.time), "edited".takeIf { m.edited }).joinToString(" · "),
            style = MaterialTheme.typography.labelSmall,
            color = colors.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
        )
    }
}

/** An image over the whole screen that pinches to zoom; a tap or back closes it. */
@Composable
private fun ImageViewer(model: Any, dismiss: () -> Unit) {
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    val zoom = rememberTransformableState { z, pan, _ ->
        scale = (scale * z).coerceIn(1f, 5f)
        offset = if (scale == 1f) Offset.Zero else offset + pan
    }
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Box(
            Modifier.fillMaxSize().background(Color.Black).transformable(zoom).clickable(onClick = dismiss),
            contentAlignment = Alignment.Center,
        ) {
            AsyncImage(
                model,
                null,
                Modifier.fillMaxWidth().graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y
                },
                contentScale = ContentScale.Fit,
            )
        }
    }
}
