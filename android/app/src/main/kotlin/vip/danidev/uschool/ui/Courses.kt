package vip.danidev.uschool.ui

import android.annotation.SuppressLint
import android.view.ViewGroup
import android.webkit.WebView
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.School
import androidx.compose.material.icons.automirrored.filled.Assignment
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.HowToVote
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Tag
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material.icons.filled.Palette
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.navigation.NavHostController
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import vip.danidev.uschool.ChannelFolder
import vip.danidev.uschool.Choice
import vip.danidev.uschool.Course
import vip.danidev.uschool.CourseDetail
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.FileLink
import vip.danidev.uschool.Folder
import vip.danidev.uschool.Html
import vip.danidev.uschool.Item
import vip.danidev.uschool.Module
import vip.danidev.uschool.Page
import vip.danidev.uschool.Task

@Composable
fun CourseList(nav: NavHostController) {
    val load = rememberLoad { fetch<Page<Course>>("/api/v1/courses", it) }
    var showHidden by rememberSaveable { mutableStateOf(false) }
    var subjectOf by remember { mutableStateOf<Pref?>(null) }
    Screen("Courses") { modifier ->
        Loaded(load, modifier) { page ->
            val (hidden, shown) = page.items.prefs("course") { Pref("course", it.id, it.name, it.original, it.hidden) }.partition { it.second.hidden }
            val order = page.items.map { it.id }
            val shownIds = shown.map { it.second.id }
            val row = @Composable { c: Course, p: Pref, inOrder: List<String>? ->
                PrefRow(
                    p,
                    onClick = {
                        val (source, id) = c.id.split(':', limit = 2)
                        val main = c.channels.prefs("channel") { Pref("channel", it.id, it.name, it.original, it.hidden) }
                            .map { it.second }.let { all -> all.firstOrNull { !it.hidden } ?: all.firstOrNull() }
                        when {
                            source != "teams" -> nav.navigate(Nav.MoodleCourse(id.toLong(), p.name))
                            main != null -> nav.navigate(Nav.Chat(main.id, "${p.name} › ${main.name}", id, p.name))
                            else -> nav.navigate(Nav.Team(id, p.name))
                        }
                    },
                    refresh = { load.refresh() },
                    order = inOrder,
                    shown = shownIds,
                    extra = { close ->
                        DropdownMenuItem({ Text("Subject") }, {
                            close()
                            subjectOf = p
                        }, leadingIcon = { Icon(Icons.Filled.Palette, null) })
                    },
                ) { modifier ->
                    ListItem(
                        modifier = modifier,
                        leadingContent = { Icon(if (c.source == "moodle") Icons.Filled.School else Icons.Filled.Groups, null) },
                        headlineContent = { Text(p.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                        supportingContent = { Text(if (c.source == "moodle") "Moodle" else "Teams · ${c.channels.size} " + if (c.channels.size == 1) "channel" else "channels") },
                        trailingContent = c.grade?.let { { Text(it, style = MaterialTheme.typography.labelLarge) } },
                    )
                }
            }
            LazyColumn(Modifier.fillMaxSize()) {
                page.failed.forEach { item { Failed(it.service, it.detail) } }
                items(shown, key = { it.first.id }) { (c, p) -> row(c, p, order) }
                if (page.items.isEmpty()) item { Empty("No courses: connect Microsoft or Moodle under More › Settings") }
                if (hidden.isNotEmpty()) {
                    item { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                    if (showHidden) items(hidden, key = { "h" + it.first.id }) { (c, p) -> row(c, p, null) }
                }
            }
        }
    }
    subjectOf?.let { SubjectPicker(it.id, it.name) { subjectOf = null } }
}

@Composable
fun Failed(service: String?, detail: String) {
    Card(Modifier.fillMaxWidth().padding(12.dp)) {
        Text("${serviceName(service)} failed: $detail", Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error)
    }
}

/** A Teams team: its channels, its files and its assignments. */
@Composable
fun TeamScreen(route: Nav.Team, nav: NavHostController) {
    val load = rememberLoad(route.id) { fresh ->
        val teams = fetch<List<vip.danidev.uschool.Channel>>("/api/v1/microsoft/teams", fresh)
        Fetched(teams.value.firstOrNull { it.id == route.id }, teams.stale)
    }
    val tasks = rememberLoad(route.id) { fresh ->
        val all = fetch<Page<Task>>("/api/v1/tasks", fresh)
        Fetched(all.value.items.filter { it.course.id == "teams:${route.id}" }, all.stale)
    }
    var tab by rememberSaveable { mutableStateOf(0) }
    var showHidden by rememberSaveable { mutableStateOf(false) }
    Screen(route.name, { nav.popBackStack() }) { modifier ->
        Column(modifier) {
            SecondaryTabRow(selectedTabIndex = tab) {
                Tab(tab == 0, { tab = 0 }, text = { Text("Channels") })
                Tab(tab == 1, { tab = 1 }, text = { Text("Assignments") })
            }
            if (tab == 0) Loaded(load) { team ->
                val all = team?.channels.orEmpty()
                val (hidden, shown) = all.prefs("channel") { Pref("channel", it.id, it.name, it.original, it.hidden) }.partition { it.second.hidden }
                val order = all.map { it.id }
                val shownIds = shown.map { it.second.id }
                val row = @Composable { p: Pref, inOrder: List<String>? ->
                    PrefRow(p, { nav.navigate(Nav.Chat(p.id, "${route.name} › ${p.name}", route.id, route.name)) }, { load.refresh() }, inOrder, shownIds, first = "Make default") { modifier ->
                        ListItem(
                            modifier = modifier,
                            leadingContent = { Icon(Icons.Filled.Tag, null) },
                            headlineContent = { Text(p.name) },
                            supportingContent = if (p.id == shownIds.firstOrNull()) ({ Text("Default: opens with the team") }) else null,
                            trailingContent = {
                                androidx.compose.material3.IconButton(onClick = { nav.navigate(Nav.ChannelFiles(route.id, p.id, p.name)) }) {
                                    Icon(Icons.Filled.Folder, "Files")
                                }
                            },
                        )
                    }
                }
                LazyColumn(Modifier.fillMaxSize()) {
                    items(shown, key = { it.first.id }) { row(it.second, order) }
                    if (hidden.isNotEmpty()) {
                        item { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                        if (showHidden) items(hidden, key = { "h" + it.first.id }) { row(it.second, null) }
                    }
                }
            } else Loaded(tasks) { list ->
                LazyColumn(Modifier.fillMaxSize()) {
                    items(list, key = { it.id }) { TaskRow(it) { openTask(nav, it) } }
                    if (list.isEmpty()) item { Empty("No assignments") }
                }
            }
        }
    }
}

@Composable
fun ChannelFilesScreen(route: Nav.ChannelFiles, nav: NavHostController) {
    val load = rememberLoad(route.channel) {
        fetch<ChannelFolder>("/api/v1/microsoft/teams/${enc(route.team)}/channels/${enc(route.channel)}/files", it)
    }
    Screen("Files · ${route.name}", { nav.popBackStack() }) { modifier ->
        Loaded(load, modifier) { ItemList(it.items, nav) }
    }
}

@Composable
fun DriveFolderScreen(route: Nav.DriveFolder, nav: NavHostController) {
    val load = rememberLoad(route.id) { fetch<Folder>("/api/v1/files/${enc(route.id)}/children", it) }
    Screen(route.name, { nav.popBackStack() }) { modifier ->
        Loaded(load, modifier) { ItemList(it.items, nav) }
    }
}

@Composable
private fun ItemList(items: List<Item>, nav: NavHostController) {
    val open = rememberOpener()
    LazyColumn(Modifier.fillMaxSize()) {
        items(items, key = { it.id }) { item ->
            ListItem(
                modifier = Modifier.clickable {
                    if (item.folder) nav.navigate(Nav.DriveFolder(item.id, item.name)) else open("/api/v1/files/${enc(item.id)}", item.name)
                },
                leadingContent = { Icon(if (item.folder) Icons.Filled.Folder else Icons.AutoMirrored.Filled.InsertDriveFile, null) },
                headlineContent = { Text(item.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                supportingContent = {
                    Text(listOfNotNull(item.count?.let { "$it items" }, item.size?.let(::size), short(item.modified).ifBlank { null }).joinToString(" · "))
                },
            )
        }
        if (items.isEmpty()) item { Empty("Empty folder") }
    }
}

fun size(bytes: Long): String = when {
    bytes >= 1 shl 20 -> "%.1f MB".format(bytes / 1048576.0)
    bytes >= 1 shl 10 -> "${bytes shr 10} KB"
    else -> "$bytes B"
}

/** A Moodle course shaped like Moodle: sections with their activities and files. */
@Composable
fun MoodleCourseScreen(route: Nav.MoodleCourse, nav: NavHostController) {
    val load = rememberLoad(route.id) { fetch<CourseDetail>("/api/v1/moodle/courses/${route.id}", it) }
    Screen(route.name, { nav.popBackStack() }) { modifier ->
        Loaded(load, modifier) { course ->
            LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (course.total != null || course.grades.isNotEmpty()) item {
                    ElevatedCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            course.total?.let { Text("Course total: $it", style = MaterialTheme.typography.titleMedium) }
                            course.grades.forEach { g -> Text("${g.name}: ${g.grade}", style = MaterialTheme.typography.bodyMedium) }
                        }
                    }
                }
                items(course.sections.filter { it.modules.isNotEmpty() || it.summary.isNotBlank() }, key = { it.id }) { s ->
                    ElevatedCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(vertical = 8.dp)) {
                            if (s.name.isNotBlank()) Text(s.name, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                            if (s.summary.isNotBlank()) Text(html(s.summary), Modifier.padding(horizontal = 16.dp))
                            s.modules.forEach { m -> ModuleRow(m, route.id, nav) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ModuleRow(m: Module, course: Long, nav: NavHostController) {
    val context = LocalContext.current
    val open = rememberOpener()
    val single = m.files.singleOrNull()
    val icon = when (m.type) {
        "assign" -> Icons.AutoMirrored.Filled.Assignment
        "choice" -> Icons.Filled.HowToVote
        "url" -> Icons.Filled.Link
        "folder" -> Icons.Filled.Folder
        "page" -> Icons.Filled.Description
        else -> Icons.AutoMirrored.Filled.InsertDriveFile
    }
    val click: (() -> Unit)? = when {
        m.restricted != null -> null
        m.type == "assign" -> { -> nav.navigate(Nav.MoodleAssignment(m.cmid, course)) }
        m.type == "choice" -> { -> nav.navigate(Nav.Choice(m.cmid, course, m.name)) }
        m.type == "page" && m.files.any { it.name == "index.html" } -> { -> nav.navigate(Nav.MoodlePage(m.files.first { it.name == "index.html" }.id, m.name)) }
        m.type == "url" && m.link != null -> { -> openLink(context, m.link) }
        single != null -> { -> open(filePath(single), single.name) }
        m.url.isNotBlank() && m.files.isEmpty() -> { -> openLink(context, m.url) }
        else -> null
    }
    val lines = listOfNotNull(m.restricted, m.status?.let { "Submission: $it" }, m.grade?.let { "Grade: $it" }) +
        m.dates.map { "${it.label} ${long(it.time)}" }
    val links = if (m.type == "folder" || m.files.size > 1) m.files else emptyList()
    ListItem(
        modifier = if (click != null) Modifier.clickable(onClick = click) else Modifier,
        leadingContent = { Icon(if (m.restricted != null) Icons.Filled.Lock else icon, null) },
        headlineContent = { Text(m.name) },
        supportingContent = if (lines.isEmpty() && links.isEmpty()) null else {
            {
                Column {
                    lines.forEach { Text(it, style = MaterialTheme.typography.bodySmall) }
                    links.forEach { f ->
                        Text(
                            f.name,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.clickable { open(filePath(f), f.name) }.padding(vertical = 4.dp),
                        )
                    }
                }
            }
        },
        trailingContent = if (m.done) { { Icon(Icons.Filled.CheckCircle, "Done", tint = MaterialTheme.colorScheme.primary) } } else null,
    )
}

fun filePath(f: FileLink) = "/api/v1/files/${enc(f.id)}"

/** A Moodle page activity: teacher HTML, sanitized by the server, in a WebView without scripts. */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun MoodlePageScreen(route: Nav.MoodlePage, back: () -> Unit) {
    val load = rememberLoad(route.file) { fetch<Html>("/api/v1/moodle/page?file=${enc(route.file)}", it) }
    Screen(route.name, back) { modifier ->
        Loaded(load, modifier) { page -> HtmlView(page.html, Modifier.fillMaxSize()) }
    }
}

/** Untrusted HTML: no scripts, and only the server's own resources load, with the token. */
@Composable
fun HtmlView(body: String, modifier: Modifier = Modifier) {
    val api = LocalApi.current
    AndroidView(
        modifier = modifier,
        factory = { context ->
            WebView(context).apply {
                layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
                settings.javaScriptEnabled = false
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.isAlgorithmicDarkeningAllowed = true
                webViewClient = ServerOnlyClient(api)
            }
        },
        update = { it.loadDataWithBaseURL(api.session.server + "/", body, "text/html", "utf-8", null) },
    )
}

@Composable
fun ChoiceScreen(route: Nav.Choice, back: () -> Unit) {
    val path = "/api/v1/moodle/choices/${route.cmid}?course=${route.course}"
    val load = rememberLoad(route.cmid) { fetch<Choice>(path, it) }
    val act = rememberAction()
    Screen(route.name, back) { modifier ->
        Loaded(load, modifier) { choice ->
            val picked = remember(choice) { mutableStateListOf<Long>().apply { addAll(choice.options.filter { it.checked }.map { it.id }) } }
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (choice.intro.isNotBlank()) Text(html(choice.intro))
                if (choice.note.isNotBlank()) Text(choice.note, color = MaterialTheme.colorScheme.onSurfaceVariant)
                choice.options.forEach { o ->
                    val on = o.id in picked
                    Row(
                        Modifier.fillMaxWidth().toggleable(on, enabled = choice.canAnswer && !o.disabled) {
                            if (choice.multiple) { if (it) picked.add(o.id) else picked.remove(o.id) } else { picked.clear(); picked.add(o.id) }
                        }.padding(vertical = 4.dp),
                        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                    ) {
                        if (choice.multiple) Checkbox(on, null, enabled = choice.canAnswer && !o.disabled) else RadioButton(on, null, enabled = choice.canAnswer && !o.disabled)
                        Column(Modifier.padding(start = 12.dp)) {
                            Text(o.text, fontWeight = if (on) FontWeight.Bold else null)
                            val count = listOfNotNull(o.count?.toString(), o.max?.let { "of $it" }).joinToString(" ")
                            if (count.isNotBlank()) Text(count, style = MaterialTheme.typography.bodySmall)
                            if (o.people.isNotEmpty()) Text(o.people.joinToString(), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                if (choice.canAnswer) Button(
                    enabled = picked.isNotEmpty(),
                    onClick = {
                        act {
                            load.value = send<Choice>("POST", path, buildJsonObject { put("options", JsonArray(picked.map { JsonPrimitive(it) })) })
                        }
                    },
                ) { Text(if (choice.answered) "Change answer" else "Answer") }
            }
        }
    }
}
