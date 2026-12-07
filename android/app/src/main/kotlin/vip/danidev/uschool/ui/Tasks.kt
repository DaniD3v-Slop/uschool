package vip.danidev.uschool.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.UploadFile
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.RequestBody.Companion.toRequestBody
import vip.danidev.uschool.Api
import vip.danidev.uschool.MoodleAssignment
import vip.danidev.uschool.Page
import vip.danidev.uschool.Resource
import vip.danidev.uschool.Task
import vip.danidev.uschool.TeamsAssignment
import vip.danidev.uschool.Upload
import java.time.Instant

@Composable
fun TaskList(nav: NavHostController) {
    val load = rememberLoad { fetch<Page<Task>>("/api/v1/tasks", it) }
    var done by rememberSaveable { mutableStateOf(false) }
    var showHidden by rememberSaveable { mutableStateOf(false) }
    Screen("Assignments") { modifier ->
        Loaded(load, modifier) { page ->
            val now = Instant.now()
            val (hidden, shown) = page.items.filter { t ->
                val open = t.state == "open" && (instant(t.closes)?.isAfter(now) ?: true)
                open != done
            }.prefs("task") { Pref("task", it.id, it.title, it.original, it.hidden) }.partition { it.second.hidden }
            val row = @Composable { t: Task, p: Pref ->
                PrefRow(p, { openTask(nav, t) }, { load.refresh() }) { TaskRow(t.copy(title = p.name), it) { openTask(nav, t) } }
            }
            LazyColumn(Modifier.fillMaxSize()) {
                item {
                    Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilterChip(!done, { done = false }, label = { Text("To do") })
                        FilterChip(done, { done = true }, label = { Text("Done and closed") })
                    }
                }
                page.failed.forEach { item { Failed(it.service, it.detail) } }
                items(if (done) shown.reversed() else shown, key = { it.first.id }) { (t, p) -> row(t, p) }
                if (shown.isEmpty()) item { Empty(if (done) "Nothing here yet" else "Nothing to do") }
                if (hidden.isNotEmpty()) {
                    item { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                    if (showHidden) items(hidden, key = { "h" + it.first.id }) { (t, p) -> row(t, p) }
                }
            }
        }
    }
}

fun openTask(nav: NavHostController, t: Task) = nav.navigate(taskRoute(t.id))

/** The screen of a task id: `teams:{class}:{id}` or `moodle:{course}:{cmid}`. */
fun taskRoute(id: String): Any {
    val parts = id.split(':')
    return if (parts[0] == "teams") Nav.TeamsAssignment(parts[1], parts[2]) else Nav.MoodleAssignment(parts[2].toLong(), parts[1].toLong())
}

@Composable
fun TaskRow(t: Task, onClick: () -> Unit) = TaskRow(t, Modifier.clickable(onClick = onClick), onClick)

