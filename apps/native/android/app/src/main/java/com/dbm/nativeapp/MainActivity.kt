package com.dbm.nativeapp

import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.concurrent.ConcurrentHashMap

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        val demo = BuildConfig.ALLOW_DEMO && intent.getBooleanExtra("demo", false)
        if (!demo) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        val factory = object : ViewModelProvider.Factory {
            override fun <T : ViewModel> create(modelClass: Class<T>): T = DbmViewModel(application, demo) as T
        }
        setContent { DbmApp(viewModel(factory = factory)) }
    }
}

private val Bg = Color(0xff161618); private val Chrome = Color(0xff1c1c1e)
private val Sidebar = Color(0xff1f1f21); private val GridHeader = Color(0xff1a1a1c)
private val GridRowBorder = Color(0xff202023)
private val Control = Color(0xff2a2a2d); private val ControlActive = Color(0xff3a3a3d)
private val Border = Color(0xff2a2a2d); private val BorderStrong = Color(0xff353538)
private val TextStrong = Color(0xfff5f5f7); private val Text = Color(0xffe8e8ea)
private val Secondary = Color(0xffc7c7cc); private val Muted = Color(0xffa0a0a6); private val Faint = Color(0xff808087)
private val Accent = Color(0xff4c9aff); private val AccentStrong = Color(0xff3b78c7)
private val Success = Color(0xff5ad394); private val Warning = Color(0xfff0b14c); private val Danger = Color(0xffff8a80)
private val Palette = listOf("#4c9aff", "#ff9f43", "#3dd6c6", "#b48cff", "#ff6b8a", "#7ed957", "#f0b14c", "#8e8e93")
private val Shape0 = RoundedCornerShape(0.dp)
private val Shape5 = RoundedCornerShape(5.dp)
private val Shape6 = RoundedCornerShape(6.dp)
private val Shape7 = RoundedCornerShape(7.dp)
private val Shape15 = RoundedCornerShape(15.dp)
private val SecondaryBorder = BorderStroke(1.dp, BorderStrong)
private val PrimaryButtonPadding = PaddingValues(horizontal = 13.dp, vertical = 7.dp)
private val SecondaryButtonPadding = PaddingValues(horizontal = 12.dp, vertical = 7.dp)
private val SmallButtonPadding = PaddingValues(horizontal = 9.dp, vertical = 5.dp)
private val UiFont = FontFamily(
    Font(R.font.red_hat_mono_regular, FontWeight.Normal),
    Font(R.font.red_hat_mono_bold, FontWeight.Bold),
    Font(R.font.red_hat_mono_italic, FontWeight.Normal, FontStyle.Italic),
    Font(R.font.red_hat_mono_bold_italic, FontWeight.Bold, FontStyle.Italic),
)
private val MonoFont = UiFont
private val FieldUiStyle = TextStyle(Text, 13.sp, fontFamily = UiFont)
private val FieldMonoStyle = TextStyle(Text, 13.sp, fontFamily = MonoFont)
private val EditorStyle = TextStyle(Text, 12.sp, fontFamily = MonoFont)
private val HeaderCellStyle = TextStyle(Text, 11.sp, fontFamily = MonoFont)
private val BodyCellStyle = TextStyle(Text, 12.sp, fontFamily = MonoFont)
private val HeaderCellModifier = Modifier.width(160.dp).height(34.dp).padding(horizontal = 8.dp, vertical = 7.dp)
private val BodyCellModifier = Modifier.width(160.dp).height(32.dp).padding(horizontal = 8.dp, vertical = 7.dp)
private val AppColorScheme = darkColorScheme(background = Bg, surface = Chrome, primary = Accent, onPrimary = Color.White, onSurface = Text, error = Danger)
private val AppTypography = Typography().let { defaults ->
    defaults.copy(
        displayLarge = defaults.displayLarge.copy(fontFamily = UiFont),
        displayMedium = defaults.displayMedium.copy(fontFamily = UiFont),
        displaySmall = defaults.displaySmall.copy(fontFamily = UiFont),
        headlineLarge = defaults.headlineLarge.copy(fontFamily = UiFont),
        headlineMedium = defaults.headlineMedium.copy(fontFamily = UiFont),
        titleLarge = defaults.titleLarge.copy(fontFamily = UiFont),
        titleSmall = defaults.titleSmall.copy(fontFamily = UiFont),
        labelMedium = defaults.labelMedium.copy(fontFamily = UiFont),
        labelSmall = defaults.labelSmall.copy(fontFamily = UiFont),
        bodyLarge = TextStyle(fontFamily = UiFont, fontSize = 13.sp),
        bodyMedium = TextStyle(fontFamily = UiFont, fontSize = 13.sp),
        bodySmall = TextStyle(fontFamily = UiFont, fontSize = 12.sp),
        labelLarge = TextStyle(fontFamily = UiFont, fontSize = 12.sp),
        titleMedium = TextStyle(fontFamily = UiFont, fontSize = 15.sp, fontWeight = FontWeight.SemiBold),
        headlineSmall = TextStyle(fontFamily = UiFont, fontSize = 17.sp, fontWeight = FontWeight.SemiBold),
    )
}
private val ProfileColorCache = ConcurrentHashMap<String, Color>()
private fun profileColor(value: String?): Color {
    val key = value ?: return Accent
    return ProfileColorCache.computeIfAbsent(key) { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrDefault(Accent) }
}
private fun engineTitle(value: String) = when(value) { "postgres" -> "PostgreSQL"; "mysql" -> "MySQL"; else -> "Redis" }

