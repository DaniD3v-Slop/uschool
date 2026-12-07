package vip.danidev.uschool.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Sync
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import vip.danidev.uschool.Absences
import vip.danidev.uschool.Attendance
import vip.danidev.uschool.Day
import vip.danidev.uschool.Stats
import vip.danidev.uschool.SyncStatus
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

@Composable
fun AbsencesScreen(back: () -> Unit) {
    val load = rememberLoad { fetch<Absences>("/api/v1/untis/absences", it) }
    val act = rememberAction()
    var tab by rememberSaveable { mutableStateOf(0) }
    var editing by remember { mutableStateOf<Day?>(null) }
    Screen(
        "Absences",
        back,
        actions = {
            IconButton(onClick = { act { run("POST", "/api/v1/untis/absences/sync?force=true"); load.refresh() } }) {
                Icon(Icons.Filled.Sync, "Sync with WebUntis")
            }
        },
    ) { modifier ->
        Column(modifier) {
            SecondaryTabRow(selectedTabIndex = tab) {
                Tab(tab == 0, { tab = 0 }, text = { Text("Days") })
                Tab(tab == 1, { tab = 1 }, text = { Text("Attendance") })
            }
            if (tab == 0) Loaded(load) { a ->
                LazyColumn(Modifier.fillMaxSize()) {
                    item { SyncLine(a.sync, listOf(a.name, a.klasse).filter { it.isNotBlank() }.joinToString(" · ")) }
                    items(a.days, key = { it.date }) { d -> DayRow(d) { editing = d } }
                    if (a.days.isEmpty()) item { Empty("No absences") }
                }
            } else AttendanceTab()
        }
    }
    editing?.let { day ->
        var reason by rememberSaveable(day.date) { mutableStateOf(day.reason) }
        AlertDialog(
            onDismissRequest = { editing = null },
            title = { Text(date(day.date)) },
            text = { OutlinedTextField(reason, { reason = it }, label = { Text("Reason") }, modifier = Modifier.fillMaxWidth()) },
            confirmButton = {
                TextButton(onClick = {
                    editing = null
                    act {
                        run("PUT", "/api/v1/untis/absences/${day.date}/reason", buildJsonObject { put("reason", JsonPrimitive(reason)) })
                        load.refresh()
                    }
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { editing = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun SyncLine(sync: SyncStatus, who: String) {
    val text = when {
        !sync.connected -> "WebUntis isn't connected: sign in under More › Settings"
        sync.blocked -> "WebUntis rejected the login: change it under More › Settings"
        sync.lastError != null -> "Last sync failed: ${sync.lastError}"
        else -> listOf(who, "synced ${short(sync.lastSync)}").filter { it.isNotBlank() }.joinToString(" · ")
    }
    Text(text, Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall)
}

fun date(iso: String): String =
    runCatching { LocalDate.parse(iso).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL)) }.getOrDefault(iso)

@Composable
private fun DayRow(d: Day, edit: () -> Unit) {
    ListItem(
        modifier = Modifier.clickable(onClick = edit),
        headlineContent = { Text(date(d.date)) },
        supportingContent = {
            Column {
                d.absences.forEach { a ->
                    val what = if (a.late) "late ${a.lateMinutes} min" else "${minutes(a.start)}–${minutes(a.end)}"
                    Text(listOf(what, a.units.joinToString(), a.untisReason).filter { it.isNotBlank() }.joinToString(" · "))
                }
                when {
                    d.reason.isNotBlank() -> Text(d.reason)
                    d.status != "excused" -> Text("No reason yet", color = MaterialTheme.colorScheme.error)
                }
            }
        },
        trailingContent = {
            SuggestionChip(onClick = edit, label = {
                Text(when (d.status) { "excused" -> "Excused"; "partial" -> "Partly"; else -> "Open" })
            })
        },
    )
}

private val ranges = listOf("s1" to "1st semester", "s2" to "2nd semester", "year" to "Year")

@Composable
private fun AttendanceTab() {
    var range by rememberSaveable { mutableStateOf("year") }
    val load = rememberLoad(range) { fetch<Attendance>("/api/v1/untis/absences/attendance?range=$range", it) }
    Column {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ranges.forEach { (key, label) -> FilterChip(range == key, { range = key }, label = { Text(label) }) }
        }
        Loaded(load) { a ->
            LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                a.total?.let { item { StatCard(it.copy(subjectLong = "All subjects"), true) } }
                items(a.subjects, key = { it.subject }) { StatCard(it, false) }
            }
        }
    }
}

@Composable
private fun StatCard(s: Stats, total: Boolean) {
    Card(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row {
                Text(s.subjectLong.ifBlank { s.subject }, Modifier.weight(1f), style = if (total) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleSmall)
                s.percent?.let { Text("%.0f %%".format(it)) }
            }
            if (s.held > 0) LinearProgressIndicator(progress = { s.present.toFloat() / s.held }, Modifier.fillMaxWidth())
            Text("${s.present} of ${s.held} present · ${s.excused} excused · ${s.unexcused} unexcused", style = MaterialTheme.typography.bodySmall)
        }
    }
}
