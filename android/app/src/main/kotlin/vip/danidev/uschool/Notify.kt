package vip.danidev.uschool

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.concurrent.TimeUnit

/** One channel per kind, so the system settings can mute each. */
enum class Alert(val id: String, val title: String, val about: String) {
    Chats("chats", "Chats", "New messages in chats that are not hidden"),
    Mail("mail", "Mail", "New unread mail in the inbox"),
    Tasks("tasks", "Assignments", "New assignments, and a reminder a day before one is due"),
    Timetable("timetable", "Timetable", "Cancelled and changed lessons, new exams and homework"),
}

/** Where a tapped notification leads: the extras of the intent that opens [MainActivity]. */
object Open {
    const val KIND = "open"
    const val ID = "id"
    const val NAME = "name"
}

object Notify {
    private const val WORK = "check"

    fun channels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        Alert.entries.forEach {
            manager.createNotificationChannel(
                NotificationChannel(it.id, it.title, NotificationManager.IMPORTANCE_DEFAULT).apply { description = it.about },
            )
        }
    }

    /** Checks every 15 minutes with network, the shortest period Android allows; a signed-out app stops. */
    fun schedule(context: Context, on: Boolean) {
        val work = WorkManager.getInstance(context)
        if (!on) {
            work.cancelUniqueWork(WORK)
            NotificationManagerCompat.from(context).cancelAll()
            context.getSharedPreferences("seen", Context.MODE_PRIVATE).edit { clear() }
            return
        }
        val request = PeriodicWorkRequestBuilder<Check>(15, TimeUnit.MINUTES)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        work.enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }

    fun now(context: Context) {
        val request = OneTimeWorkRequestBuilder<Check>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork("$WORK-now", ExistingWorkPolicy.KEEP, request)
    }

    fun clear(context: Context, channel: Alert, tag: String) =
        NotificationManagerCompat.from(context).cancel(tag, channel.ordinal)

    fun show(context: Context, channel: Alert, tag: String, title: String, text: String, open: Intent) {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
        val pending = PendingIntent.getActivity(
            context,
            "${channel.id}:$tag".hashCode(),
            open.setClass(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val notification = NotificationCompat.Builder(context, channel.id)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(pending)
            .setAutoCancel(true)
            .setGroup(channel.id)
            .build()
        NotificationManagerCompat.from(context).notify(tag, channel.ordinal, notification)
    }
}

/** Compares what the server says now with what the last check saw, and tells about what is new. */
class Check(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    private val api get() = applicationContext.app.api
    private val seen = Seen(context)

    override suspend fun doWork(): Result {
        if (!applicationContext.app.session.signedIn.value) return Result.success()
        listOf(::chats, ::mail, ::tasks, ::timetable, ::agenda).forEach { runCatching { it() } }
        return Result.success()
    }

    private suspend fun chats() {
        val chats = api.get<List<Chat>>("/api/v1/microsoft/chats")
        val now = chats.mapNotNull { c -> c.last?.time?.let { c.id to it } }.toMap()
        val before = seen.map("chats") ?: return seen.put("chats", now)
        chats.filter { it.unread && it.last != null && !it.last.mine && before[it.id] != it.last.time }.forEach { c ->
            val text = if (c.last!!.from == c.name) c.last.text else "${c.last.from}: ${c.last.text}"
            show(Alert.Chats, c.id, c.name, text.ifBlank { "Attachment" }, open("chat", c.id, c.name))
        }
        seen.put("chats", now)
    }

    private suspend fun mail() {
        val mails = api.get<Mails>("/api/v1/microsoft/mail?folder=inbox&unread=true").messages
        val now = mails.associate { it.id to "" }
        val before = seen.map("mail") ?: return seen.put("mail", now)
        mails.filter { it.id !in before }.forEach { m ->
            show(Alert.Mail, m.id, m.from.name.ifBlank { m.from.address }, listOf(m.subject, m.preview).filter { it.isNotBlank() }.joinToString("\n"), open("mail", m.id))
        }
        seen.put("mail", now)
    }

    private suspend fun tasks() {
        val tasks = api.get<Page<Task>>("/api/v1/tasks").items.filter { !it.hidden && it.state == "open" }
        val before = seen.map("tasks")
        val reminded = seen.map("reminded").orEmpty()
        val soon = Instant.now().plus(Duration.ofDays(1))
        tasks.forEach { t ->
            val due = t.due?.let { runCatching { Instant.parse(it) }.getOrNull() }
            when {
                before != null && t.id !in before ->
                    show(Alert.Tasks, t.id, "New: ${t.title}", listOfNotNull(t.course.name, due?.let { "Due ${at(it)}" }).joinToString(" · "), open("task", t.id))
                before != null && due != null && due.isAfter(Instant.now()) && due.isBefore(soon) && t.id !in reminded ->
                    show(Alert.Tasks, t.id, "Due ${at(due)}: ${t.title}", t.course.name, open("task", t.id))
            }
        }
        seen.put("tasks", tasks.associate { it.id to "" })
        seen.put("reminded", tasks.filter { t -> t.due?.let { runCatching { Instant.parse(it) }.getOrNull() }?.isBefore(soon) == true }.associate { it.id to "" })
    }

    /** This week and next, as WebUntis shows them now; only lessons from today on count. */
    private suspend fun timetable() {
        val today = LocalDate.now()
        val lessons = listOf(today, today.plusWeeks(1))
            .flatMap { api.get<Week>("/api/v1/untis/week?kind=me&date=$it").lessons }
            .filter { it.date >= today.toString() }
        val now = lessons.associate { key(it) to signature(it) }
        val before = seen.map("lessons") ?: return seen.put("lessons", now)
        lessons.filter { l -> before[key(l)] != signature(l) && (l.state != "normal" || key(l) in before) }.forEach { l ->
            val what = when (l.state) {
                "cancelled" -> "Cancelled"
                "exam" -> "Exam"
                "event" -> "Event"
                else -> "Changed"
            }
            val details = listOf(
                places(l.rooms, "Room"),
                places(l.teachers, "Teacher"),
                l.note,
            ).filter { it.isNotBlank() }.joinToString("\n")
            show(Alert.Timetable, key(l), "$what: ${l.subject}, ${day(l.date)} ${clock(l.start)}", details.ifBlank { l.subjectLong }, open("timetable", l.date))
        }
        seen.put("lessons", now)
    }

    /** Exams and homework come from the server's last WebUntis pull, which this asks to refresh when it is old. */
    private suspend fun agenda() {
        runCatching { api.run("POST", "/api/v1/untis/absences/sync") }
        val agenda = api.get<Agenda>("/api/v1/untis/agenda").agenda
        val exams = agenda.exams.associateBy { "${it.date} ${it.start} ${it.subject} ${it.name}" }
        val homework = agenda.homework.filter { !it.completed && it.due >= LocalDate.now().toString() }.associateBy { it.id.toString() }
        seen.map("exams")?.let { before ->
            exams.filterKeys { it !in before }.forEach { (k, e) ->
                val text = listOf(listOf(day(e.date), clock(e.start), e.rooms.joinToString()).filter { it.isNotBlank() }.joinToString(" · "), e.text)
                show(Alert.Timetable, k, "Exam: ${e.name.ifBlank { e.subject }}", text.filter { it.isNotBlank() }.joinToString("\n"), open("timetable", e.date))
            }
        }
        seen.map("homework")?.let { before ->
            homework.filterKeys { it !in before }.forEach { (k, h) ->
                show(Alert.Timetable, "hw$k", "Homework: ${h.subject}, due ${day(h.due)}", h.text, open("timetable", h.due))
            }
        }
        seen.put("exams", exams.mapValues { "" })
        seen.put("homework", homework.mapValues { "" })
    }

    private fun show(channel: Alert, tag: String, title: String, text: String, open: Intent) =
        Notify.show(applicationContext, channel, tag, title, text, open)

    private fun open(kind: String, id: String, name: String = "") =
        Intent().putExtra(Open.KIND, kind).putExtra(Open.ID, id).putExtra(Open.NAME, name)

    private fun key(l: Lesson) = "${l.date} ${l.start} ${l.subject}"

    private fun signature(l: Lesson) =
        listOf(l.state, l.rooms.joinToString { it.name }, l.teachers.joinToString { it.name }, l.note).joinToString("|")

    /** `Room B3.12 instead of A1.04`, empty when nothing was replaced. */
    private fun places(refs: List<Ref>, what: String) =
        refs.filter { it.was != null }.joinToString("\n") { "$what ${it.name} instead of ${it.was}" }

    private fun day(iso: String) = runCatching { LocalDate.parse(iso).format(DateTimeFormatter.ofPattern("EEE d MMM")) }.getOrDefault(iso)

    private fun clock(minutes: Int) = "%d:%02d".format(minutes / 60, minutes % 60)

    private fun at(t: Instant) = t.atZone(java.time.ZoneId.systemDefault()).format(DateTimeFormatter.ofPattern("EEE d MMM, HH:mm"))
}

/** What the last check saw, per kind; null before the first check, which only looks and never notifies. */
private class Seen(context: Context) {
    private val prefs = context.getSharedPreferences("seen", Context.MODE_PRIVATE)

    fun map(kind: String): Map<String, String>? =
        prefs.getStringSet(kind, null)?.associate { it.substringBefore('\t') to it.substringAfter('\t', "") }

    fun put(kind: String, value: Map<String, String>) =
        prefs.edit { putStringSet(kind, value.map { (k, v) -> "$k\t$v" }.toSet()) }
}