@Composable fun DbmApp(vm: DbmViewModel = viewModel()) {
    val owner = LocalLifecycleOwner.current
    val activity = LocalActivity.current
    DisposableEffect(owner, activity) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP && activity?.isChangingConfigurations != true) vm.background()
            if (event == Lifecycle.Event.ON_START) vm.foreground()
        }
        owner.lifecycle.addObserver(observer); onDispose { owner.lifecycle.removeObserver(observer) }
    }
    MaterialTheme(colorScheme = AppColorScheme, typography = AppTypography) {
        Surface(Modifier.fillMaxSize(), color = Bg) { Column(Modifier.safeDrawingPadding()) {
            if (vm.demo) Text("Demo data", Modifier.fillMaxWidth().background(Control).padding(horizontal = 12.dp, vertical = 4.dp), color = Muted, fontSize = 11.sp)
            if (vm.state.busy) LinearProgressIndicator(Modifier.fillMaxWidth().height(1.dp).testTag("loading"), color = Accent, trackColor = Border)
            if (vm.state.screen != Screen.Form) vm.state.error?.let { Feedback(it, Danger) }
            when (vm.state.screen) {
                Screen.Connections -> Connections(vm)
                Screen.Form -> Form(vm)
                Screen.Query, Screen.Explorer, Screen.Browse -> Workbench(vm)
            }
        } }
    }
}

