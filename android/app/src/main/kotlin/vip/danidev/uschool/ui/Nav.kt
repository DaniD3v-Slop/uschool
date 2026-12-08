package vip.danidev.uschool.ui

import androidx.compose.runtime.Composable
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.navigation
import androidx.navigation.toRoute
import kotlinx.serialization.Serializable

/** The routes: one graph per tab, so each tab keeps its own back stack. */
object Nav {
    @Serializable data object Courses
    @Serializable data object Schedule
    @Serializable data object Tasks
    @Serializable data object Mail
    @Serializable data object More

    @Serializable data object ChatList
    /** `team` and `teamName` are set for a channel, whose screen then links to the team's channels. */
    @Serializable data class Chat(val id: String, val name: String, val team: String = "", val teamName: String = "")
    @Serializable data object CourseList
    @Serializable data class Team(val id: String, val name: String)
    @Serializable data class ChannelFiles(val team: String, val channel: String, val name: String)
    @Serializable data class DriveFolder(val id: String, val name: String)
    @Serializable data class MoodleCourse(val id: Long, val name: String)
    @Serializable data class MoodlePage(val file: String, val name: String)
    @Serializable data class Choice(val cmid: Long, val course: Long, val name: String)
    @Serializable data object TaskList
    @Serializable data class TeamsAssignment(val classId: String, val id: String)
    @Serializable data class MoodleAssignment(val cmid: Long, val course: Long)
    @Serializable data object MailList
    @Serializable data class MailThread(val id: String)
    @Serializable data class Compose(val mode: String, val id: String? = null, val to: String = "", val subject: String = "")
    @Serializable data object MoreList
    @Serializable data object Absences
    @Serializable data class Timetable(val kind: String = "me", val id: Long = 0, val date: String? = null)
    @Serializable data object Books
    @Serializable data class Book(val id: Long, val title: String, val page: Int = 1)
    @Serializable data object Settings
    @Serializable data object SubjectList
    @Serializable data class SubjectEdit(val id: Long = 0)
}

@Composable
fun Nav(nav: NavHostController) {
    val back: () -> Unit = { nav.popBackStack() }
    NavHost(nav, startDestination = Nav.Courses) {
        navigation<Nav.Courses>(startDestination = Nav.CourseList) {
            composable<Nav.CourseList> { CourseList(nav) }
            composable<Nav.Team> { TeamScreen(it.toRoute(), nav) }
            composable<Nav.Chat> { ChatScreen(it.toRoute(), back) { t, name -> nav.navigate(Nav.Team(t, name)) } }
            composable<Nav.ChannelFiles> { ChannelFilesScreen(it.toRoute(), nav) }
            composable<Nav.DriveFolder> { DriveFolderScreen(it.toRoute(), nav) }
            composable<Nav.MoodleCourse> { MoodleCourseScreen(it.toRoute(), nav) }
            composable<Nav.MoodlePage> { MoodlePageScreen(it.toRoute(), back) }
            composable<Nav.Choice> { ChoiceScreen(it.toRoute(), back) }
            composable<Nav.MoodleAssignment> { MoodleAssignmentScreen(it.toRoute(), back) }
            composable<Nav.TeamsAssignment> { TeamsAssignmentScreen(it.toRoute(), back) }
        }
        navigation<Nav.Schedule>(startDestination = Nav.Timetable()) {
            // the tab's own timetable has no way back, the ones opened from it do
            composable<Nav.Timetable> { TimetableScreen(it.toRoute(), nav, back.takeIf { _ -> it.toRoute<Nav.Timetable>() != Nav.Timetable() }) }
            composable<Nav.MoodleAssignment> { MoodleAssignmentScreen(it.toRoute(), back) }
            composable<Nav.TeamsAssignment> { TeamsAssignmentScreen(it.toRoute(), back) }
        }
        navigation<Nav.Tasks>(startDestination = Nav.TaskList) {
            composable<Nav.TaskList> { TaskList(nav) }
            composable<Nav.TeamsAssignment> { TeamsAssignmentScreen(it.toRoute(), back) }
            composable<Nav.MoodleAssignment> { MoodleAssignmentScreen(it.toRoute(), back) }
        }
        navigation<Nav.Mail>(startDestination = Nav.MailList) {
            composable<Nav.MailList> { MailList(nav) }
            composable<Nav.MailThread> { MailThreadScreen(it.toRoute(), nav) }
            composable<Nav.Compose> { ComposeScreen(it.toRoute(), back) }
        }
        navigation<Nav.More>(startDestination = Nav.MoreList) {
            composable<Nav.MoreList> { MoreList(nav) }
            composable<Nav.ChatList> { ChatList(open = { nav.navigate(Nav.Chat(it.id, it.name)) }, back) }
            composable<Nav.Chat> { ChatScreen(it.toRoute(), back) }
            composable<Nav.Absences> { AbsencesScreen(back) }
            composable<Nav.Books> { BooksScreen(nav) }
            composable<Nav.Book> { BookScreen(it.toRoute(), back) }
            composable<Nav.Settings> { SettingsScreen(back) }
            composable<Nav.SubjectList> { SubjectsScreen(nav, back) }
            composable<Nav.SubjectEdit> { SubjectEditScreen(it.toRoute(), back) }
        }
    }
}
