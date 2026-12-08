package vip.danidev.uschool.ui

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

/** An item that takes an own name and a hidden flag; `kind` as in `/api/v1/prefs/{kind}`. */
data class Pref(val kind: String, val id: String, val name: String, val original: String, val hidden: Boolean)

private data class Change(val name: String? = null, val hidden: Boolean? = null)

// A change shows at once and stays laid over the lists, which can take seconds to come back from the server.
private val pending = mutableStateMapOf<String, Change>()

// A moved order, for the list it was moved in: once the list comes back changed, the server's order counts.
private val moves = mutableStateMapOf<String, Pair<List<String>, List<String>>>()

fun Pref.live(): Pref = pending["$kind:$id"]?.let { c -> copy(name = c.name ?: name, hidden = c.hidden ?: hidden) } ?: this

/** The items with their prefs as changed in this session, in a just moved order. */
fun <T> List<T>.prefs(kind: String, of: (T) -> Pref): List<Pair<T, Pref>> {
    val items = map { it to of(it).live() }
    val (before, after) = moves[kind] ?: return items
    val slots = items.indices.filter { items[it].second.id in before }
    if (slots.map { items[it].second.id } != before) return items
    val byId = items.associateBy { it.second.id }
    return items.toMutableList().apply { slots.forEachIndexed { i, slot -> this[slot] = byId.getValue(after[i]) } }
}

/**
 * Puts `id` where `over` is in `all` (the whole list in the server's order) and returns it up to the lower of the two
 * places, as the website: items below keep the service's order, so new chats still come in on top of them.
 */
private fun moved(all: List<String>, id: String, over: String): List<String> {
    val from = all.indexOf(id)
    val to = all.indexOf(over)
    val order = all.filter { it != id }.toMutableList()
    order.add(to, id)
    return order.take(maxOf(from, to) + 1)
}

/**
 * A row whose long press offers Rename, Hide or Show and, with `order` (every id of the list in the server's order),
 * Move up and Move down among the `shown` ids, and with `first` an entry of that name that moves it to the top; `extra`
 * adds entries. `content` gets the modifier that clicks.
 */
@Composable
fun PrefRow(
    p: Pref,
    onClick: () -> Unit,
    refresh: () -> Unit,
    order: List<String>? = null,
    shown: List<String> = emptyList(),
    first: String? = null,
    extra: @Composable (close: () -> Unit) -> Unit = {},
    content: @Composable (Modifier) -> Unit,
) {
    val act = rememberAction()
    var menu by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    val key = "${p.kind}:${p.id}"
    val path = "/api/v1/prefs/${p.kind}"

    fun change(c: Change, body: kotlinx.serialization.json.JsonObject) {
        pending[key] = (pending[key] ?: Change()).let { Change(c.name ?: it.name, c.hidden ?: it.hidden) }
        act {
            try {
                run("PUT", "$path/${enc(p.id)}", body)
            } catch (e: Exception) {
                pending.remove(key)
                throw e
            }
            refresh()
        }
    }

    fun move(by: Int) {
        val all = order ?: return
        val at = shown.indexOf(p.id)
        val over = shown.getOrNull(at + by) ?: return
        moves[p.kind] = shown to shown.toMutableList().apply { removeAt(at); add(at + by, p.id) }
        act {
            run("PUT", path, buildJsonObject { put("order", JsonArray(moved(all, p.id, over).map(::JsonPrimitive))) })
            refresh()
        }
    }

    Box {
        content(Modifier.combinedClickable(onLongClick = { menu = true }, onClick = onClick))
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text("Rename") }, {
                menu = false
                renaming = true
            }, leadingIcon = { Icon(Icons.Filled.Edit, null) })
            DropdownMenuItem({ Text(if (p.hidden) "Show" else "Hide") }, {
                menu = false
                change(Change(hidden = !p.hidden), buildJsonObject { put("hidden", JsonPrimitive(!p.hidden)) })
            }, leadingIcon = { Icon(if (p.hidden) Icons.Filled.Visibility else Icons.Filled.VisibilityOff, null) })
            val at = shown.indexOf(p.id)
            if (first != null && order != null && at > 0) {
                DropdownMenuItem({ Text(first) }, {
                    menu = false
                    move(-at)
                }, leadingIcon = { Icon(Icons.Filled.Star, null) })
            }
            if (order != null && at > 0) {
                DropdownMenuItem({ Text("Move up") }, {
                    menu = false
                    move(-1)
                }, leadingIcon = { Icon(Icons.Filled.ArrowUpward, null) })
            }
            if (order != null && at >= 0 && at < shown.lastIndex) {
                DropdownMenuItem({ Text("Move down") }, {
                    menu = false
                    move(1)
                }, leadingIcon = { Icon(Icons.Filled.ArrowDownward, null) })
            }
            extra { menu = false }
        }
    }

    if (renaming) {
        Rename(p, { renaming = false }) { name ->
            renaming = false
            // empty, or the service's own name, puts the service's name back
            val own = name.takeIf { it.isNotEmpty() && it != p.original }
            if (name != p.name) change(Change(name = own ?: p.original), buildJsonObject { put("name", own?.let(::JsonPrimitive) ?: JsonNull) })
        }
    }
}

@Composable
private fun Rename(p: Pref, dismiss: () -> Unit, save: (String) -> Unit) {
    var name by remember { mutableStateOf(p.name) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Rename") },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = { name = it.take(80) },
                placeholder = { Text(p.original) },
                supportingText = { if (p.original.isNotBlank() && p.original != p.name) Text("Empty puts back ${p.original}") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions { save(name.trim()) },
            )
        },
        confirmButton = { TextButton(onClick = { save(name.trim()) }) { Text("Save") } },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}

/** The fold of hidden items at the end of a list. */
@Composable
fun HiddenHeader(count: Int, open: Boolean, toggle: () -> Unit) {
    ListItem(
        modifier = Modifier.combinedClickable(onClick = toggle),
        leadingContent = { Icon(Icons.Filled.VisibilityOff, null) },
        headlineContent = { Text("Hidden") },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("$count", style = MaterialTheme.typography.labelLarge)
                Icon(if (open) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore, null)
            }
        },
    )
}
