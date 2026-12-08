package vip.danidev.uschool.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.material.icons.automirrored.filled.MenuBook
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import coil3.compose.AsyncImage
import coil3.compose.SubcomposeAsyncImage
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import vip.danidev.uschool.Book
import vip.danidev.uschool.BookHit
import vip.danidev.uschool.Fetched
import vip.danidev.uschool.Shelf
import vip.danidev.uschool.ShelfBook

@Composable
fun BooksScreen(nav: NavHostController) {
    val load = rememberLoad { fetch<Shelf>("/api/v1/books", it) }
    var showHidden by rememberSaveable { mutableStateOf(false) }
    Screen("Books", { nav.popBackStack() }) { modifier ->
        Loaded(load, modifier) { shelf ->
            when {
                !shelf.connected -> Empty("digi4school isn't connected: sign in under More › Settings")
                else -> LazyVerticalGrid(
                    GridCells.Adaptive(140.dp),
                    Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    val (hidden, shown) = shelf.books.prefs("book") { Pref("book", "${it.id}", it.name, it.original, it.hidden) }.partition { it.second.hidden }
                    val order = shelf.books.map { "${it.id}" }
                    val shownIds = shown.map { it.second.id }
                    val cell = @Composable { b: ShelfBook, p: Pref, inOrder: List<String>? ->
                        PrefRow(p, { nav.navigate(Nav.Book(b.id, p.name)) }, { load.refresh() }, inOrder, shownIds) { modifier ->
                            Cover(b.copy(name = p.name), modifier)
                        }
                    }
                    items(shown, key = { it.first.id }) { (b, p) -> cell(b, p, order) }
                    if (hidden.isNotEmpty()) {
                        item(span = { GridItemSpan(maxLineSpan) }) { HiddenHeader(hidden.size, showHidden) { showHidden = !showHidden } }
                        if (showHidden) items(hidden, key = { -it.first.id - 1 }) { (b, p) -> cell(b, p, null) }
                    }
                }
            }
        }
    }
}