@Composable private fun Connections(vm: DbmViewModel) {
    var deleting by remember { mutableStateOf<Profile?>(null) }
    Column(Modifier.fillMaxSize().background(Sidebar)) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            DbIcon(Icon.Database, Accent); Spacer(Modifier.width(9.dp)); Text("Anybase", color = TextStrong, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        }
        Text("Connections", color = Muted, fontWeight = FontWeight.SemiBold, fontSize = 11.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
        LazyColumn(Modifier.weight(1f).padding(horizontal = 8.dp)) {
            if (!vm.state.busy && vm.state.profiles.isEmpty()) item { Text("No saved connections.", color = Muted, modifier = Modifier.padding(10.dp).testTag("empty")) }
            items(vm.state.profiles, key = { it.id }) { p ->
                Row(Modifier.fillMaxWidth().heightIn(min = 54.dp).clip(Shape6).clickable(enabled = !vm.state.busy) { vm.select(p) }.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Dot(profileColor(p.color), false); Spacer(Modifier.width(10.dp))
                    Column(Modifier.weight(1f)) { Text(p.name, color = Text, fontWeight = FontWeight.Medium); Text("${engineTitle(p.engine)}  ${p.host}:${p.port}", color = Faint, fontSize = 11.sp, maxLines = 1) }
                    SmallButton("Delete", danger = true, enabled = !vm.state.busy) { deleting = p }
                }
            }
        }
        // The screen's one primary action, as on desktop; Import URL opens the same form with its URL field focused.
        Row(Modifier.fillMaxWidth().border(0.5.dp, Border).padding(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton("Import URL", Icon.Link, Modifier.testTag("import-url"), !vm.state.busy) { vm.add(importing = true) }
            PrimaryButton("New connection", Icon.Plus, Modifier.weight(1f).testTag("add"), !vm.state.busy) { vm.add() }
        }
    }
    deleting?.let { p -> AlertDialog(onDismissRequest = { deleting = null }, containerColor = Color(0xff262629), title = { Text("Delete ${p.name}?") }, text = { Text("This removes the saved connection and its local query history.", color = Secondary) }, confirmButton = { SmallButton("Delete connection", true) { deleting = null; vm.delete(p.id) } }, dismissButton = { SmallButton("Cancel") { deleting = null } }) }
}

@Composable private fun Form(vm: DbmViewModel) {
    val d = vm.draft
    val urlFocus = remember { FocusRequester() }
    BackHandler { if (!vm.state.busy) vm.cancelForm() }
    // The lazy item attaches during the first layout, so wait a frame before focusing it.
    LaunchedEffect(d.focusUrl) { if (d.focusUrl) { withFrameNanos {}; runCatching { urlFocus.requestFocus() }; vm.editDraft { it.copy(focusUrl = false) } } }
    LazyColumn(Modifier.fillMaxSize().background(Color(0xff262629)).padding(horizontal = 18.dp).testTag("profile-form"), verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(vertical = 18.dp)) {
        item { Row(verticalAlignment = Alignment.Top) { Column(Modifier.weight(1f)) { Text(if (d.id == null) "New connection" else "Edit connection", color = TextStrong, fontSize = 17.sp, fontWeight = FontWeight.SemiBold) }; SmallButton("Cancel", enabled = !vm.state.busy, action = vm::cancelForm) } }
        item {
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                // Pasting a URL imports it straight away, as on macOS; typing waits for Import or Go.
                GField("Connection URL · paste to fill the fields", d.url, Modifier.weight(1f), tag = "connection-url", keyboardType = KeyboardType.Uri, fieldModifier = Modifier.focusRequester(urlFocus), onGo = vm::importUrl) { v ->
                    val pasted = v.length - d.url.length > 1 && v.contains("://")
                    vm.editDraft { it.copy(url = v) }; if (pasted) vm.importUrl()
                }
                SecondaryButton("Import", modifier = Modifier.height(48.dp).testTag("apply-url"), enabled = !vm.state.busy && d.url.isNotBlank(), action = vm::importUrl)
            }
            d.urlFeedback?.let { Text(it, color = if (d.urlFailed) Danger else Success, fontSize = 11.sp, modifier = Modifier.padding(top = 6.dp).testTag("url-feedback")) }
        }
        item { Label("Database engine"); Row(Modifier.fillMaxWidth().background(Control, Shape7).padding(2.dp)) { listOf("postgres", "mysql", "redis").forEach { e -> Segment(engineTitle(e), d.engine == e, Modifier.weight(1f)) { vm.editDraft { it.copy(engine = e, port = when(e) { "postgres" -> "5432"; "mysql" -> "3306"; else -> "6379" }, database = if (e == "redis") "0" else "") } } } } }
        item { GField("Name", d.name) { vm.editDraft { x -> x.copy(name = it) } } }
        item { Label("Connection color"); Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) { Palette.forEach { hex -> val selected = d.color.equals(hex, true); Box(Modifier.size(30.dp).clip(Shape15).then(if(selected) Modifier.border(2.dp, Text, Shape15) else Modifier).clickable { vm.editDraft { it.copy(color = hex) } }.testTag("color-$hex"), contentAlignment = Alignment.Center) { Dot(profileColor(hex), true) } }; GField("Custom", d.color, Modifier.width(112.dp)) { vm.editDraft { x -> x.copy(color = it) } } } }
        item { Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { GField("Host", d.host, Modifier.weight(2f)) { vm.editDraft { x -> x.copy(host = it) } }; GField("Port", d.port, Modifier.weight(1f), keyboardType = KeyboardType.Number) { vm.editDraft { x -> x.copy(port = it) } } } }
        item { Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { GField(if(d.engine == "redis") "Username (optional)" else "User", d.username, Modifier.weight(1f)) { vm.editDraft { x -> x.copy(username = it) } }; GField(if(d.engine == "redis") "Database index" else "Database", d.database, Modifier.weight(1f)) { vm.editDraft { x -> x.copy(database = it) } } } }
        item { GField("Password", d.password, password = true, tag = "password") { vm.editDraft { x -> x.copy(password = it) } }; Text("Not saved on this device.", color = Faint, fontSize = 11.sp, modifier = Modifier.padding(top = 5.dp)) }
        item { Text("Connections are read-only and need TLS with a certificate your phone trusts.", color = Faint, fontSize = 11.sp) }
        vm.state.error?.let { item { Feedback(it, Danger) } }; vm.state.message?.let { item { Feedback(it, Success) } }
        item { Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) { SecondaryButton("Test", enabled = !vm.state.busy, action = vm::test); SecondaryButton("Save", modifier = Modifier.testTag("save"), enabled = !vm.state.busy) { vm.save() }; PrimaryButton("Save & connect", enabled = !vm.state.busy) { vm.save(true) } } }
    }
}

