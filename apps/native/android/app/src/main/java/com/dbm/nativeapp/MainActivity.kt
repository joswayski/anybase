package com.dbm.nativeapp

import android.content.ClipData
import android.content.Intent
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextDecoration
import androidx.core.content.FileProvider
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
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
// Staged-change states (docs/design-system.md): edits are amber, deletes red, new rows green.
private val Modified = Color(0xfff0b14c); private val ModifiedSoft = Color(0x1ff0b14c); private val ModifiedRowSoft = Color(0x0df0b14c)
private val DangerSoft = Color(0x17ff6b61); private val SuccessSoft = Color(0x145ad394); private val AccentSoft = Color(0x244c9aff)
private val DialogBg = Color(0xff262629)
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
    Font(R.font.paper_mono_regular, FontWeight.Normal),
    Font(R.font.paper_mono_bold, FontWeight.Bold),
)
private val MonoFont = UiFont
private val FieldUiStyle = TextStyle(Text, 13.sp, fontFamily = UiFont)
private val FieldMonoStyle = TextStyle(Text, 13.sp, fontFamily = MonoFont)
private val EditorStyle = TextStyle(Text, 12.sp, fontFamily = MonoFont)
private val HeaderCellStyle = TextStyle(Text, 11.sp, fontFamily = MonoFont)
private val BodyCellStyle = TextStyle(Text, 12.sp, fontFamily = MonoFont)
private val HeaderCellModifier = Modifier.width(160.dp).height(34.dp).padding(horizontal = 8.dp, vertical = 7.dp)
private val HeaderCellModifierBase = Modifier.width(160.dp).height(34.dp)
private val DeletedCellStyle = BodyCellStyle.copy(color = Danger, textDecoration = TextDecoration.LineThrough)
private val DefaultCellStyle = BodyCellStyle.copy(color = Faint)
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
    val context = LocalContext.current
    LaunchedEffect(vm.state.share) {
        val file = vm.state.share ?: return@LaunchedEffect
        vm.shareShown()
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.exports", file)
        val send = Intent(Intent.ACTION_SEND).setType("text/csv").putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        send.clipData = ClipData.newRawUri(file.name, uri)
        context.startActivity(Intent.createChooser(send, file.name))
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
                    Column(Modifier.weight(1f)) { Row(verticalAlignment = Alignment.CenterVertically) { Text(p.name, color = Text, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false)); if (p.readOnly) { Spacer(Modifier.width(7.dp)); Badge("Read-only") } }; Text("${engineTitle(p.engine)}  ${p.host}:${p.port}", color = Faint, fontSize = 11.sp, maxLines = 1) }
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
        item { Label("TLS"); Row(Modifier.fillMaxWidth().background(Control, Shape7).padding(2.dp).testTag("tls-mode")) { listOf("required" to "Required", "preferred" to "Preferred", "disabled" to "Disabled").forEach { (mode, title) -> Segment(title, d.tlsMode == mode, Modifier.weight(1f).testTag("tls-$mode")) { vm.editDraft { it.copy(tlsMode = mode) } } } } }
        item {
            Row(Modifier.fillMaxWidth().clip(Shape6).clickable { vm.editDraft { it.copy(readOnly = !it.readOnly) } }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) { Text("Read-only", color = Text, fontSize = 13.sp); Text("Blocks edits and writes", color = Faint, fontSize = 11.sp) }
                Switch(d.readOnly, { on -> vm.editDraft { it.copy(readOnly = on) } }, Modifier.testTag("read-only"), colors = SwitchDefaults.colors(checkedTrackColor = AccentStrong, uncheckedTrackColor = Control, uncheckedBorderColor = BorderStrong, uncheckedThumbColor = Muted))
            }
        }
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
                    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp).clip(Shape6).background(if(activeId == p.id) Color.White.copy(alpha = .06f) else Color.Transparent).clickable(enabled = !s.busy) { if(activeId != p.id) vm.select(p); onNavigate() }.padding(10.dp).testTag("source-profile-${p.id}"), verticalAlignment = Alignment.CenterVertically) { Dot(profileColor(p.color), false); Spacer(Modifier.width(9.dp)); Column(Modifier.weight(1f)) { Row(verticalAlignment = Alignment.CenterVertically) { Text(p.name, color = Text, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false)); if (p.readOnly) { Spacer(Modifier.width(7.dp)); Badge("Read-only") } }; Text("${engineTitle(p.engine)}  ${p.host}:${p.port}", color = Faint, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) } }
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
                            SourceRow(node.name, if(node.table != null) Icon.Table else if(entry.expanded) Icon.ChevronDown else Icon.ChevronRight, s.tableView?.let { it.schema == node.schema && it.table == node.table } == true && s.screen == Screen.Browse, profileColor(s.active?.color), enabled = !s.busy) {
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
        Row(Modifier.fillMaxWidth().height(44.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) { if(openDrawer != null) { IconButton(openDrawer, Modifier.testTag("source-toggle").semantics { contentDescription = "Show source list" }) { DbIcon(Icon.Sidebar, Secondary) }; Spacer(Modifier.width(4.dp)) }; Dot(color, false); Spacer(Modifier.width(8.dp)); Column(Modifier.weight(1f)) { Row(verticalAlignment = Alignment.CenterVertically) { Text(s.active?.name ?: "Connection", color = TextStrong, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false)); if (s.active?.readOnly == true) { Spacer(Modifier.width(7.dp)); Badge("Read-only") } }; Text(s.database, color = Muted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }; IconButton(vm::disconnect, enabled = !s.busy, modifier = Modifier.semantics { contentDescription = "Disconnect" }) { DbIcon(Icon.Close, Secondary) } }
        Row(Modifier.fillMaxWidth().height(38.dp).background(Chrome).horizontalScroll(rememberScrollState())) {
            Tab("${if(s.active?.engine == "redis") "Redis" else "SQL"} query", Icon.Query, s.screen != Screen.Browse, color, vm::backToQuery)
            s.tableView?.let { view -> Tab(view.table, Icon.Table, s.screen == Screen.Browse, color, vm::showTable) }
        }
        when (s.screen) { Screen.Browse -> TablePane(vm); else -> QueryPane(vm) }
    }
}