@Composable
private fun Cover(b: ShelfBook, modifier: Modifier) {
    val api = LocalApi.current
    Column(modifier) {
        Box(Modifier.fillMaxWidth().aspectRatio(0.71f).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh)) {
            if (b.cover) {
                AsyncImage(api.url("/api/v1/books/${b.id}/cover.jpg"), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            } else {
                Icon(Icons.AutoMirrored.Filled.MenuBook, null, Modifier.align(Alignment.Center).size(48.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Text(b.name, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 6.dp))
        val state = when (b.state) {
            "loading", "text" -> if (b.pages > 0) "Downloading ${100 * b.done / b.pages} %" else "Downloading…"
            "error" -> b.error ?: "Download failed"
            else -> null
        }
        state?.let { Text(it, style = MaterialTheme.typography.labelSmall, color = if (b.state == "error") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant) }
        if (b.state == "loading" && b.pages > 0) LinearProgressIndicator(progress = { b.done.toFloat() / b.pages }, Modifier.fillMaxWidth().padding(top = 4.dp))
    }
}

/** A book page by page; the first opening downloads it on the server, which this follows until the pages are in. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BookScreen(route: Nav.Book, back: () -> Unit) {
    val load = rememberLoad(route.id) { Fetched(send<Book>("POST", "/api/v1/books/${route.id}/open"), false) }
    val book = load.value
    LaunchedEffect(book?.state) {
        if (book != null && book.state in setOf("none", "loading", "text")) {
            delay(3000)
            load.refresh()
        }
    }
    var sheet by remember { mutableStateOf<String?>(null) }
    val pager = rememberPagerState(route.page - 1) { book?.pages?.size ?: 0 }
    val scope = rememberCoroutineScope()
    val api = LocalApi.current
    Screen(
        route.title,
        back,
        actions = {
            IconButton(onClick = { sheet = "search" }) { Icon(Icons.Filled.Search, "Search") }
            if (book?.toc?.isNotEmpty() == true) IconButton(onClick = { sheet = "toc" }) { Icon(Icons.AutoMirrored.Filled.List, "Contents") }
        },
    ) { modifier ->
        Loaded(load, modifier) { b ->
            when {
                b.error != null -> Problem(b.error) { load.refresh() }
                b.pages.isEmpty() -> Column(Modifier.fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                    Text("Downloading the book…")
                    LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 12.dp))
                }
                else -> {
                    var scale by remember { mutableFloatStateOf(1f) }
                    var offset by remember { mutableStateOf(Offset.Zero) }
                    val zoom = rememberTransformableState { z, pan, _ ->
                        scale = (scale * z).coerceIn(1f, 5f)
                        offset = if (scale == 1f) Offset.Zero else offset + pan
                    }
                    LaunchedEffect(pager.currentPage) {
                        scale = 1f
                        offset = Offset.Zero
                    }
                    // while it downloads, pages past `done` aren't on the server yet
                    val loading = b.state == "loading" || b.state == "text"
                    Column(Modifier.fillMaxSize()) {
                        if (loading) LinearProgressIndicator(progress = { b.done.toFloat() / b.pages.size }, Modifier.fillMaxWidth())
                        HorizontalPager(pager, Modifier.weight(1f), userScrollEnabled = scale == 1f, beyondViewportPageCount = 1) { i ->
                            val p = b.pages[i]
                            Box(Modifier.fillMaxSize().transformable(zoom, canPan = { scale > 1f }), contentAlignment = Alignment.Center) {
                                if (loading && i >= b.done) {
                                    Box(Modifier.fillMaxWidth().aspectRatio((p.w / p.h).toFloat()).background(MaterialTheme.colorScheme.surfaceContainerHigh), contentAlignment = Alignment.Center) {
                                        Text("Downloading… ${100 * b.done / b.pages.size} %", color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                } else {
                                SubcomposeAsyncImage(
                                    api.url("/api/v1/books/${b.id}/pages/${i + 1}.svg"),
                                    "Page ${p.label}",
                                    modifier = Modifier.fillMaxWidth().aspectRatio((p.w / p.h).toFloat()).background(Color.White).graphicsLayer {
                                        if (i == pager.currentPage) {
                                            scaleX = scale
                                            scaleY = scale
                                            translationX = offset.x
                                            translationY = offset.y
                                        }
                                    },
                                    error = {
                                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                            Text("This page didn't load", color = Color.DarkGray)
                                        }
                                    },
                                )
                                }
                            }
                        }
                        Text(
                            "${b.pages.getOrNull(pager.currentPage)?.label ?: ""} · ${pager.currentPage + 1}/${b.pages.size}",
                            Modifier.align(Alignment.CenterHorizontally).padding(8.dp),
                            style = MaterialTheme.typography.labelMedium,
                        )
                    }
                }
            }
        }
    }
    val go: (Int) -> Unit = { page ->
        sheet = null
        scope.launch { pager.scrollToPage(page - 1) }
    }
    when (sheet) {
        "toc" -> ModalBottomSheet(onDismissRequest = { sheet = null }) {
            LazyColumn {
                items(book?.toc.orEmpty()) { t ->
                    ListItem(
                        modifier = Modifier.clickable { go(t.page) },
                        headlineContent = { Text(t.title) },
                        trailingContent = { Text(book?.pages?.getOrNull(t.page - 1)?.label.orEmpty()) },
                    )
                }
            }
        }
        "search" -> ModalBottomSheet(onDismissRequest = { sheet = null }) { BookSearch(route.id, go) }
    }
}

@Composable
private fun BookSearch(book: Long, go: (Int) -> Unit) {
    var q by rememberSaveable { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<BookHit>>(emptyList()) }
    val act = rememberAction()
    LaunchedEffect(q) {
        delay(300)
        if (q.isBlank()) hits = emptyList() else act { hits = get<List<BookHit>>("/api/v1/books/search?q=${enc(q)}&book=$book") }
    }
    Column(Modifier.padding(horizontal = 16.dp)) {
        OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth(), placeholder = { Text("Search this book") }, singleLine = true)
        LazyColumn {
            items(hits) { h ->
                ListItem(
                    modifier = Modifier.clickable { go(h.page) },
                    overlineContent = { Text("Page ${h.label}") },
                    headlineContent = { Text(marked(h.snippet), maxLines = 3, overflow = TextOverflow.Ellipsis) },
                )
            }
        }
    }
}

/** A snippet whose `\u0002…\u0003` parts are the matched words. */
fun marked(s: String) = buildAnnotatedString {
    s.split('\u0002').forEachIndexed { i, part ->
        if (i == 0) append(part) else {
            withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(part.substringBefore('\u0003')) }
            append(part.substringAfter('\u0003', ""))
        }
    }
}