@Composable private fun Workbench(vm: DbmViewModel) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val wide = maxWidth >= 700.dp
    val drawer = rememberDrawerState(DrawerValue.Closed); val scope = rememberCoroutineScope()
    val s = vm.state
    // Hoisted above the drawer visibility check so portrait drawer close/reopen keeps filter and fold state.
    var schemaFilter by remember(s.active?.id, s.database) { mutableStateOf("") }
    var collapsedSchema by remember(s.active?.id, s.database) { mutableStateOf(emptySet<String>()) }
    val toggleCollapsed: (String) -> Unit = { key ->
        collapsedSchema = if (key in collapsedSchema) collapsedSchema - key else collapsedSchema + key
    }
    BackHandler(enabled = s.screen == Screen.Browse) { vm.backToQuery() }
    BackHandler(enabled = !wide && drawer.isOpen) { scope.launch { drawer.close() } }
    val content: @Composable () -> Unit = { WorkbenchMain(vm, if (wide) null else {{ scope.launch { drawer.open() }; Unit }}) }
    if (wide) Row {
        SourceList(vm, schemaFilter, { schemaFilter = it }, collapsedSchema, toggleCollapsed, Modifier.width(250.dp))
        Box(Modifier.weight(1f)) { content() }
    } else ModalNavigationDrawer(drawerState = drawer, drawerContent = {
        ModalDrawerSheet(drawerContainerColor = Sidebar, modifier = Modifier.width(286.dp)) {
            if (drawer.isOpen || drawer.isAnimationRunning) {
                SourceList(vm, schemaFilter, { schemaFilter = it }, collapsedSchema, toggleCollapsed, onNavigate = { scope.launch { drawer.close() } })
            }
        }
    }, content = content)
}

@Composable private fun SourceList(
    vm: DbmViewModel,
    filter: String,
    onFilterChange: (String) -> Unit,
    collapsed: Set<String>,
    onToggleCollapsed: (String) -> Unit,
    modifier: Modifier = Modifier,
    onNavigate: () -> Unit = {},
) {
    var databaseMenu by remember { mutableStateOf(false) }; val s = vm.state
    val activeId = s.active?.id
    val orderedProfiles = remember(s.profiles, activeId) { s.profiles.sortedBy { it.id != activeId } }
    var debouncedFilter by remember(activeId, s.database) { mutableStateOf(filter) }
    LaunchedEffect(filter, activeId, s.database) {
        if (filter.isEmpty()) {
            debouncedFilter = ""
        } else {
            delay(100)
            debouncedFilter = filter
        }
    }
    val visibleSchema = remember(s.tree, debouncedFilter, collapsed) { flattenSchema(s.tree, debouncedFilter, collapsed) }
    Column(modifier.fillMaxHeight().background(Sidebar).border(0.5.dp, Border)) {
        Row(Modifier.height(48.dp).fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) { DbIcon(Icon.Database, Accent); Spacer(Modifier.width(8.dp)); Text("Anybase", color = TextStrong, fontWeight = FontWeight.SemiBold) }
        LazyColumn(Modifier.weight(1f).testTag("schema")) {
            item(key = "header-connections") {
                Text("Connections", color = Muted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
            }
            orderedProfiles.forEach { p ->
                item(key = "profile-${p.id}") {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp).clip(Shape6).background(if(activeId == p.id) Color.White.copy(alpha = .06f) else Color.Transparent).clickable(enabled = !s.busy) { if(activeId != p.id) vm.select(p); onNavigate() }.padding(10.dp).testTag("source-profile-${p.id}"), verticalAlignment = Alignment.CenterVertically) { Dot(profileColor(p.color), false); Spacer(Modifier.width(9.dp)); Column(Modifier.weight(1f)) { Text(p.name, color = Text, fontWeight = FontWeight.Medium, maxLines = 1); Text("${engineTitle(p.engine)}  ${p.host}:${p.port}", color = Faint, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) } }
                }
                if (activeId == p.id) {
                    item(key = "active-controls") {
                        Column {
                            Text("Database", color = Muted, fontSize = 11.sp, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
                            Box(Modifier.padding(horizontal = 10.dp)) {
                                SecondaryButton(s.database, modifier = Modifier.fillMaxWidth().testTag("database-picker"), enabled = !s.busy, trailingIcon = Icon.ChevronDown) { databaseMenu = true }
                                DropdownMenu(databaseMenu, { databaseMenu = false }) { s.databases.filter { it.isConnectable }.forEach { db -> DropdownMenuItem(text = { Text(db.name) }, onClick = { databaseMenu = false; vm.selectDatabase(db.name) }) } }
                            }
                            GField("Filter schema", filter, Modifier.padding(8.dp), tag = "tree-filter", changed = onFilterChange)
                            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) { Text("Schema", color = Muted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f)); SmallButton("Refresh", icon = Icon.Refresh, enabled = !s.busy, action = vm::refreshSchema) }
                        }
                    }
                    items(visibleSchema, key = { "schema-${it.key}" }) { entry ->
                        val node = entry.node
                        Row(Modifier.padding(start = (entry.depth * 14).dp)) {
                            SourceRow(node.name, if(node.table != null) Icon.Table else if(entry.expanded) Icon.ChevronDown else Icon.ChevronRight, s.table == (node.schema to node.table) && s.screen == Screen.Browse, profileColor(s.active?.color), enabled = !s.busy) {
                                if(node.table != null) { vm.browse(node.schema ?: "", node.table); onNavigate() }
                                else { onToggleCollapsed(entry.key) }
                            }
                        }
                    }
                }
            }
        }
        SecondaryButton("New connection", Icon.Plus, Modifier.fillMaxWidth().padding(10.dp), !s.busy, action = vm::add)
    }
}