@Composable
fun TaskRow(t: Task, modifier: Modifier, onClick: () -> Unit = {}) {
    val late = t.state == "open" && instant(t.due)?.isBefore(Instant.now()) == true
    ListItem(
        modifier = modifier,
        headlineContent = { Text(t.title, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        supportingContent = { Text(t.course.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        overlineContent = t.due?.let { { Text("Due ${long(it)}", color = if (late) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant) } },
        trailingContent = if (t.state == "open") null else { { SuggestionChip(onClick = onClick, label = { Text(stateLabel(t.state)) }) } },
    )
}

private fun stateLabel(s: String) = when (s) {
    "open" -> "Open"
    "submitted" -> "Handed in"
    "returned" -> "Returned"
    "graded" -> "Graded"
    else -> s
}

/** Reads a picked document into memory with its display name. */
suspend fun readPicked(context: Context, uri: Uri): Triple<String, String, ByteArray> = withContext(Dispatchers.IO) {
    val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    } ?: "file"
    val type = context.contentResolver.getType(uri) ?: "application/octet-stream"
    Triple(name, type, context.contentResolver.openInputStream(uri)!!.use { it.readBytes() })
}

/** A file picker whose pick goes through [upload] with the snackbar for failures. */
@Composable
fun rememberUpload(upload: suspend Api.(name: String, type: String, bytes: ByteArray) -> Unit): () -> Unit {
    val context = LocalContext.current
    val act = rememberAction()
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) act {
            val (name, type, bytes) = readPicked(context, uri)
            upload(name, type, bytes)
        }
    }
    return { picker.launch(arrayOf("*/*")) }
}

@Composable
fun TeamsAssignmentScreen(route: Nav.TeamsAssignment, back: () -> Unit) {
    val path = "/api/v1/microsoft/assignments/${enc(route.classId)}/${enc(route.id)}"
    val load = rememberLoad(route.id) { fetch<TeamsAssignment>(path, it) }
    val act = rememberAction()
    val add = rememberUpload { name, type, bytes ->
        call("POST", "$path/files?name=${enc(name)}", bytes.toRequestBody(type.toMediaTypeOrNull())).close()
        load.refresh()
    }
    Screen(load.value?.title ?: "Assignment", back) { modifier ->
        Loaded(load, modifier) { a ->
            val sub = a.submission
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(a.className, color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
                Dates(a.due, a.closes, a.points?.let { "${fmt(it)} points" })
                if (a.instructions.isNotBlank()) Text(html(a.instructions))
                Resources("Material", a.resources)
                ElevatedCard(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("My work", style = MaterialTheme.typography.titleMedium)
                        Text(
                            listOfNotNull(
                                sub?.status,
                                sub?.submitted?.let { "handed in ${long(it)}" },
                                sub?.returned?.let { "returned ${long(it)}" },
                                sub?.points?.let { "${fmt(it)} points" },
                            ).joinToString(" · ").ifBlank { "Not started" },
                        )
                        sub?.feedback?.forEach { Text(html(it), style = MaterialTheme.typography.bodyMedium) }
                        Resources(null, sub?.resources.orEmpty(), remove = if (a.canEdit == true) { r ->
                            act {
                                run("DELETE", "$path/files/${enc(r.id.orEmpty())}")
                                load.refresh()
                            }
                        } else null)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (a.canEdit == true) {
                                OutlinedButton(onClick = add) {
                                    Icon(Icons.Filled.UploadFile, null)
                                    Text("Add file", Modifier.padding(start = 8.dp))
                                }
                                Button(onClick = { act { run("POST", "$path/turn-in"); load.refresh() } }) { Text("Hand in") }
                            }
                            if (a.canUndo == true) OutlinedButton(onClick = { act { run("POST", "$path/undo-turn-in"); load.refresh() } }) { Text("Undo hand in") }
                        }
                    }
                }
            }
        }
    }
}

fun fmt(d: Double) = if (d % 1.0 == 0.0) d.toLong().toString() else d.toString()

@Composable
private fun Dates(due: String?, closes: String?, extra: String? = null) {
    val now = Instant.now()
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        due?.let { AssistChip(onClick = {}, label = { Text("Due ${long(it)}") }) }
        closes?.takeIf { it != due }?.let {
            AssistChip(onClick = {}, label = { Text((if (instant(it)?.isBefore(now) == true) "Closed " else "Closes ") + long(it)) })
        }
        extra?.let { AssistChip(onClick = {}, label = { Text(it) }) }
    }
}

