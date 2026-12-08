package vip.danidev.uschool

import kotlinx.serialization.Serializable

// The server's shapes as docs/API.md describes them, with the fields the app shows.

@Serializable
data class Account(val name: String = "", val email: String = "")

@Serializable
data class Device(val state: String, val userCode: String, val url: String, val expiresAt: Double = 0.0)

@Serializable
data class MicrosoftConnection(val connected: Boolean, val device: Device? = null)

@Serializable
data class UntisLogin(
    val connected: Boolean,
    val blocked: Boolean = false,
    val server: String = "",
    val school: String = "",
    val user: String = "",
    val place: String = "",
)

@Serializable
data class LoginStatus(val connected: Boolean, val blocked: Boolean = false, val user: String = "", val url: String = "")

@Serializable
data class Connections(
    val microsoft: MicrosoftConnection,
    val untis: UntisLogin,
    val moodle: LoginStatus,
    val digi4school: LoginStatus,
)

@Serializable
data class Me(val account: Account, val connections: Connections)

@Serializable
data class ErrorBody(val error: String, val detail: String = "", val service: String? = null)

@Serializable
data class Page<T>(val items: List<T>, val failed: List<ErrorBody> = emptyList())

// Chats

@Serializable
data class Last(val from: String, val mine: Boolean, val text: String, val time: String? = null)

@Serializable
data class Chat(
    val id: String,
    val kind: String,
    val name: String,
    val original: String = "",
    val hidden: Boolean,
    val unread: Boolean,
    val last: Last? = null,
)

@Serializable
data class ChatFile(val name: String, val type: String, val size: Long? = null, val url: String? = null)

@Serializable
data class Block(val text: String, val size: String = "", val bold: Boolean = false, val subtle: Boolean = false)

@Serializable
data class Action(val title: String, val url: String)

@Serializable
data class Card(val blocks: List<Block> = emptyList(), val actions: List<Action> = emptyList(), val images: List<String> = emptyList())

@Serializable
data class Message(
    val id: String,
    val from: String,
    val html: String,
    val mine: Boolean,
    val deleted: Boolean = false,
    val edited: Boolean = false,
    val subject: String? = null,
    val time: String? = null,
    val files: List<ChatFile> = emptyList(),
    val cards: List<Card> = emptyList(),
)

@Serializable
data class Messages(val messages: List<Message>, val cursor: String? = null)

// Courses

@Serializable
data class Channel(
    val id: String,
    val name: String,
    val original: String,
    val hidden: Boolean,
    val channels: List<Channel> = emptyList(),
)

@Serializable
data class Course(
    val id: String,
    val source: String,
    val name: String,
    val original: String = "",
    val hidden: Boolean,
    val short: String? = null,
    val grade: String? = null,
    val channels: List<Channel> = emptyList(),
)

@Serializable
data class FileLink(val id: String, val name: String, val mime: String = "", val size: Long = 0, val modified: String? = null)

@Serializable
data class ModuleDate(val label: String, val time: String? = null)

@Serializable
data class Module(
    val cmid: Long,
    val name: String,
    val type: String,
    val url: String = "",
    val description: String = "",
    val files: List<FileLink> = emptyList(),
    val done: Boolean = false,
    val link: String? = null,
    val restricted: String? = null,
    val status: String? = null,
    val grade: String? = null,
    val dates: List<ModuleDate> = emptyList(),
)

@Serializable
data class Section(val id: Long, val name: String, val summary: String = "", val modules: List<Module> = emptyList())

@Serializable
data class GradeRow(val name: String, val grade: String, val range: String = "", val percentage: String = "")

@Serializable
data class CourseDetail(
    val id: Long,
    val name: String,
    val total: String? = null,
    val grades: List<GradeRow> = emptyList(),
    val sections: List<Section> = emptyList(),
    val url: String = "",
)

@Serializable
data class ChoiceOption(
    val id: Long,
    val text: String,
    val checked: Boolean,
    val disabled: Boolean,
    val count: Int? = null,
    val max: Int? = null,
    val people: List<String> = emptyList(),
)