@Composable private fun QueryEditorSection(vm: DbmViewModel, engine: String?, busy: Boolean, canRefresh: Boolean) {
    val canRun by remember(vm) { derivedStateOf { vm.sql.isNotBlank() } }
    Row(Modifier.fillMaxWidth().height(42.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(if(engine == "redis") "Command" else "SQL editor", color = Secondary, fontSize = 12.sp, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        SmallButton("History", icon = Icon.History, enabled = !busy, modifier = Modifier.testTag("history"), action = vm::openHistory)
        Spacer(Modifier.width(2.dp))
        SecondaryButton("Refresh", Icon.Refresh, Modifier.testTag("refresh-query"), !busy && canRefresh, action = vm::refreshQuery)
        Spacer(Modifier.width(6.dp))
        PrimaryButton("Run", Icon.Play, Modifier.testTag("run"), !busy && canRun, vm::query)
    }
    QueryEditorInput(vm)
}

@Composable private fun QueryEditorInput(vm: DbmViewModel) {
    GEditor(vm.editor, vm::updateEditor, Modifier.fillMaxWidth().height(150.dp).testTag("editor"))
}

@Composable private fun QueryPane(vm: DbmViewModel) { val s = vm.state
    Column(Modifier.fillMaxSize()) {
        QueryEditorSection(vm, s.active?.engine, s.busy, s.lastExecuted != null)
        Divider(); DataGrid(s.queryGrid, resetKey = s.lastExecuted, modifier = Modifier.weight(1f))
        StatusFooter(if(s.queryGrid.columns.isEmpty()) "Ready" else plural(s.queryGrid.rows.size.toLong(), "row"), s.queryStatus, highlight = s.queryTruncated)
    }
    // As on desktop, statements that may change or remove many rows ask first.
    s.confirmSql?.let { sql ->
        AlertDialog(onDismissRequest = vm::cancelRun, containerColor = DialogBg, title = { Text("Run this query?") },
            text = { Column(verticalArrangement = Arrangement.spacedBy(10.dp)) { Text("This query may change or remove many rows.", color = Secondary); Text(sql.take(400), color = Muted, style = EditorStyle, maxLines = 8, overflow = TextOverflow.Ellipsis) } },
            confirmButton = { SmallButton("Run anyway", danger = true, modifier = Modifier.testTag("run-anyway"), action = vm::confirmRun) },
            dismissButton = { SmallButton("Cancel", action = vm::cancelRun) })
    }
    s.history?.let { HistorySheet(vm, it, s.active?.engine == "redis") }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun HistorySheet(vm: DbmViewModel, entries: List<HistoryEntry>, redis: Boolean) {
    ModalBottomSheet(onDismissRequest = vm::closeHistory, containerColor = Sidebar, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Text("History", color = TextStrong, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
        if (entries.isEmpty()) Text(if (redis) "Run a command to start history." else "Run a query to start history.", color = Muted, modifier = Modifier.padding(16.dp))
        LazyColumn(Modifier.fillMaxWidth().testTag("history-list"), contentPadding = PaddingValues(bottom = 24.dp)) {
            items(entries, key = { it.id }) { entry ->
                Column(Modifier.fillMaxWidth().clickable { vm.useHistory(entry.sql) }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                    Text(entry.sql, style = EditorStyle, maxLines = 3, overflow = TextOverflow.Ellipsis)
                    Spacer(Modifier.height(4.dp))
                    Text(listOfNotNull(historyTime(entry.executedAt), "${entry.durationMs} ms", if (entry.success) null else "Failed").joinToString(" · "), color = if (entry.success) Faint else Danger, fontSize = 11.sp)
                }
                Divider()
            }
        }
    }
}
private val HistoryTimeFormat = java.time.format.DateTimeFormatter.ofLocalizedDateTime(java.time.format.FormatStyle.SHORT)
private fun historyTime(value: String): String? = runCatching {
    java.time.Instant.parse(value).atZone(java.time.ZoneId.systemDefault()).format(HistoryTimeFormat)
}.getOrNull()

@Composable private fun TablePane(vm: DbmViewModel) {
    val s = vm.state
    val view = s.tableView ?: return
    val page = view.page
    val readOnly = s.active?.readOnly != false
    val editable = !readOnly && page != null && page.metadata.primaryKey.isNotEmpty()
    val color = profileColor(s.active?.color)
    var filtersOpen by remember(view.schema, view.table) { mutableStateOf(false) }
    var editing by remember(view.schema, view.table) { mutableStateOf<Pair<Int, Int>?>(null) }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(44.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            DbIcon(Icon.Table, color); Spacer(Modifier.width(7.dp))
            Column(Modifier.weight(1f)) {
                Text("${view.schema}.${view.table}", color = TextStrong, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                page?.let { Text("${it.totalRows?.let { total -> (if (it.totalIsEstimate) "~" else "") + plural(total, "row") } ?: "—"} · ${plural(it.columns.size.toLong(), "column")}", color = Faint, fontSize = 11.sp, maxLines = 1) }
            }
            SecondaryButton("Refresh", Icon.Refresh, modifier = Modifier.testTag("refresh-table"), enabled = !s.busy, action = vm::refreshTable)
        }
        Row(Modifier.fillMaxWidth().background(Chrome).horizontalScroll(rememberScrollState()).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            val filterCount = view.applied.size
            SmallButton(if (filterCount > 0) "Filters ($filterCount)" else "Filters", icon = Icon.Filter, enabled = page != null, modifier = Modifier.testTag("filters")) { filtersOpen = !filtersOpen }
            SmallButton("Export CSV", icon = Icon.Download, enabled = page != null && !s.busy, modifier = Modifier.testTag("export"), action = vm::exportCsv)
            // Redis keys and members are added with commands, as on desktop.
            if (editable && s.active?.engine != "redis") SmallButton("Add row", icon = Icon.Plus, enabled = !s.busy, modifier = Modifier.testTag("add-row"), action = vm::addRow)
        }
        Divider()
        if (filtersOpen && page != null) FilterPanel(vm, view, page, s.busy) { filtersOpen = false }
        view.message?.let { Box(Modifier.padding(8.dp).clickable(onClick = vm::dismissTableMessage)) { Feedback(it, if (view.messageIsError) Danger else Success) } }
        if (view.selected.isNotEmpty()) {
            val allDeleted = view.selected.all { view.staged(it)?.deleted == true }
            Row(Modifier.fillMaxWidth().background(AccentSoft).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("${view.selected.size} selected", color = TextStrong, fontSize = 12.sp, modifier = Modifier.padding(start = 4.dp).weight(1f))
                SmallButton("Copy CSV", icon = Icon.Copy, enabled = !s.busy, modifier = Modifier.testTag("copy-selected"), action = vm::copySelected)
                if (editable) SmallButton(if (allDeleted) "Undo delete" else "Delete", danger = !allDeleted, enabled = !s.busy, modifier = Modifier.testTag("delete-selected"), action = vm::deleteSelected)
                SmallButton("Clear", enabled = !s.busy, action = vm::clearSelection)
            }
        }
        if (page == null) Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) { Text(if (s.busy) "Loading rows…" else "No rows", color = Faint, fontSize = 12.sp) }
        else TableGrid(view, page, readOnly, !s.busy, Modifier.weight(1f),
            onCell = { row, column ->
                when {
                    view.canEdit(row, column, readOnly) -> {
                        val text = editableText(view.values(row).getOrElse(column) { kotlinx.serialization.json.JsonNull })
                        if (text.length > 64 * 1024) vm.tableMessage("This value is too large to edit here; update it with a query.") else editing = row to column
                    }
                    view.selected.isNotEmpty() -> vm.toggleSelected(row)
                }
            },
            onRow = vm::toggleSelected, onHeader = vm::sortTable)
        if (view.dirty) {
            val deleted = view.pending.values.count { it.deleted }
            val edited = view.pending.size - deleted
            Row(Modifier.fillMaxWidth().background(Chrome).drawBehind { drawLine(Border, Offset(0f, 0f), Offset(size.width, 0f), .5.dp.toPx()) }.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Dot(Modified, false); Spacer(Modifier.width(8.dp))
                Column(Modifier.weight(1f)) {
                    Text(plural(view.changeCount.toLong(), "pending change"), color = TextStrong, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.testTag("pending-count"))
                    Text(listOfNotNull(edited.takeIf { it > 0 }?.let { "$it edited" }, deleted.takeIf { it > 0 }?.let { "$it deleted" }, view.added.size.takeIf { it > 0 }?.let { "$it added" }).joinToString(" · "), color = Muted, fontSize = 11.sp)
                }
                SmallButton("Discard", enabled = !s.busy, modifier = Modifier.testTag("discard-changes"), action = vm::discardChanges)
                Spacer(Modifier.width(4.dp))
                PrimaryButton("Review", modifier = Modifier.testTag("review"), enabled = !s.busy && !readOnly, action = vm::openReview)
            }
        }
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp).background(Chrome).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            val rows = page?.rows?.size ?: 0
            val total = page?.totalRows?.let { " of ${formatCount(it)}" } ?: ""
            Text(when { page == null -> ""; rows == 0 -> "No rows$total"; else -> "Rows ${formatCount(page.offset + 1L)}–${formatCount(page.offset.toLong() + rows)}$total" }, color = Muted, fontSize = 11.sp, modifier = Modifier.weight(1f).testTag("row-range"))
            SmallButton("Previous", enabled = (page?.offset ?: 0) > 0 && !s.busy && !view.dirty) { vm.pageTable(-1) }
            Spacer(Modifier.width(5.dp))
            SmallButton("Next", enabled = page?.hasMore == true && !s.busy && !view.dirty, modifier = Modifier.testTag("next")) { vm.pageTable(1) }
        }
    }
    editing?.let { (row, column) ->
        if (page != null) CellEditor(page, view, row, column, onDismiss = { editing = null }) { text -> editing = null; vm.stageCell(row, column, text) }
    }
    s.review?.let { ReviewSheet(vm, view, it, s.busy) }
}

/** The table's filters, sort and page size, applied together as macOS's filter bar does. */
@Composable private fun FilterPanel(vm: DbmViewModel, view: TableView, page: TablePage, busy: Boolean, onClose: () -> Unit) {
    var drafts by remember(view.filters) { mutableStateOf(view.filters.ifEmpty { page.columns.take(1).map { FilterDraft(it) } }) }
    var order by remember(view.order, page) { mutableStateOf(view.effectiveOrder) }
    var limit by remember(view.limit) { mutableStateOf(view.limit.toString()) }
    val columnOptions = page.columns.map { it to if (it in page.metadata.primaryKey) "$it (primary key)" else it }
    Column(Modifier.fillMaxWidth().background(Chrome).padding(10.dp).testTag("filter-panel"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        drafts.forEachIndexed { index, filter ->
            val update = { change: (FilterDraft) -> FilterDraft -> drafts = drafts.toMutableList().also { it[index] = change(it[index]) } }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Picker(columnOptions.map { it.first to it.first }, filter.column, Modifier.weight(1f)) { c -> update { it.copy(column = c) } }
                Picker(FilterOperators, filter.operator, Modifier.weight(1f)) { op -> update { it.copy(operator = op) } }
                IconButton({ drafts = drafts.filterIndexed { i, _ -> i != index } }, Modifier.semantics { contentDescription = "Remove filter" }) { DbIcon(Icon.Close, Secondary) }
            }
            if (filterNeedsValue(filter.operator)) GField(if (filter.operator == "in" || filter.operator == "notIn") "Values, separated by commas" else "Value", filter.value, tag = "filter-value-$index") { v -> update { it.copy(value = v) } }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            SmallButton("Add filter", icon = Icon.Plus) { drafts = drafts + FilterDraft(page.columns.firstOrNull() ?: "") }
            Spacer(Modifier.weight(1f))
            Text("All filters must match", color = Faint, fontSize = 11.sp)
        }
        Label("Sort by")
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Picker((if (page.metadata.primaryKey.isEmpty()) listOf("" to "Choose a sort column") else emptyList()) + columnOptions, order?.column ?: "", Modifier.weight(1f)) { c ->
                order = if (c.isEmpty()) null else SortOrder(c, if (order?.column == c) order!!.descending else false)
            }
            order?.let { current -> Row(Modifier.weight(1f).background(Control, Shape7).padding(2.dp)) {
                Segment("Ascending", !current.descending, Modifier.weight(1f)) { order = current.copy(descending = false) }
                Segment("Descending", current.descending, Modifier.weight(1f)) { order = current.copy(descending = true) }
            } }
        }
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            GField("Rows per page", limit, Modifier.width(120.dp), keyboardType = KeyboardType.Number) { limit = it.filter(Char::isDigit).take(4) }
            Spacer(Modifier.weight(1f))
            SecondaryButton("Clear", enabled = !busy) { onClose(); vm.clearFilters() }
            PrimaryButton("Apply", modifier = Modifier.testTag("apply-filters"), enabled = !busy) {
                onClose(); vm.applyTableQuery(drafts, order, limit.toIntOrNull() ?: view.limit)
            }
        }
    }
    Divider()
}