@Composable
private fun Resources(title: String?, list: List<Resource>, remove: ((Resource) -> Unit)? = null) {
    if (list.isEmpty()) return
    val open = rememberOpener()
    val context = LocalContext.current
    Column {
        title?.let { Text(it, style = MaterialTheme.typography.titleMedium) }
        list.forEach { r ->
            ListItem(
                modifier = Modifier.clickable {
                    when {
                        r.file != null -> open("/api/v1/files/${enc(r.file)}", r.name)
                        r.url != null -> openLink(context, r.url)
                    }
                },
                leadingContent = { Icon(if (r.file != null) Icons.AutoMirrored.Filled.InsertDriveFile else Icons.Filled.Link, null) },
                headlineContent = { Text(r.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                trailingContent = remove?.let { { IconButton(onClick = { it(r) }) { Icon(Icons.Filled.Close, "Remove") } } },
            )
        }
    }
}

@Composable
fun MoodleAssignmentScreen(route: Nav.MoodleAssignment, back: () -> Unit) {
    val q = "?course=${route.course}"
    val path = "/api/v1/moodle/assignments/${route.cmid}"
    val load = rememberLoad(route.cmid) { fetch<MoodleAssignment>("$path$q", it) }
    val act = rememberAction()
    val change: suspend Api.(add: List<String>, remove: List<String>) -> Unit = { add, remove ->
        load.value = send<MoodleAssignment>(
            "POST",
            "$path/submission$q",
            buildJsonObject {
                put("add", JsonArray(add.map(::JsonPrimitive)))
                put("remove", JsonArray(remove.map(::JsonPrimitive)))
            },
        )
    }
    val add = rememberUpload { name, type, bytes ->
        val upload = json.decodeFromString<Upload>(
            call("POST", "/api/v1/uploads?name=${enc(name)}", bytes.toRequestBody(type.toMediaTypeOrNull())).use { it.body.string() },
        )
        change(listOf(upload.id), emptyList())
    }
    val open = rememberOpener()
    Screen(load.value?.name ?: "Assignment", back) { modifier ->
        Loaded(load, modifier) { a ->
            val sub = a.submission
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (a.course.isNotBlank()) Text(a.course, color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
                Dates(a.due, a.cutoff)
                if (a.description.isNotBlank()) Text(html(a.description))
                a.attachments.forEach { f ->
                    ListItem(
                        modifier = Modifier.clickable { open(filePath(f), f.name) },
                        leadingContent = { Icon(Icons.AutoMirrored.Filled.InsertDriveFile, null) },
                        headlineContent = { Text(f.name) },
                    )
                }
                ElevatedCard(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("My submission", style = MaterialTheme.typography.titleMedium)
                        Text(listOfNotNull(sub?.status, sub?.grading?.ifBlank { null }).joinToString(" · ").ifBlank { "Nothing handed in" })
                        if (sub?.text?.isNotBlank() == true) Text(html(sub.text))
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            sub?.files.orEmpty().forEach { f ->
                                InputChip(
                                    selected = false,
                                    onClick = { open(filePath(f), f.name) },
                                    label = { Text(f.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                    trailingIcon = if (sub?.canEdit == true) {
                                        { Icon(Icons.Filled.Close, "Remove", Modifier.clickable { act { change(emptyList(), listOf(f.name)) } }) }
                                    } else null,
                                )
                            }
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            if (sub?.canEdit == true && a.files) OutlinedButton(onClick = add) {
                                Icon(Icons.Filled.UploadFile, null)
                                Text("Add file", Modifier.padding(start = 8.dp))
                            }
                            if (sub?.needsSubmit == true && a.submitButton) Button(onClick = {
                                act { load.value = send<MoodleAssignment>("POST", "$path/submit$q") }
                            }) { Text("Submit for grading") }
                        }
                    }
                }
                a.feedback?.let { fb ->
                    ElevatedCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text("Feedback", style = MaterialTheme.typography.titleMedium)
                            if (fb.grade.isNotBlank()) Text("Grade: ${fb.grade}")
                            if (fb.comments.isNotBlank()) Text(html(fb.comments))
                            fb.files.forEach { f -> Text(f.name, color = MaterialTheme.colorScheme.primary, modifier = Modifier.clickable { open(filePath(f), f.name) }) }
                        }
                    }
                }
            }
        }
    }
}
