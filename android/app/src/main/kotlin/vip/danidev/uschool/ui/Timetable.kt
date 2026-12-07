package vip.danidev.uschool.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.colorspace.ColorSpaces
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.navigation.NavHostController
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import vip.danidev.uschool.Agenda
import vip.danidev.uschool.AgendaParts
import vip.danidev.uschool.ApiError
import vip.danidev.uschool.Element
import vip.danidev.uschool.Elements
import vip.danidev.uschool.Exam
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Homework
import vip.danidev.uschool.Lesson
import vip.danidev.uschool.Page
import vip.danidev.uschool.Ref
import vip.danidev.uschool.Subject
import vip.danidev.uschool.Subjects
import vip.danidev.uschool.Task
import vip.danidev.uschool.Week
import java.time.DayOfWeek
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.temporal.ChronoUnit
import java.time.temporal.TemporalAdjusters
import java.util.Locale
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

// The week fills the screen down to this time at most; later lessons scroll.
private const val SHOWN_UNTIL = 20 * 60
private val PX = 1.1.dp
private val KIND_NAME = mapOf("class" to "Class", "teacher" to "Teacher", "room" to "Room")
private val longDay = DateTimeFormatter.ofPattern("EEEE, d MMMM", Locale.UK)

/** Any week of the own timetable or of a class, teacher or room, lessons in their subject's color, as on the website. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TimetableScreen(route: Nav.Timetable, nav: NavHostController, back: (() -> Unit)?) {
    val now by rememberNow()
    val today = now.toLocalDate()
    // on a weekend the next week is the interesting one
    val thisWeek = mondayOf(today).plusWeeks(if (today.dayOfWeek >= DayOfWeek.SATURDAY) 1 else 0)
    var monday by rememberSaveable { mutableStateOf(route.date?.let { mondayOf(LocalDate.parse(it)) } ?: thisWeek) }
    val own = route.kind == "me"

    val week = rememberLoad(route.kind, route.id, monday) { fetch<Week>("/api/v1/untis/week?kind=${route.kind}&id=${route.id}&date=$monday", it) }
    val agenda = rememberLoad(own) { fresh -> if (own) fetch<Agenda>("/api/v1/untis/agenda", fresh) else Fetched(Agenda(agenda = AgendaParts()), false) }
    val tasks = rememberLoad(own) { fresh -> if (own) fetch<Page<Task>>("/api/v1/tasks", fresh) else Fetched(Page(emptyList()), false) }
    val subjects = rememberLoad { fetch<Subjects>("/api/v1/subjects", it) }
    val elements = rememberLoad { fetch<Elements>("/api/v1/untis/elements", it) }
    val act = rememberAction()

    // another week of the same timetable stays on screen until it is there
    var last by remember(route.kind, route.id) { mutableStateOf<Week?>(null) }
    week.value?.let { last = it }
    val shown = week.value ?: last

    // Pull WebUntis once when the stored exams and homework are older than 30 minutes.
    var synced by remember { mutableStateOf(false) }
    val status = agenda.value?.sync
    LaunchedEffect(status) {
        if (own && status != null && status.stale && !status.blocked && !synced) {
            synced = true
            act { run("POST", "/api/v1/untis/absences/sync"); agenda.refresh() }
        }
    }

    val lessons = shown?.lessons.orEmpty()
    val exams = agenda.value?.agenda?.exams.orEmpty()
    val homework = agenda.value?.agenda?.homework.orEmpty().filter { !it.completed }
    val deadlines = tasks.value?.items.orEmpty().filter { worthDoing(it) }
    val hues = Hues(subjects.value?.subjects.orEmpty().filterNot { it.hidden })

    // Saturday only when something happens on it.
    val days = (0L..5L).map { monday.plusDays(it) }.filterIndexed { n, d -> n < 5 || lessons.any { it.date == d.toString() } }
    val from = (min(lessons.minOfOrNull { it.start } ?: 480, 480) / 60) * 60
    val to = ((max(lessons.maxOfOrNull { it.end } ?: 780, 780) + 59) / 60) * 60
    val blocks = days.associateWith { d -> merged(lessons.filter { it.date == d.toString() }.sortedBy { it.start }) }

    var opened by remember { mutableStateOf<Lesson?>(null) }
    var picking by remember { mutableStateOf(false) }

    val element = elements.value?.let { e -> listOfKind(e, route.kind).find { it.id == route.id } }
    val heading = when {
        own -> "My timetable"
        element != null -> element.name + if (element.long != element.name && element.long.isNotBlank()) " · ${element.long}" else ""
        else -> shown?.name?.ifBlank { null } ?: KIND_NAME[route.kind].orEmpty()
    }
    val open = { kind: String, id: Long -> nav.navigate(Nav.Timetable(kind, id, monday.toString())) }

    Screen(heading, back, actions = { IconButton(onClick = { picking = true }) { Icon(Icons.Filled.Search, "Open a timetable") } }) { modifier ->
        Column(modifier) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { monday = monday.minusWeeks(1) }) { Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, "Week before") }
                Row(
                    Modifier.clip(RoundedCornerShape(8.dp)).clickable { monday = thisWeek }.padding(horizontal = 6.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("${dayMonth(days.first())}–${dayMonth(days.last())}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyMedium)
                    val current = monday == mondayOf(today)
                    Surface(
                        color = if (current) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHighest,
                        shape = RoundedCornerShape(4.dp),
                        modifier = Modifier.padding(start = 8.dp),
                    ) {
                        Text(relativeWeek(monday, today), Modifier.padding(horizontal = 6.dp, vertical = 1.dp), style = MaterialTheme.typography.labelMedium)
                    }
                }
                IconButton(onClick = { monday = monday.plusWeeks(1) }) { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, "Week after") }
            }

            val error = week.error
            when {
                error is ApiError && error.status == 409 -> Empty("Connect WebUntis under More › Settings to see timetables")
                shown == null && error != null -> Problem(message(error)) { week.refresh() }
                shown == null -> Busy()
                else -> BoxWithConstraints(Modifier.fillMaxSize().alpha(if (week.value == null) 0.6f else 1f)) {
                    val grid = Grid(from, to, now, route.kind, hues, exams, homework, deadlines, nav, opened?.let(::keyOf)) { opened = if (keyOf(it) == opened?.let(::keyOf)) null else it }
                    if (lessons.isEmpty()) {
                        Empty("No lessons this week")
                    } else if (maxWidth >= 600.dp) {
                        grid.Week(days, blocks, maxHeight)
                    } else {
                        grid.Days(days, blocks, maxHeight, route.date?.let(LocalDate::parse) ?: today)
                    }
                }
            }
        }
    }

    opened?.let { s ->
        ModalBottomSheet(onDismissRequest = { opened = null }) {
            val dayLessons = blocks[LocalDate.parse(s.date)].orEmpty()
            Details(s, hues, examOf(exams, s), dueOf(homework, s, dayLessons)) { kind, id ->
                opened = null
                open(kind, id)
            }
        }
    }
    if (picking) {
        Picker(elements.value, own, { picking = false }) { kind, id ->
            picking = false
            if (kind == "me") nav.navigate(Nav.Timetable(date = monday.toString())) else open(kind, id)
        }
    }
}

/** Everything a day column needs besides its lessons. */
private class Grid(
    val from: Int,
    val to: Int,
    val now: LocalDateTime,
    val kind: String,
    val hues: Hues,
    val exams: List<Exam>,
    val homework: List<Homework>,
    val deadlines: List<Task>,
    val nav: NavHostController,
    val openKey: String?,
    val onOpen: (Lesson) -> Unit,
) {
    /** Stretches the hours so the screen ends at SHOWN_UNTIL at the latest. */
    fun px(height: Dp) = max(PX.value, (height.value - 16f) / (min(to, SHOWN_UNTIL) - from)).dp

    /** Every day side by side, on wide screens. */
    @Composable
    fun Week(days: List<LocalDate>, blocks: Map<LocalDate, List<Lesson>>, height: Dp) {
        val today = now.toLocalDate()
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.fillMaxWidth().padding(end = 8.dp)) {
                Spacer(Modifier.width(44.dp))
                days.forEach { d ->
                    Column(Modifier.weight(1f).padding(horizontal = 4.dp)) {
                        DayName(d, today)
                        Deadlines(d)
                    }
                }
            }
            BoxWithConstraints(Modifier.weight(1f)) {
                val px = px(maxHeight)
                Row(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(end = 8.dp, bottom = 16.dp)) {
                    Hours(px)
                    days.forEach { d -> Column(d, blocks[d].orEmpty(), px, Modifier.weight(1f)) }
                }
            }
        }
    }

    /** One day at a time with tabs and swiping, on phones, starting at [start] or the next day after it. */
    @Composable
    fun Days(days: List<LocalDate>, blocks: Map<LocalDate, List<Lesson>>, height: Dp, start: LocalDate) {
        val today = now.toLocalDate()
        val first = days.indexOfFirst { it >= start }.takeIf { it >= 0 } ?: 0
        val pager = rememberPagerState(first) { days.size }
        val scope = rememberCoroutineScope()
        Column(Modifier.fillMaxSize()) {
            PrimaryScrollableTabRow(pager.currentPage, edgePadding = 8.dp) {
                days.forEachIndexed { i, d ->
                    Tab(pager.currentPage == i, onClick = { scope.launch { pager.animateScrollToPage(i) } }) {
                        Column(Modifier.padding(vertical = 8.dp, horizontal = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(d.dayOfWeek.getDisplayName(TextStyle.SHORT, Locale.UK), color = if (d == today) MaterialTheme.colorScheme.primary else Color.Unspecified, fontWeight = if (d == today) FontWeight.SemiBold else null)
                            Text(dayMonth(d), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall)
                        }
                    }
                }
            }
            HorizontalPager(pager, Modifier.weight(1f), beyondViewportPageCount = 1) { i ->
                val d = days[i]
                Column(Modifier.fillMaxSize()) {
                    Box(Modifier.padding(start = 48.dp, end = 12.dp, top = 6.dp)) { Deadlines(d) }
                    BoxWithConstraints(Modifier.weight(1f)) {
                        val px = px(maxHeight)
                        Row(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(end = 12.dp, bottom = 16.dp, top = 8.dp)) {
                            Hours(px)
                            Column(d, blocks[d].orEmpty(), px, Modifier.weight(1f))
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun DayName(d: LocalDate, today: LocalDate) {
        Row(verticalAlignment = Alignment.Bottom) {
            Text(
                d.dayOfWeek.getDisplayName(TextStyle.SHORT, Locale.UK),
                style = MaterialTheme.typography.bodyMedium,
                color = if (d == today) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                fontWeight = if (d == today) FontWeight.SemiBold else null,
            )
            Text(" ${dayMonth(d)}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }

    /** Assignments due that day, each opening its assignment. */
    @Composable
    private fun Deadlines(d: LocalDate) {
        val due = deadlines.filter { t -> t.due?.let { local(it).toLocalDate() } == d }
        if (due.isEmpty()) return
        Column(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            due.forEach { t ->
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(4.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh)
                        .clickable { nav.navigate(taskRoute(t.id)) }.padding(horizontal = 6.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(t.title, Modifier.weight(1f), style = MaterialTheme.typography.labelMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(clockOf(local(t.due!!)), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }

    @Composable
    private fun Hours(px: Dp) {
        val line = MaterialTheme.colorScheme.onSurfaceVariant
        Box(Modifier.width(44.dp).height(px * (to - from))) {
            for (h in from until to step 60) {
                Text(
                    minutes(h),
                    Modifier.offset(y = px * (h - from) - 7.dp).padding(start = 4.dp),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = line,
                )
            }
        }
    }

    @Composable
    private fun Column(d: LocalDate, lessons: List<Lesson>, px: Dp, modifier: Modifier) {
        val grid = MaterialTheme.colorScheme.outlineVariant
        val primary = MaterialTheme.colorScheme.primary
        val spare = homework.filter { h -> h.due == d.toString() && lessons.none { it.subject == h.subject } }
        val minute = now.hour * 60 + now.minute
        BoxWithConstraints(
            modifier.height(px * (to - from)).drawBehind {
                drawLine(grid, Offset(0f, 0f), Offset(0f, size.height), 1.dp.toPx())
                for (h in from until to step 60) {
                    val y = (px * (h - from)).toPx()
                    drawLine(grid.copy(alpha = 0.5f), Offset(0f, y), Offset(size.width, y), 1.dp.toPx())
                }
            },
        ) {
            val width = maxWidth
            lanes(lessons).forEach { (s, lane, of) ->
                Box(
                    Modifier
                        .offset(x = width * lane / of, y = px * (s.start - from))
                        .width(width / of)
                        .height(px * (s.end - s.start))
                        .padding(1.dp),
                ) {
                    val end = LocalDate.parse(s.date).atTime(s.end / 60, s.end % 60)
                    Cell(s, examOf(exams, s), dueOf(homework, s, lessons), !end.isAfter(now), keyOf(s) == openKey, px)
                }
            }
            spare.forEachIndexed { i, h ->
                Text(
                    "${h.subject}: ${h.text.ifBlank { "homework" }}",
                    Modifier.align(Alignment.BottomStart).padding(start = 4.dp, end = 4.dp, bottom = (2 + i * 16).dp),
                    fontSize = 12.sp,
                    color = amber(),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (d == now.toLocalDate() && minute in from..to) {
                Box(Modifier.offset(y = px * (minute - from) - 1.dp).fillMaxWidth().height(2.dp).background(primary))
                Box(Modifier.offset(x = (-4).dp, y = px * (minute - from) - 4.dp).size(8.dp).background(primary, CircleShape))
            }
        }
    }

    @Composable
    private fun Cell(s: Lesson, exam: Exam?, due: List<Homework>, past: Boolean, open: Boolean, px: Dp) {
        val tint = hues.tint(s.subject)
        val cancelled = s.state == "cancelled"
        val isExam = exam != null || s.state == "exam"
        val height = px.value * (s.end - s.start)
        val muted = MaterialTheme.colorScheme.onSurfaceVariant
        val outline = when {
            open -> Modifier.border(2.dp, MaterialTheme.colorScheme.onSurface, RoundedCornerShape(4.dp))
            isExam -> Modifier.border(1.dp, MaterialTheme.colorScheme.primary, RoundedCornerShape(4.dp))
            else -> Modifier
        }
        Column(
            Modifier
                .fillMaxSize()
                .alpha(if (cancelled) 0.6f else if (past && !open) 0.5f else 1f)
                .clip(RoundedCornerShape(4.dp))
                .drawBehind {
                    if (cancelled) {
                        val step = 12.dp.toPx()
                        var x = -size.height
                        while (x < size.width) {
                            drawLine(tint.bg, Offset(x, size.height), Offset(x + size.height, 0f), 6.dp.toPx())
                            x += step
                        }
                    } else {
                        drawRect(tint.bg)
                    }
                    drawRect(tint.line, size = size.copy(width = 3.dp.toPx()))
                }
                .then(outline)
                .clickable { onOpen(s) }
                .padding(start = 7.dp, end = 4.dp, top = 3.dp),
        ) {
            val small = MaterialTheme.typography.labelMedium
            if (isExam) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        "Exam",
                        Modifier.background(MaterialTheme.colorScheme.primary, RoundedCornerShape(3.dp)).padding(horizontal = 4.dp),
                        color = MaterialTheme.colorScheme.onPrimary,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    exam?.kind?.takeIf { it.isNotBlank() }?.let { Text(" $it", style = small, color = MaterialTheme.colorScheme.primary, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                }
            }
            Row {
                Text(
                    s.subject.ifBlank { title(s) },
                    style = small,
                    fontWeight = FontWeight.SemiBold,
                    color = if (cancelled) muted else tint.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text("  ${names(s.rooms)}", style = small, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (height > 40) Text(others(s, kind), style = small, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            exam?.name?.takeIf { it.isNotBlank() && it != s.subject }?.let { Text(it, style = small, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            due.forEach { h -> Text("Due: ${h.text.ifBlank { "homework" }}", style = small, color = amber(), maxLines = 1, overflow = TextOverflow.Ellipsis) }
            if (s.state == "changed" && height > 60) Text(s.note.ifBlank { "Changed" }, style = small, color = amber(), maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (cancelled) Text("Cancelled", style = small, color = muted)
        }
    }
}

/** One lesson in full, with links to the timetables of everyone in it. */
@Composable
private fun Details(s: Lesson, hues: Hues, exam: Exam?, due: List<Homework>, open: (String, Long) -> Unit) {
    val tint = hues.tint(s.subject)
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 24.dp, end = 24.dp, bottom = 32.dp)) {
        Text(title(s), style = MaterialTheme.typography.titleLarge, color = tint.text)
        Text(
            "${LocalDate.parse(s.date).format(longDay)}, ${minutes(s.start)}–${minutes(s.end)}",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (s.state != "normal") {
            Text(
                mapOf("cancelled" to "Cancelled", "changed" to "Changed", "exam" to "Exam", "event" to "Event")[s.state] ?: s.state,
                Modifier.padding(top = 12.dp),
                color = if (s.state == "cancelled") MaterialTheme.colorScheme.onSurfaceVariant else amber(),
            )
        }
        if (s.note.isNotBlank()) Text(s.note, Modifier.padding(top = 8.dp))

        listOf(Triple("class", "Classes", s.classes), Triple("teacher", "Teachers", s.teachers), Triple("room", "Rooms", s.rooms)).forEach { (kind, label, refs) ->
            if (refs.isEmpty()) return@forEach
            Row(Modifier.padding(top = 12.dp)) {
                Text(label, Modifier.width(84.dp).padding(top = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    refs.forEach { r -> RefLink(r) { open(kind, r.id) } }
                }
            }
        }

        if (exam != null) {
            Text(exam.kind.ifBlank { "Exam" }, Modifier.padding(top = 16.dp), color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium)
            if (exam.name.isNotBlank()) Text(exam.name)
            if (exam.text.isNotBlank()) Text(exam.text, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        due.forEach { h ->
            Text("Homework due", Modifier.padding(top = 16.dp), color = amber(), fontWeight = FontWeight.Medium)
            Text(h.text)
            if (h.remark.isNotBlank()) Text(h.remark, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        hues.subject(s.subject)?.takeIf { it.name != title(s) }?.let { subject ->
            Text(subject.name, Modifier.padding(top = 20.dp), color = tint.text, fontWeight = FontWeight.Medium)
        }
    }
}

@Composable
private fun RefLink(r: Ref, onClick: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        TextButton(onClick = onClick) { Text(r.name) }
        r.was?.let { Text(it, Modifier.padding(end = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, textDecoration = TextDecoration.LineThrough) }
    }
}

/** Finds a timetable to open: the own one, a class, a teacher or a room. */
@Composable
private fun Picker(elements: Elements?, own: Boolean, dismiss: () -> Unit, pick: (String, Long) -> Unit) {
    var term by rememberSaveable { mutableStateOf("") }
    val t = fold(term.trim())
    val all = buildList {
        add(Triple("me", 0L, null as Element?))
        listOf("class", "teacher", "room").forEach { kind -> elements?.let { e -> listOfKind(e, kind).forEach { add(Triple(kind, it.id, it)) } } }
    }
    val hits = if (t.isEmpty()) all.take(1) else all.filter { (_, _, e) -> fold(e?.let { "${it.name} ${it.long}" } ?: "my timetable").contains(t) }.take(30)
    Dialog(onDismissRequest = dismiss) {
        Surface(shape = RoundedCornerShape(28.dp), modifier = Modifier.fillMaxWidth().fillMaxHeight(0.8f).imePadding()) {
            Column(Modifier.padding(top = 16.dp)) {
                OutlinedTextField(
                    term,
                    { term = it },
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    placeholder = { Text(if (own) "Class, teacher or room" else "My timetable, class, teacher, room") },
                    leadingIcon = { Icon(Icons.Filled.Search, null) },
                    singleLine = true,
                )
                LazyColumn(Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    items(hits, key = { (kind, id, _) -> "$kind$id" }) { (kind, id, e) ->
                        ListItem(
                            modifier = Modifier.clickable { pick(kind, id) },
                            headlineContent = { Text(e?.name ?: "My timetable") },
                            supportingContent = e?.long?.takeIf { it.isNotBlank() && it != e.name }?.let { { Text(it) } },
                            trailingContent = KIND_NAME[kind]?.let { { Text(it, style = MaterialTheme.typography.labelMedium) } },
                        )
                    }
                    if (t.isEmpty()) item { Text("Type a class, teacher or room", Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall) }
                    else if (hits.isEmpty()) item { Text(if (elements == null) "Loading" else "Nothing found", Modifier.padding(16.dp)) }
                }
            }
        }
    }
}

/** A subject's colors: its own hue, else one from the WebUntis code, so every lesson has a stable color. */
private class Hues(subjects: List<Subject>) {
    private val by = subjects.flatMap { s -> s.untis.map { it to s } }.toMap()

    fun subject(code: String) = by[code]

    @Composable
    fun tint(code: String): Tint {
        val hue = subject(code)?.let(::hueOf) ?: hueOf(code.ifBlank { "?" })
        val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
        return if (dark) Tint(oklch(0.265f, 0.04f, hue), oklch(0.76f, 0.13f, hue), oklch(0.9f, 0.07f, hue))
        else Tint(oklch(0.94f, 0.035f, hue), oklch(0.62f, 0.14f, hue), oklch(0.38f, 0.1f, hue))
    }
}

private data class Tint(val bg: Color, val line: Color, val text: Color)

internal fun oklch(l: Float, c: Float, hue: Int): Color {
    val h = hue * PI / 180
    return Color(l, (c * cos(h)).toFloat(), (c * sin(h)).toFloat(), 1f, ColorSpaces.Oklab).convert(ColorSpaces.Srgb)
}

/** As the website: the own hue, else consecutive ids a golden angle apart, else a hash of the name. */
internal fun hueOf(s: Subject) = s.hue ?: ((s.id * 137.508) % 360).roundToInt()

internal fun hueOf(name: String): Int {
    var h = 0L
    for (c in name) h = (h * 31 + c.code) and 0xFFFFFFFFL
    return (h % 360).toInt()
}

@Composable
private fun amber() = if (MaterialTheme.colorScheme.surface.luminance() < 0.5f) Color(0xFFFBBF24) else Color(0xFFB45309)

@Composable
private fun rememberNow() = remember { mutableStateOf(LocalDateTime.now()) }.also { now ->
    // re-renders every 15 seconds so the time line moves
    LaunchedEffect(Unit) {
        while (true) {
            delay(15_000)
            now.value = LocalDateTime.now()
        }
    }
}

private fun listOfKind(e: Elements, kind: String) = when (kind) {
    "class" -> e.classes
    "teacher" -> e.teachers
    "room" -> e.rooms
    else -> emptyList()
}

private fun mondayOf(d: LocalDate) = d.with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))

private fun dayMonth(d: LocalDate) = "%02d.%02d.".format(d.dayOfMonth, d.monthValue)

/** Where a week lies from the current one: "This week", "Next week", "In 3 weeks", "2 weeks ago". */
private fun relativeWeek(monday: LocalDate, today: LocalDate): String {
    val n = ChronoUnit.WEEKS.between(mondayOf(today), monday).toInt()
    return when {
        n == 0 -> "This week"
        n == 1 -> "Next week"
        n == -1 -> "Last week"
        n > 0 -> "In $n weeks"
        else -> "${-n} weeks ago"
    }
}

private fun local(iso: String) = LocalDateTime.ofInstant(Instant.parse(iso), ZoneId.systemDefault())

private fun clockOf(t: LocalDateTime) = minutes(t.hour * 60 + t.minute)

private fun names(refs: List<Ref>) = refs.joinToString { it.name }

private fun title(s: Lesson) = s.subjectLong.ifBlank { s.subject.ifBlank { s.note.ifBlank { "Event" } } }

private fun keyOf(s: Lesson) = "${s.date}${s.start}${s.subject}${names(s.classes)}"

/** Who else is in a lesson, depending on whose timetable it is. */
private fun others(s: Lesson, kind: String) = when (kind) {
    "teacher" -> names(s.classes)
    "room" -> "${names(s.classes)} ${names(s.teachers)}"
    else -> names(s.teachers)
}

private fun fold(s: String) = java.text.Normalizer.normalize(s.lowercase(), java.text.Normalizer.Form.NFD).replace(Regex("\\p{M}"), "")

/** Open assignments not long overdue, as the website counts them. */
private fun worthDoing(t: Task) =
    !t.hidden && t.state == "open" && t.due != null && Instant.parse(t.due).isAfter(Instant.now().minus(Duration.ofDays(60)))

private fun examOf(exams: List<Exam>, s: Lesson) =
    exams.find { e -> e.date == s.date && e.start < s.end && s.start < e.end && (e.subject.isBlank() || e.subject == s.subject) }

/** Homework due in a lesson, on the day's first lesson of its subject. */
private fun dueOf(homework: List<Homework>, s: Lesson, dayLessons: List<Lesson>) =
    homework.filter { h -> h.due == s.date && h.subject == s.subject && dayLessons.firstOrNull { it.subject == s.subject } === s }

private fun together(a: Lesson, b: Lesson) =
    a.date == b.date && a.subject == b.subject && names(a.rooms) == names(b.rooms) && names(a.teachers) == names(b.teachers) &&
        names(a.classes) == names(b.classes) && b.start >= a.end && b.start - a.end <= 15

/** Double lessons and other back-to-back units of the same subject, rooms, teachers, classes and state as one block. */
private fun merged(lessons: List<Lesson>): List<Lesson> {
    val out = mutableListOf<Lesson>()
    for (s in lessons) {
        val i = out.indexOfLast { it.state == s.state && together(it, s) }
        if (i >= 0) out[i] = out[i].copy(end = max(out[i].end, s.end), note = out[i].note.ifBlank { s.note }) else out += s
    }
    return out
}

/** Lessons of one day side by side where they overlap, as column index and count. */
private fun lanes(lessons: List<Lesson>): List<Triple<Lesson, Int, Int>> {
    val overlap = { a: Lesson, b: Lesson -> a.start < b.end && b.start < a.end }
    val lane = IntArray(lessons.size)
    lessons.forEachIndexed { i, s ->
        while ((0 until i).any { overlap(lessons[it], s) && lane[it] == lane[i] }) lane[i]++
    }
    return lessons.mapIndexed { i, s -> Triple(s, lane[i], 1 + lessons.indices.filter { overlap(lessons[it], s) }.maxOf { lane[it] }) }
}