@Composable private fun WorkbenchMain(vm: DbmViewModel, openDrawer: (() -> Unit)?) {
    val s = vm.state; val color = profileColor(s.active?.color)
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(44.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) { if(openDrawer != null) { IconButton(openDrawer, Modifier.testTag("source-toggle").semantics { contentDescription = "Show source list" }) { DbIcon(Icon.Sidebar, Secondary) }; Spacer(Modifier.width(4.dp)) }; Dot(color, false); Spacer(Modifier.width(8.dp)); Column(Modifier.weight(1f)) { Text(s.active?.name ?: "Connection", color = TextStrong, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis); Text(s.database, color = Muted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }; IconButton(vm::disconnect, enabled = !s.busy, modifier = Modifier.semantics { contentDescription = "Disconnect" }) { DbIcon(Icon.Close, Secondary) } }
        Row(Modifier.fillMaxWidth().height(38.dp).background(Chrome).horizontalScroll(rememberScrollState())) {
            Tab("${if(s.active?.engine == "redis") "Redis" else "SQL"} query", Icon.Query, s.screen != Screen.Browse, color, vm::backToQuery)
            s.table?.let { table -> Tab(table.second, Icon.Table, s.screen == Screen.Browse, color, vm::showTable) }
        }
        when (s.screen) { Screen.Browse -> TablePane(vm); else -> QueryPane(vm) }
    }
}

@Composable private fun QueryEditorSection(vm: DbmViewModel, engine: String?, busy: Boolean, canRefresh: Boolean) {
    val canRun by remember(vm) { derivedStateOf { vm.sql.isNotBlank() } }
    Row(Modifier.fillMaxWidth().height(42.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(if(engine == "redis") "Command" else "SQL editor", color = Secondary, fontSize = 12.sp, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        SecondaryButton("Refresh", Icon.Refresh, Modifier.testTag("refresh-query"), !busy && canRefresh, action = vm::refreshQuery)
        Spacer(Modifier.width(6.dp))
        PrimaryButton("Run", Icon.Play, Modifier.testTag("run"), !busy && canRun, vm::query)
    }
    QueryEditorInput(vm)
}

@Composable private fun QueryEditorInput(vm: DbmViewModel) {
    GEditor(vm.sql, vm::updateSql, Modifier.fillMaxWidth().height(150.dp).testTag("editor"))
}

@Composable private fun QueryPane(vm: DbmViewModel) { val s = vm.state
    Column(Modifier.fillMaxSize()) {
        QueryEditorSection(vm, s.active?.engine, s.busy, s.lastExecuted != null)
        Divider(); DataGrid(s.queryGrid, resetKey = s.lastExecuted, modifier = Modifier.weight(1f))
        StatusFooter(if(s.queryGrid.columns.isEmpty()) "Ready" else "${s.queryGrid.rows.size} rows", s.queryStatus, highlight = s.queryTruncated)
    }
}

@Composable private fun TablePane(vm: DbmViewModel) { val s = vm.state
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(44.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) { DbIcon(Icon.Table, profileColor(s.active?.color)); Spacer(Modifier.width(7.dp)); Text(s.table?.let { "${it.first}.${it.second}" } ?: "Table", color = TextStrong, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f)); SecondaryButton("Refresh", Icon.Refresh, modifier = Modifier.testTag("refresh-table"), enabled = !s.busy) { s.table?.let { vm.browse(it.first, it.second, s.offset) } } }
        DataGrid(s.tableGrid, resetKey = s.table?.let { "${it.first}.${it.second}:${s.offset}" }, modifier = Modifier.weight(1f))
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) { Text(if(s.tableGrid.rows.isEmpty()) "0 rows" else "Rows ${s.offset + 1}–${s.offset + s.tableGrid.rows.size}", color = Muted, fontSize = 11.sp, modifier = Modifier.weight(1f)); SmallButton("Previous", enabled = s.offset > 0 && !s.busy) { s.table?.let { vm.browse(it.first, it.second, (s.offset - TABLE_PAGE_SIZE).coerceAtLeast(0)) } }; Spacer(Modifier.width(5.dp)); SmallButton("Next", enabled = s.hasMore && !s.busy, modifier = Modifier.testTag("next")) { s.table?.let { vm.browse(it.first, it.second, s.offset + TABLE_PAGE_SIZE) } } }
    }
}