@Serializable
data class Choice(
    val name: String,
    val intro: String = "",
    val multiple: Boolean,
    val answered: Boolean,
    val canAnswer: Boolean,
    val note: String = "",
    val options: List<ChoiceOption>,
)

@Serializable
data class Html(val html: String)

@Serializable
data class Item(
    val id: String,
    val name: String,
    val folder: Boolean,
    val count: Int? = null,
    val size: Long? = null,
    val modified: String? = null,
)

@Serializable
data class ChannelFolder(val id: String, val name: String, val items: List<Item>)

@Serializable
data class Folder(val items: List<Item>)

// Assignments

@Serializable
data class CourseRef(val id: String, val name: String)

@Serializable
data class Task(
    val id: String,
    val source: String,
    val title: String,
    val original: String = "",
    val hidden: Boolean,
    val course: CourseRef,
    val due: String? = null,
    val closes: String? = null,
    val state: String,
    val maxPoints: Double? = null,
)

@Serializable
data class Resource(val id: String? = null, val name: String, val kind: String = "", val file: String? = null, val url: String? = null)

@Serializable
data class TeamsSubmission(
    val status: String? = null,
    val submitted: String? = null,
    val returned: String? = null,
    val points: Double? = null,
    val feedback: List<String> = emptyList(),
    val resources: List<Resource> = emptyList(),
)

@Serializable
data class TeamsAssignment(
    val id: String,
    val classId: String,
    val className: String,
    val title: String,
    val due: String? = null,
    val closes: String? = null,
    val points: Double? = null,
    val instructions: String = "",
    val resources: List<Resource> = emptyList(),
    val submission: TeamsSubmission? = null,
    val canEdit: Boolean? = null,
    val canUndo: Boolean? = null,
)

@Serializable
data class MoodleSubmission(
    val status: String,
    val canEdit: Boolean,
    val needsSubmit: Boolean,
    val locked: Boolean = false,
    val grading: String = "",
    val files: List<FileLink> = emptyList(),
    val text: String = "",
)

@Serializable
data class Feedback(val grade: String = "", val comments: String = "", val files: List<FileLink> = emptyList())

@Serializable
data class MoodleAssignment(
    val cmid: Long,
    val name: String,
    val course: String = "",
    val description: String = "",
    val attachments: List<FileLink> = emptyList(),
    val due: String? = null,
    val cutoff: String? = null,
    val files: Boolean,
    val onlineText: Boolean,
    val submitButton: Boolean,
    val submission: MoodleSubmission? = null,
    val feedback: Feedback? = null,
)

@Serializable
data class Upload(val id: String)

// Mail

@Serializable
data class Address(val name: String = "", val address: String = "")

@Serializable
data class MailSummary(
    val id: String,
    val subject: String,
    val from: Address,
    val to: List<Address> = emptyList(),
    val preview: String = "",
    val read: Boolean,
    val flagged: Boolean = false,
    val attachments: Boolean = false,
    val time: String? = null,
)

@Serializable
data class Mails(val messages: List<MailSummary>, val cursor: String? = null)

@Serializable
data class MailFile(val id: String, val name: String, val type: String = "", val size: Long? = null, val url: String)

@Serializable
data class Mail(
    val id: String,
    val subject: String,
    val from: Address,
    val to: List<Address> = emptyList(),
    val cc: List<Address> = emptyList(),
    val html: String,
    val files: List<MailFile> = emptyList(),
    val time: String? = null,
)

@Serializable
data class MailThread(val subject: String, val messages: List<Mail>)

@Serializable
data class Person(val id: String, val name: String, val address: String? = null, val user: Boolean = false)

// Absences

@Serializable
data class SyncStatus(
    val connected: Boolean,
    val blocked: Boolean = false,
    val stale: Boolean = false,
    val lastSync: String? = null,
    val lastError: String? = null,
)

@Serializable
data class Absence(
    val id: Long,
    val start: Int,
    val end: Int,
    val excused: Boolean,
    val late: Boolean = false,
    val lateMinutes: Int = 0,
    val units: List<String> = emptyList(),
    val untisReason: String = "",
)

