package vip.danidev.uschool.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.encodeToJsonElement
import vip.danidev.uschool.Api
import vip.danidev.uschool.Code
import vip.danidev.uschool.Course
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Page
import vip.danidev.uschool.Shelf
import vip.danidev.uschool.Subject
import vip.danidev.uschool.SubjectInput
import vip.danidev.uschool.Subjects
import vip.danidev.uschool.input
import java.text.Normalizer

/** A subject's mark color, as the line of its lessons in the timetable. */
@Composable
fun subjectColor(hue: Int): Color =
    if (MaterialTheme.colorScheme.surface.luminance() < 0.5f) oklch(0.76f, 0.13f, hue) else oklch(0.62f, 0.14f, hue)

@Composable
private fun Dot(hue: Int, size: Int = 14) = Box(Modifier.size(size.dp).clip(CircleShape).background(subjectColor(hue)))

private suspend fun Api.save(id: Long, s: SubjectInput) = run("PUT", "/api/v1/subjects/$id", json.encodeToJsonElement(s))

/** Something a subject can hold, under the key the server keeps it by. */
private data class Part(val key: String, val kind: String, val label: String, val detail: String)

private class Everything(val subjects: Subjects, val courses: List<Course>, val books: Shelf) {
    val parts = subjects.untis.map { Part(it.code, "untis", it.code, if (it.name == it.code) "" else it.name) } +
        courses.map { c -> Part(c.id, "courses", if (c.source == "moodle") courseTitle(c.name) else c.name, if (c.source == "moodle") "Moodle" else "Teams") } +
        books.books.map { Part("${it.id}", "books", it.name, it.publisher) }

    fun owner(p: Part) = subjects.subjects.firstOrNull { p.key in it.parts(p.kind) }
}

private fun Subject.parts(kind: String) = input().parts(kind)

private fun SubjectInput.parts(kind: String) = when (kind) {
    "untis" -> untis
    "courses" -> courses
    else -> books
}

/** As the website: a Moodle course named `CODE - Title` shows its title. */
private fun courseTitle(name: String): String {
    val parts = name.split(Regex("\\s+[-–]\\s+"))
    return if (parts.size >= 2 && parts[0].length <= 8) parts[1] else name
}

private fun fold(s: String) = Normalizer.normalize(s.lowercase(), Normalizer.Form.NFD).replace(Regex("\\p{M}"), "").replace("ß", "ss")

private fun words(s: String) = fold(s).split(Regex("[^a-z0-9]+")).filter { it.length >= 2 }.toSet()

/**
 * As the website: one subject per WebUntis code no subject has yet, named by the code. A course or book joins the code
 * its name carries, else the code whose long name it mostly carries, when no other code shares that long name.
 */
private fun suggest(e: Everything): List<SubjectInput> {
    val all = e.subjects.subjects
    val open = e.subjects.untis.filter { c -> all.none { c.code in it.untis } }
    fun sharing(c: Code) = e.subjects.untis.count { fold(it.name) == fold(c.name) }
    fun byCode(name: String) = open.firstOrNull { c ->
        Regex("(^|[^a-z0-9])${Regex.escape(fold(c.code))}($|[^a-z0-9])").containsMatchIn(fold(name))
    }
    fun byLong(name: String) = open.firstOrNull { c ->
        val long = words(c.name)
        sharing(c) == 1 && long.isNotEmpty() && long.count { it in words(name) }.toDouble() / long.size >= 0.6
    }
    fun owner(name: String) = byCode(name) ?: byLong(name)
    val courses = e.courses.filter { c -> all.none { c.id in it.courses } }.associate { it.id to owner("${it.name} ${it.short ?: ""}") }
    val books = e.books.books.filter { b -> all.none { "${b.id}" in it.books } }.associate { "${it.id}" to owner(it.name) }
    return open.map { c ->
        SubjectInput(c.code, untis = listOf(c.code), courses = courses.filterValues { it == c }.keys.toList(), books = books.filterValues { it == c }.keys.toList())
    }
}

private suspend fun Api.everything(fresh: Boolean): Fetched<Everything> {
    val subjects = fetch<Subjects>("/api/v1/subjects", fresh)
    val courses = fetch<Page<Course>>("/api/v1/courses", fresh)
    val books = runCatching { fetch<Shelf>("/api/v1/books", fresh).value }.getOrDefault(Shelf(false))
    return Fetched(Everything(subjects.value, courses.value.items, books), subjects.stale || courses.stale)
}