@Composable private fun DataGrid(grid: GridData, resetKey: String?, modifier: Modifier = Modifier) {
    if(grid.columns.isEmpty()) { Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { Text("No results", color = Faint, fontSize = 12.sp) }; return }
    val listState = rememberLazyListState()
    val horizontalScroll = rememberScrollState()
    LaunchedEffect(resetKey, grid) { listState.scrollToItem(0) }
    LaunchedEffect(resetKey, grid.columns) { horizontalScroll.scrollTo(0) }
    val rowWidth = 160.dp * grid.columns.size
    val rowModifier = remember(rowWidth) { Modifier.width(rowWidth).drawBehind { drawLine(GridRowBorder, Offset(0f, size.height), Offset(size.width, size.height), .5.dp.toPx()) } }
    Column(modifier.horizontalScroll(horizontalScroll).testTag("results")) {
        Row(Modifier.width(rowWidth).background(GridHeader).drawBehind { drawLine(Border, Offset(0f, size.height), Offset(size.width, size.height), .5.dp.toPx()) }.testTag("results-header")) {
            grid.columns.forEach { Cell(it, true) }
        }
        LazyColumn(Modifier.width(rowWidth).weight(1f).testTag("results-rows"), state = listState) {
            itemsIndexed(grid.rows, key = { index, _ -> index }) { _, row ->
                Row(rowModifier) {
                    grid.columns.indices.forEach { index -> Cell(row.getOrElse(index) { "" }, false) }
                }
            }
        }
    }
}
@Composable private fun Cell(value: String, header: Boolean) { BasicText(value, style = if(header) HeaderCellStyle else BodyCellStyle, modifier = if(header) HeaderCellModifier else BodyCellModifier, maxLines = 1, overflow = TextOverflow.Ellipsis) }