@Serializable
data class Day(
    val date: String,
    val status: String,
    val reason: String = "",
    val onlyLate: Boolean = false,
    val exportedAt: String? = null,
    val absences: List<Absence> = emptyList(),
)

@Serializable
data class Absences(val sync: SyncStatus, val name: String = "", val klasse: String = "", val days: List<Day> = emptyList())

@Serializable
data class Stats(
    val subject: String,
    val subjectLong: String = "",
    val held: Int,
    val present: Int,
    val excused: Int,
    val unexcused: Int,
    val percent: Double? = null,
)

@Serializable
data class Range(val key: String, val label: String)

@Serializable
data class Attendance(val total: Stats? = null, val subjects: List<Stats> = emptyList(), val range: Range? = null)

// Books

@Serializable
data class ShelfBook(
    val id: Long,
    val name: String,
    val original: String = "",
    val publisher: String = "",
    val hidden: Boolean,
    val cover: Boolean,
    val state: String,
    val pages: Int = 0,
    val done: Int = 0,
    val error: String? = null,
)

@Serializable
data class Shelf(val connected: Boolean, val blocked: Boolean = false, val user: String = "", val books: List<ShelfBook> = emptyList())

@Serializable
data class BookPage(val label: String, val w: Double, val h: Double)

@Serializable
data class TocEntry(val title: String, val page: Int)

@Serializable
data class Book(
    val id: Long,
    val title: String,
    val pages: List<BookPage> = emptyList(),
    val toc: List<TocEntry> = emptyList(),
    val state: String,
    val done: Int = 0,
    val error: String? = null,
)

@Serializable
data class BookHit(val book: Long, val page: Int, val label: String, val snippet: String, val title: String)

@Serializable
data class Ref(val id: Long, val name: String, val long: String = "", val was: String? = null)

@Serializable
data class Lesson(
    val date: String,
    val start: Int,
    val end: Int,
    val subject: String,
    val subjectLong: String = "",
    val classes: List<Ref> = emptyList(),
    val teachers: List<Ref> = emptyList(),
    val rooms: List<Ref> = emptyList(),
    val state: String = "normal",
    val note: String = "",
)

@Serializable
data class Week(val name: String = "", val monday: String, val lessons: List<Lesson>)

@Serializable
data class Exam(val date: String, val start: Int, val end: Int, val subject: String, val name: String = "", val kind: String = "", val rooms: List<String> = emptyList(), val text: String = "")

@Serializable
data class Homework(val id: Long, val subject: String, val given: String, val due: String, val text: String, val remark: String = "", val completed: Boolean = false)

@Serializable
data class AgendaParts(val homework: List<Homework> = emptyList(), val exams: List<Exam> = emptyList())

@Serializable
data class Agenda(val sync: SyncStatus? = null, val agenda: AgendaParts)

@Serializable
data class Count(val count: Int)

@Serializable
data class Element(val id: Long, val name: String, val long: String = "")

@Serializable
data class Elements(val classes: List<Element> = emptyList(), val teachers: List<Element> = emptyList(), val rooms: List<Element> = emptyList())

@Serializable
data class Subject(
    val id: Long,
    val name: String,
    val hue: Int? = null,
    val hidden: Boolean = false,
    val untis: List<String> = emptyList(),
    val courses: List<String> = emptyList(),
    val books: List<String> = emptyList(),
)

/** A subject as it is saved: [Subject] without the id. */
@Serializable
data class SubjectInput(
    val name: String,
    val hue: Int? = null,
    val hidden: Boolean = false,
    val untis: List<String> = emptyList(),
    val courses: List<String> = emptyList(),
    val books: List<String> = emptyList(),
)

fun Subject.input() = SubjectInput(name, hue, hidden, untis, courses, books)

@Serializable
data class Code(val code: String, val name: String = "")

@Serializable
data class Subjects(val subjects: List<Subject> = emptyList(), val untis: List<Code> = emptyList())