/** The own subjects: a name and color over WebUntis codes, courses and books. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SubjectsScreen(nav: NavHostController, back: () -> Unit) {
    val load = rememberLoad { everything(it) }
    val act = rememberAction()
    var showHidden by rememberSaveable { mutableStateOf(false) }
    Screen(
        "Subjects",
        back,
        fab = {
            ExtendedFloatingActionButton(
                onClick = { nav.navigate(Nav.SubjectEdit()) },
                icon = { Icon(Icons.Filled.Add, null) },
                text = { Text("New") },
            )
        },
    ) { modifier ->
        Loaded(load, modifier) { e ->
            val list = e.subjects.subjects
            val (hidden, shown) = list.partition { it.hidden }
            val proposals = suggest(e)

            fun move(s: Subject, by: Int) {
                val ids = shown.map { it.id }.toMutableList()
                val at = ids.indexOf(s.id)
                ids.removeAt(at)
                ids.add(at + by, s.id)
                act {
                    run("PUT", "/api/v1/subjects", buildJsonObject { put("order", JsonArray((ids + hidden.map { it.id }).map(::JsonPrimitive))) })
                    load.refresh()
                }
            }

            val row = @Composable { s: Subject ->
                var menu by remember { mutableStateOf(false) }
                val at = shown.indexOf(s)
                Box {
                    ListItem(
                        modifier = Modifier.combinedClickable(onLongClick = { menu = true }) { nav.navigate(Nav.SubjectEdit(s.id)) },
                        leadingContent = { Dot(hueOf(s)) },
                        headlineContent = { Text(s.name) },
                        supportingContent = {
                            val long = e.subjects.untis.firstOrNull { it.code in s.untis }?.name?.takeIf { fold(it) != fold(s.name) }
                            val parts = listOfNotNull(
                                long,
                                s.untis.joinToString().takeIf { it.isNotEmpty() && long == null },
                                s.courses.size.takeIf { it > 0 }?.let { if (it == 1) "1 course" else "$it courses" },
                                s.books.size.takeIf { it > 0 }?.let { if (it == 1) "1 book" else "$it books" },
                            )
                            if (parts.isNotEmpty()) Text(parts.joinToString(" · "), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        },
                    )
                    DropdownMenu(menu, { menu = false }) {
                        if (at > 0) DropdownMenuItem({ Text("Move up") }, {
                            menu = false
                            move(s, -1)
                        }, leadingIcon = { Icon(Icons.Filled.ArrowUpward, null) })
                        if (at >= 0 && at < shown.lastIndex) DropdownMenuItem({ Text("Move down") }, {
                            menu = false
                            move(s, 1)
                        }, leadingIcon = { Icon(Icons.Filled.ArrowDownward, null) })
                        DropdownMenuItem({ Text(if (s.hidden) "Show" else "Hide") }, {
                            menu = false
                            act {
                                save(s.id, s.input().copy(hidden = !s.hidden))
                                load.refresh()
                            }
                        }, leadingIcon = { Icon(if (s.hidden) Icons.Filled.Visibility else Icons.Filled.VisibilityOff, null) })
                    }
                }
            }

            LazyColumn(Modifier.fillMaxSize()) {
                items(shown, key = { it.id }) { row(it) }
                if (list.isEmpty() && proposals.isEmpty()) item { Empty("Make a subject to give its lessons, courses and books one name and color") }
                if (proposals.isNotEmpty()) item {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("In WebUntis, not set up yet", style = MaterialTheme.typography.titleSmall)
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            proposals.forEach { p ->
                                AssistChip(
                                    onClick = {
                                        act {
                                            send<Long>("POST", "/api/v1/subjects", json.encodeToJsonElement(p))
                                            load.refresh()
                                        }
                                    },
                                    label = { Text(p.name) },
                                    leadingIcon = { Icon(Icons.Filled.Add, null) },
                                )
                            }
                            if (proposals.size > 1) TextButton(onClick = {
                                act {
                                    proposals.forEach { send<Long>("POST", "/api/v1/subjects", json.encodeToJsonElement(it)) }
                                    load.refresh()
                                }
                            }) { Text("Add all ${proposals.size}") }
                        }
                    }
                }
                if (hidden.isNotEmpty()) {
                    item { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                    if (showHidden) items(hidden, key = { -it.id - 1 }) { row(it) }
                }
            }
        }
    }
}

/** Making (`id` 0) or changing a subject: its name, color, and which codes, courses and books it holds. */
@Composable
fun SubjectEditScreen(route: Nav.SubjectEdit, back: () -> Unit) {
    val load = rememberLoad { everything(it) }
    Loaded(load, Modifier.fillMaxSize()) { e ->
        val saved = e.subjects.subjects.firstOrNull { it.id == route.id }
        Editor(e, saved, back)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Editor(e: Everything, saved: Subject?, back: () -> Unit) {
    val act = rememberAction()
    var v by remember { mutableStateOf(saved?.input() ?: SubjectInput("")) }
    var term by remember { mutableStateOf("") }
    var deleting by remember { mutableStateOf(false) }
    // a new subject's automatic hue comes from its name until it has an id
    val hue = v.hue ?: saved?.let { hueOf(it.copy(hue = null)) } ?: hueOf(v.name.ifBlank { "?" })

    fun has(p: Part) = p.key in v.parts(p.kind)
    fun flip(p: Part) {
        val now = v.parts(p.kind).let { if (p.key in it) it - p.key else it + p.key }
        v = when (p.kind) {
            "untis" -> v.copy(untis = now)
            "courses" -> v.copy(courses = now)
            else -> v.copy(books = now)
        }
    }

    Screen(
        saved?.name ?: "New subject",
        back,
        actions = {
            if (saved != null) IconButton(onClick = { deleting = true }) { Icon(Icons.Filled.Delete, "Delete") }
            TextButton(
                enabled = v.name.isNotBlank(),
                onClick = {
                    val input = v.copy(name = v.name.trim())
                    act {
                        if (saved == null) send<Long>("POST", "/api/v1/subjects", json.encodeToJsonElement(input)) else save(saved.id, input)
                        back()
                    }
                },
            ) { Text("Save") }
        },
    ) { modifier ->
        Column(modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            OutlinedTextField(
                value = v.name,
                onValueChange = { v = v.copy(name = it.take(80)) },
                label = { Text("Name") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Dot(hue, 24)
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                    val track = (0..360 step 30).map { subjectColor(it) }
                    Box(Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp)).background(Brush.horizontalGradient(track)))
                    Slider(
                        value = hue.toFloat(),
                        onValueChange = { v = v.copy(hue = it.toInt()) },
                        valueRange = 0f..359f,
                        colors = SliderDefaults.colors(
                            thumbColor = subjectColor(hue),
                            activeTrackColor = Color.Transparent,
                            inactiveTrackColor = Color.Transparent,
                        ),
                    )
                }
                FilterChip(v.hue == null, { v = v.copy(hue = null) }, label = { Text("Automatic") })
            }
            if (saved != null) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Hidden from lists, menus and colors", Modifier.weight(1f))
                    Switch(v.hidden, { v = v.copy(hidden = it) })
                }
            }
            OutlinedTextField(
                value = term,
                onValueChange = { term = it },
                placeholder = { Text("Find codes, courses and books to add") },
                leadingIcon = { Icon(Icons.Filled.Search, null) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            val t = fold(term.trim())
            listOf("untis" to "WebUntis", "courses" to "Courses", "books" to "Books").forEach { (kind, title) ->
                // picked parts stay on top; the rest only shows when searched for, so the list stays short
                val parts = e.parts.filter { it.kind == kind && (has(it) || (t.isNotEmpty() && t in fold("${it.label} ${it.detail}"))) }
                    .sortedByDescending { has(it) }
                if (parts.isEmpty()) return@forEach
                Text(title, style = MaterialTheme.typography.titleSmall)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    parts.take(40).forEach { p ->
                        val other = e.owner(p)?.takeIf { it.id != saved?.id && !has(p) }
                        FilterChip(
                            has(p),
                            { flip(p) },
                            label = {
                                Column {
                                    Text(p.label, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    val note = listOfNotNull(p.detail.takeIf { it.isNotBlank() && kind != "untis" }, other?.let { "in ${it.name}" })
                                    if (note.isNotEmpty()) Text(note.joinToString(" · "), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            },
                        )
                    }
                }
            }
            if (t.isEmpty() && e.parts.none(::has)) Text("Search to add WebUntis codes, courses and books", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }

    if (deleting && saved != null) {
        AlertDialog(
            onDismissRequest = { deleting = false },
            title = { Text("Delete ${saved.name}?") },
            text = { Text("Its courses and books stay.") },
            confirmButton = {
                TextButton(onClick = {
                    deleting = false
                    act {
                        run("DELETE", "/api/v1/subjects/${saved.id}")
                        back()
                    }
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Cancel") } },
        )
    }
}

/** Puts a course into one subject or none. */
@Composable
fun SubjectPicker(course: String, name: String, dismiss: () -> Unit) {
    val load = rememberLoad { fetch<Subjects>("/api/v1/subjects", it) }
    val act = rememberAction()
    val list = load.value?.subjects.orEmpty().filterNot { it.hidden }
    val owner = load.value?.subjects?.firstOrNull { course in it.courses }

    fun pick(to: Subject?) {
        dismiss()
        if (to == owner) return
        act {
            // saving a subject takes the course out of the others
            if (to != null) save(to.id, to.input().copy(courses = to.courses + course))
            else if (owner != null) save(owner.id, owner.input().copy(courses = owner.courses - course))
        }
    }

    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Subject of $name", maxLines = 2, overflow = TextOverflow.Ellipsis) },
        text = {
            when {
                load.value == null -> Text("Loading…")
                list.isEmpty() -> Text("No subjects yet: make them under More › Subjects")
                else -> LazyColumn {
                    items(list, key = { it.id }) { s ->
                        Row(Modifier.fillMaxWidth().clickable { pick(s) }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(s == owner, { pick(s) })
                            Dot(hueOf(s))
                            Text(s.name, Modifier.padding(start = 12.dp))
                        }
                    }
                    item {
                        Row(Modifier.fillMaxWidth().clickable { pick(null) }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(owner == null, { pick(null) })
                            Text("No subject")
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = dismiss) { Text("Close") } },
    )
}