@Composable private fun GField(label: String, value: String, modifier: Modifier = Modifier, password: Boolean = false, tag: String? = null, keyboardType: KeyboardType = KeyboardType.Text, fieldModifier: Modifier = Modifier, onGo: (() -> Unit)? = null, changed: (String) -> Unit) {
    val fieldColors = TextFieldDefaults.colors(focusedContainerColor = Control, unfocusedContainerColor = Control, focusedIndicatorColor = Accent, unfocusedIndicatorColor = BorderStrong, cursorColor = Accent)
    val resolvedColors = remember(fieldColors) { fieldColors }
    val keyboardOptions = remember(password, keyboardType, onGo != null) { KeyboardOptions(autoCorrectEnabled = false, keyboardType = if(password) KeyboardType.Password else keyboardType, imeAction = if(onGo != null) ImeAction.Go else ImeAction.Default) }
    Column(modifier) { Label(label); TextField(value, changed, singleLine = true, keyboardOptions = keyboardOptions, keyboardActions = KeyboardActions(onGo = { onGo?.invoke() }), visualTransformation = if(password) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None, textStyle = if(label == "Port" || label == "Custom") FieldMonoStyle else FieldUiStyle, colors = resolvedColors, shape = Shape6, modifier = fieldModifier.fillMaxWidth().height(48.dp).then(if(tag != null) Modifier.testTag(tag) else Modifier)) }
}
@Composable private fun GEditor(value: String, changed: (String) -> Unit, modifier: Modifier) {
    val editorColors = TextFieldDefaults.colors(focusedContainerColor = Bg, unfocusedContainerColor = Bg, focusedIndicatorColor = Accent, unfocusedIndicatorColor = Border, cursorColor = Accent)
    val resolvedColors = remember(editorColors) { editorColors }
    val keyboardOptions = remember { KeyboardOptions(autoCorrectEnabled = false) }
    TextField(value, changed, keyboardOptions = keyboardOptions, textStyle = EditorStyle, colors = resolvedColors, shape = Shape0, modifier = modifier)
}
@Composable private fun Label(value: String) { Text(value, color = Muted, fontSize = 11.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(bottom = 5.dp)) }
@Composable private fun Feedback(value: String, color: Color) { Text(value, Modifier.fillMaxWidth().background(color.copy(alpha = .1f), Shape7).border(1.dp, color.copy(alpha = .45f), Shape7).padding(10.dp), color = color, fontSize = 12.sp) }
@Composable private fun Dot(color: Color, large: Boolean) { Canvas(Modifier.size(if(large) 20.dp else 9.dp)) { drawCircle(color) } }
@Composable private fun Divider() { HorizontalDivider(thickness = .5.dp, color = Border) }