/** Edits one cell; the core turns the text into the column's type when it is staged. */
@Composable private fun CellEditor(page: TablePage, view: TableView, row: Int, column: Int, onDismiss: () -> Unit, onDone: (String) -> Unit) {
    val name = page.columns[column]
    val meta = page.metadata.columns.firstOrNull { it.columnName == name }
    var text by remember(row, column) { mutableStateOf(editableText(view.values(row).getOrElse(column) { kotlinx.serialization.json.JsonNull })) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { withFrameNanos {}; runCatching { focus.requestFocus() } }
    AlertDialog(onDismissRequest = onDismiss, containerColor = DialogBg,
        title = { Column { Text(name, style = EditorStyle.copy(fontSize = 15.sp, color = TextStrong)); meta?.let { Text(it.columnType, color = Faint, fontSize = 11.sp) } } },
        text = { Column {
            TextField(text, { text = it }, textStyle = FieldMonoStyle, maxLines = 6, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                colors = TextFieldDefaults.colors(focusedContainerColor = Control, unfocusedContainerColor = Control, focusedIndicatorColor = Accent, unfocusedIndicatorColor = BorderStrong, cursorColor = Accent),
                shape = Shape6, modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("cell-editor"))
            if (meta?.columnNullable != false) Text("Empty sets NULL.", color = Faint, fontSize = 11.sp, modifier = Modifier.padding(top = 6.dp))
        } },
        confirmButton = { SmallButton("Done", modifier = Modifier.testTag("cell-done")) { onDone(text) } },
        dismissButton = { SmallButton("Cancel", action = onDismiss) })
}

/** What Apply will change: each edit's before and after with the changed characters marked (macOS ChangePreview). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun ReviewSheet(vm: DbmViewModel, view: TableView, items: List<ReviewItem>, busy: Boolean) {
    ModalBottomSheet(onDismissRequest = vm::closeReview, containerColor = Sidebar, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.padding(horizontal = 16.dp)) {
            Text("Review changes", color = TextStrong, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text("${plural(items.size.toLong(), "row")} in ${view.schema}.${view.table}", color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 2.dp, bottom = 8.dp))
        }
        LazyColumn(Modifier.weight(1f, fill = false).testTag("review-list")) {
            items(items, key = { "${it.kind}-${it.row}" }) { item ->
                Divider()
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    val (dot, kind, undo) = when (item.kind) {
                        ReviewItem.Kind.Edit -> Triple(Modified, "Edit", "Discard edit")
                        ReviewItem.Kind.Delete -> Triple(Danger, "Delete", "Undo delete")
                        ReviewItem.Kind.Insert -> Triple(Success, "New row", "Remove")
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Dot(dot, false); Spacer(Modifier.width(8.dp))
                        Text(if (item.kind == ReviewItem.Kind.Insert) kind else "$kind · ${item.title}", color = TextStrong, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        SmallButton(undo, enabled = !busy) { vm.discardFromReview(item.row) }
                    }
                    when (item.kind) {
                        ReviewItem.Kind.Delete -> Text("This row will be deleted.", color = Muted, fontSize = 12.sp)
                        ReviewItem.Kind.Insert -> if (item.cells.isEmpty()) Text("Every column takes its default.", color = Muted, fontSize = 12.sp)
                            else item.cells.forEach { cell -> Row { Text(cell.column, color = Secondary, style = EditorStyle, modifier = Modifier.width(110.dp), maxLines = 1, overflow = TextOverflow.Ellipsis); DiffBox(null, "", cell.diff.added, "", SuccessSoft, TextStrong, Color.Transparent, Modifier.weight(1f)) } }
                        ReviewItem.Kind.Edit -> item.cells.forEach { cell ->
                            Text(cell.column, color = Secondary, style = EditorStyle)
                            Row(verticalAlignment = Alignment.Top) {
                                DiffBox("Before", cell.diff.prefix, cell.diff.removed, cell.diff.suffix, Color(0xff1e1e20), Muted, Color(0x38ff6b61), Modifier.weight(1f))
                                Text("→", color = Faint, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 6.dp, vertical = 22.dp))
                                DiffBox("After", cell.diff.prefix, cell.diff.added, cell.diff.suffix, ModifiedSoft, TextStrong, Color(0x52f0b14c), Modifier.weight(1f))
                            }
                        }
                    }
                }
            }
        }
        Divider()
        Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            SecondaryButton("Keep editing", action = vm::closeReview)
            PrimaryButton("Apply ${plural(view.changeCount.toLong(), "change")}", modifier = Modifier.testTag("apply-changes"), enabled = !busy, action = vm::applyChanges)
        }
    }
}

@Composable private fun DiffBox(caption: String?, prefix: String, changed: String, suffix: String, fill: Color, color: Color, mark: Color, modifier: Modifier) {
    Column(modifier) {
        caption?.let { Text(it, color = Faint, fontSize = 11.sp, modifier = Modifier.padding(bottom = 4.dp)) }
        val text = remember(prefix, changed, suffix, mark) { buildAnnotatedString {
            append(prefix.take(600)); withStyle(SpanStyle(background = mark)) { append(changed.take(600)) }; append(suffix.take(600))
        } }
        Text(text, color = color, style = EditorStyle, maxLines = 12, overflow = TextOverflow.Ellipsis, modifier = Modifier.fillMaxWidth().background(fill, Shape6).padding(horizontal = 8.dp, vertical = 6.dp))
    }
}

private val GutterWidth = 44.dp

/**
 * The table grid: tap a cell to edit it, tap the row number to select the row, tap a header to sort.
 * Staged rows use the design system's state colors: amber edits, red deletes, green new rows.
 */
@Composable private fun TableGrid(view: TableView, page: TablePage, readOnly: Boolean, enabled: Boolean, modifier: Modifier,
    onCell: (Int, Int) -> Unit, onRow: (Int) -> Unit, onHeader: (String) -> Unit) {
    val grid = view.grid
    val listState = rememberLazyListState()
    val horizontalScroll = rememberScrollState()
    val resetKey = "${view.schema}.${view.table}:${page.offset}:${view.applied}:${view.order}"
    LaunchedEffect(resetKey) { listState.scrollToItem(0); horizontalScroll.scrollTo(0) }
    val rowWidth = GutterWidth + 160.dp * grid.columns.size
    val order = view.effectiveOrder
    Column(modifier.horizontalScroll(horizontalScroll).testTag("results")) {
        Row(Modifier.width(rowWidth).background(GridHeader).drawBehind { drawLine(Border, Offset(0f, size.height), Offset(size.width, size.height), .5.dp.toPx()) }.testTag("results-header")) {
            Box(Modifier.width(GutterWidth).height(34.dp))
            grid.columns.forEach { name ->
                val arrow = if (order?.column == name) (if (order.descending) " ↓" else " ↑") else ""
                BasicText(name + arrow, style = HeaderCellStyle.copy(color = if (arrow.isEmpty()) Text else TextStrong), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = HeaderCellModifierBase.clickable(enabled = enabled) { onHeader(name) }.padding(horizontal = 8.dp, vertical = 7.dp))
            }
        }
        LazyColumn(Modifier.width(rowWidth).weight(1f).testTag("results-rows"), state = listState) {
            items(view.rowCount, key = { it }) { row ->
                val staged = view.staged(row)
                val selected = row in view.selected
                val (wash, edge) = when {
                    staged?.deleted == true -> DangerSoft to Danger
                    staged?.inserted == true -> SuccessSoft to Success
                    staged != null -> ModifiedRowSoft to Modified
                    selected -> AccentSoft to Accent
                    else -> Color.Transparent to Color.Transparent
                }
                val values = if (staged != null) remember(staged) { staged.changes.map(::cellText) } else grid.rows.getOrNull(row) ?: emptyList()
                Row(Modifier.width(rowWidth).background(if (selected && staged != null) AccentSoft else Color.Transparent).background(wash)
                    .drawBehind {
                        drawLine(GridRowBorder, Offset(0f, size.height), Offset(size.width, size.height), .5.dp.toPx())
                        if (edge != Color.Transparent) drawLine(edge, Offset(1.dp.toPx(), 0f), Offset(1.dp.toPx(), size.height), 2.dp.toPx())
                    }.testTag("row-$row")) {
                    BasicText(if (staged?.inserted == true) "+" else formatCount(page.offset + row + 1L),
                        style = HeaderCellStyle.copy(color = if (selected) TextStrong else Faint),
                        modifier = Modifier.width(GutterWidth).height(32.dp).clickable(enabled = enabled) { onRow(row) }.padding(horizontal = 8.dp, vertical = 8.dp).testTag("select-$row"))
                    grid.columns.indices.forEach { column ->
                        val changed = staged != null && !staged.deleted && staged.changes.getOrNull(column) != staged.original.getOrNull(column)
                        val style = when {
                            staged?.deleted == true -> DeletedCellStyle
                            staged?.inserted == true && staged.changes.getOrNull(column) is kotlinx.serialization.json.JsonNull -> DefaultCellStyle
                            else -> BodyCellStyle
                        }
                        BasicText(if (staged?.inserted == true && !changed) "DEFAULT" else values.getOrElse(column) { "" }, style = style, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.width(160.dp).height(32.dp).then(if (changed && staged?.inserted != true) Modifier.background(ModifiedSoft) else Modifier)
                                .clickable(enabled = enabled) { onCell(row, column) }.padding(horizontal = 8.dp, vertical = 7.dp).testTag("cell-$row-$column"))
                    }
                }
            }
        }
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
@Composable private fun GEditor(value: TextFieldValue, changed: (TextFieldValue) -> Unit, modifier: Modifier) {
    val editorColors = TextFieldDefaults.colors(focusedContainerColor = Bg, unfocusedContainerColor = Bg, focusedIndicatorColor = Accent, unfocusedIndicatorColor = Border, cursorColor = Accent)
    val resolvedColors = remember(editorColors) { editorColors }
    val keyboardOptions = remember { KeyboardOptions(autoCorrectEnabled = false) }
    TextField(value, changed, keyboardOptions = keyboardOptions, textStyle = EditorStyle, colors = resolvedColors, shape = Shape0, modifier = modifier)
}
/** A chip for exceptional state, such as a read-only connection. */
@Composable private fun Badge(text: String) { Text(text, color = Secondary, fontSize = 10.sp, maxLines = 1, modifier = Modifier.border(.5.dp, BorderStrong, Shape5).padding(horizontal = 6.dp, vertical = 1.dp)) }
/** A compact dropdown of `options` (value to title). */
@Composable private fun Picker(options: List<Pair<String, String>>, selected: String, modifier: Modifier = Modifier, onSelect: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        SecondaryButton(options.firstOrNull { it.first == selected }?.second ?: selected, modifier = Modifier.fillMaxWidth(), trailingIcon = Icon.ChevronDown, fill = true) { open = true }
        DropdownMenu(open, { open = false }, containerColor = DialogBg) { options.forEach { (value, title) -> DropdownMenuItem(text = { Text(title, maxLines = 1) }, onClick = { open = false; onSelect(value) }) } }
    }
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
@Composable private fun SecondaryButton(text: String, icon: Icon? = null, modifier: Modifier = Modifier, enabled: Boolean = true, trailingIcon: Icon? = null, fill: Boolean = false, action: () -> Unit) { Button(action, modifier.heightIn(min = 40.dp), enabled, shape = Shape6, colors = ButtonDefaults.buttonColors(Control, Text, Control, Faint), border = SecondaryBorder, contentPadding = SecondaryButtonPadding) { if(icon != null) { DbIcon(icon, if(enabled) Secondary else Faint); Spacer(Modifier.width(6.dp)) }; Text(text, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = if (fill) Modifier.weight(1f) else Modifier); if(trailingIcon != null) { Spacer(Modifier.width(6.dp)); DbIcon(trailingIcon, if(enabled) Secondary else Faint) } } }
@Composable private fun SmallButton(text: String, danger: Boolean = false, enabled: Boolean = true, modifier: Modifier = Modifier, icon: Icon? = null, action: () -> Unit) { TextButton(action, modifier.heightIn(min = 40.dp), enabled, shape = Shape5, contentPadding = SmallButtonPadding, colors = ButtonDefaults.textButtonColors(contentColor = if(danger) Danger else Secondary, disabledContentColor = Faint)) { if(icon != null) { DbIcon(icon, if(enabled) Secondary else Faint); Spacer(Modifier.width(6.dp)) }; Text(text, fontSize = 12.sp) } }

private enum class Icon { Database, Table, Folder, Query, Refresh, Play, Plus, Link, Close, Sidebar, ChevronDown, ChevronRight, History, Filter, Download, Copy }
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
    Icon.History -> { drawCircle(color, 6f, Offset(8f, 8f), style = IconStroke); drawLine(color, Offset(8f, 5f), Offset(8f, 8f), w); drawLine(color, Offset(8f, 8f), Offset(10.5f, 9.5f), w) }
    Icon.Filter -> { drawLine(color, Offset(2.5f, 4f), Offset(13.5f, 4f), w); drawLine(color, Offset(4.5f, 8f), Offset(11.5f, 8f), w); drawLine(color, Offset(6.5f, 12f), Offset(9.5f, 12f), w) }
    Icon.Download -> { drawLine(color, Offset(8f, 2.5f), Offset(8f, 10f), w); drawLine(color, Offset(5f, 7f), Offset(8f, 10f), w); drawLine(color, Offset(11f, 7f), Offset(8f, 10f), w); drawLine(color, Offset(3f, 13.5f), Offset(13f, 13.5f), w) }
    Icon.Copy -> { drawRoundRect(color, Offset(5.5f, 5.5f), androidx.compose.ui.geometry.Size(8f, 8f), androidx.compose.ui.geometry.CornerRadius(1.5f), style = IconStroke); drawLine(color, Offset(2.5f, 10.5f), Offset(2.5f, 2.5f), w); drawLine(color, Offset(2.5f, 2.5f), Offset(10.5f, 2.5f), w) }
    Icon.ChevronRight -> { drawLine(color,Offset(6f,4f),Offset(10f,8f),w); drawLine(color,Offset(10f,8f),Offset(6f,12f),w) }
} } } }