@Composable private fun Segment(text: String, selected: Boolean, modifier: Modifier, action: () -> Unit) { Box(modifier.height(34.dp).clip(Shape5).background(if(selected) ControlActive else Color.Transparent).clickable(onClick = action), contentAlignment = Alignment.Center) { Text(text, color = if(selected) TextStrong else Muted, fontSize = 12.sp, fontWeight = if(selected) FontWeight.Medium else FontWeight.Normal) } }
@Composable private fun Tab(text: String, icon: Icon, selected: Boolean, color: Color, action: () -> Unit) { Box(Modifier.widthIn(min = 132.dp).fillMaxHeight().testTag("tab-$text").clickable(onClick = action).background(if(selected) Bg else Chrome)) { Row(Modifier.fillMaxHeight().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) { DbIcon(icon, if(selected) color else Faint); Spacer(Modifier.width(7.dp)); Text(text, color = if(selected) TextStrong else Muted, fontSize = 12.sp, maxLines = 1) }; if(selected) Box(Modifier.matchParentSize().padding(bottom = 36.dp).background(color)) } }
@Composable private fun SourceRow(text: String, icon: Icon, selected: Boolean, color: Color, enabled: Boolean = true, action: () -> Unit) { Row(Modifier.fillMaxWidth().heightIn(min = 38.dp).padding(horizontal = 7.dp).clip(Shape6).background(if(selected) color.copy(alpha = .18f) else Color.Transparent).clickable(enabled, onClick = action).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) { DbIcon(icon, if(selected) color else Faint); Spacer(Modifier.width(8.dp)); Text(text, color = if(selected) TextStrong else Secondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) } }
@Composable private fun StatusFooter(left: String, right: String?, highlight: Boolean = false) { Row(Modifier.fillMaxWidth().height(28.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) { Text(left, color = Faint, fontSize = 11.sp); Spacer(Modifier.weight(1f)); right?.let { Text(it, color = if(highlight) Warning else Muted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) } } }

@Composable private fun PrimaryButton(text: String, icon: Icon? = null, modifier: Modifier = Modifier, enabled: Boolean = true, action: () -> Unit) { Button(action, modifier.heightIn(min = 40.dp), enabled, shape = Shape6, colors = ButtonDefaults.buttonColors(AccentStrong, Color.White, Control, Faint), contentPadding = PrimaryButtonPadding) { if(icon != null) { DbIcon(icon, Color.White); Spacer(Modifier.width(6.dp)) }; Text(text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold) } }
@Composable private fun SecondaryButton(text: String, icon: Icon? = null, modifier: Modifier = Modifier, enabled: Boolean = true, trailingIcon: Icon? = null, action: () -> Unit) { Button(action, modifier.heightIn(min = 40.dp), enabled, shape = Shape6, colors = ButtonDefaults.buttonColors(Control, Text, Control, Faint), border = SecondaryBorder, contentPadding = SecondaryButtonPadding) { if(icon != null) { DbIcon(icon, if(enabled) Secondary else Faint); Spacer(Modifier.width(6.dp)) }; Text(text, fontSize = 12.sp); if(trailingIcon != null) { Spacer(Modifier.width(6.dp)); DbIcon(trailingIcon, if(enabled) Secondary else Faint) } } }
@Composable private fun SmallButton(text: String, danger: Boolean = false, enabled: Boolean = true, modifier: Modifier = Modifier, icon: Icon? = null, action: () -> Unit) { TextButton(action, modifier.heightIn(min = 40.dp), enabled, shape = Shape5, contentPadding = SmallButtonPadding, colors = ButtonDefaults.textButtonColors(contentColor = if(danger) Danger else Secondary, disabledContentColor = Faint)) { if(icon != null) { DbIcon(icon, if(enabled) Secondary else Faint); Spacer(Modifier.width(6.dp)) }; Text(text, fontSize = 12.sp) } }

private enum class Icon { Database, Table, Folder, Query, Refresh, Play, Plus, Link, Close, Sidebar, ChevronDown, ChevronRight }
private val IconStroke = Stroke(1.5f, cap = StrokeCap.Round)
private val FolderPath = Path().apply { moveTo(2f, 5f); lineTo(6f, 5f); lineTo(8f, 3f); lineTo(14f, 3f); lineTo(14f, 13f); lineTo(2f, 13f); close() }
private val PlayPath = Path().apply { moveTo(5f, 3f); lineTo(13f, 8f); lineTo(5f, 13f); close() }
@Composable private fun DbIcon(icon: Icon, color: Color) { Canvas(Modifier.size(16.dp)) { withTransform({ scale(size.width / 16f, size.height / 16f, Offset.Zero) }) { val w = 1.5f; when(icon) {
    Icon.Database -> { drawOval(color, topLeft = Offset(2f,2f), size = androidx.compose.ui.geometry.Size(12f,5f), style=IconStroke); drawLine(color,Offset(2f,4f),Offset(2f,12f),w); drawLine(color,Offset(14f,4f),Offset(14f,12f),w); drawArc(color,0f,180f,false,topLeft=Offset(2f,9f),size=androidx.compose.ui.geometry.Size(12f,5f),style=IconStroke) }
    Icon.Table -> { drawRect(color,Offset(2f,2f),androidx.compose.ui.geometry.Size(12f,12f),style=IconStroke); drawLine(color,Offset(2f,6f),Offset(14f,6f),w); drawLine(color,Offset(7f,2f),Offset(7f,14f),w) }
    Icon.Folder -> { drawPath(FolderPath,color,style=IconStroke) }
    Icon.Query -> { drawLine(color,Offset(3f,3f),Offset(13f,3f),w); drawLine(color,Offset(3f,7f),Offset(11f,7f),w); drawLine(color,Offset(3f,11f),Offset(9f,11f),w) }
    Icon.Refresh -> { drawArc(color,-50f,260f,false,topLeft=Offset(3f,3f),size=androidx.compose.ui.geometry.Size(10f,10f),style=IconStroke); drawLine(color,Offset(12f,2f),Offset(13f,6f),w) }
    Icon.Play -> { drawPath(PlayPath,color,style=IconStroke) }
    Icon.Plus -> { drawLine(color,Offset(8f,3f),Offset(8f,13f),w); drawLine(color,Offset(3f,8f),Offset(13f,8f),w) }
    Icon.Link -> { drawRoundRect(color,Offset(1.5f,5.5f),androidx.compose.ui.geometry.Size(7f,5f),androidx.compose.ui.geometry.CornerRadius(2.5f),style=IconStroke); drawRoundRect(color,Offset(7.5f,5.5f),androidx.compose.ui.geometry.Size(7f,5f),androidx.compose.ui.geometry.CornerRadius(2.5f),style=IconStroke) }
    Icon.Close -> { drawLine(color,Offset(4f,4f),Offset(12f,12f),w); drawLine(color,Offset(12f,4f),Offset(4f,12f),w) }
    Icon.Sidebar -> { drawRect(color,Offset(2f,2f),androidx.compose.ui.geometry.Size(12f,12f),style=IconStroke); drawLine(color,Offset(6f,2f),Offset(6f,14f),w) }
    Icon.ChevronDown -> { drawLine(color,Offset(4f,6f),Offset(8f,10f),w); drawLine(color,Offset(8f,10f),Offset(12f,6f),w) }
    Icon.ChevronRight -> { drawLine(color,Offset(6f,4f),Offset(10f,8f),w); drawLine(color,Offset(10f,8f),Offset(6f,12f),w) }
} } } }
