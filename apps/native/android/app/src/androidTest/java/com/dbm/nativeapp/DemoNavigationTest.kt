package com.dbm.nativeapp

import android.app.UiAutomation
import android.content.Intent
import android.graphics.Bitmap
import android.text.InputType
import android.view.inputmethod.EditorInfo
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.rules.RuleChain
import org.junit.Test

class DemoNavigationTest {
    private val intent = Intent(ApplicationProvider.getApplicationContext(), MainActivity::class.java).putExtra("demo", true)
    private val activity = ActivityScenarioRule<MainActivity>(intent)
    private val compose = createEmptyComposeRule()
    @get:Rule val rules: RuleChain = RuleChain.outerRule(compose).around(activity)

    @Test fun demoNavigatesQueryAndBrowseScreens() {
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Production").fetchSemanticsNodes().isNotEmpty() }
        capture("connections")
        compose.onNodeWithTag("import-url").performClick()
        // One text input is a paste, which imports straight away.
        compose.onNodeWithTag("connection-url").performTextInput("mysql://reader@db.example.com:3307/shop?ssl-mode=DISABLED")
        compose.waitUntil(10_000) { compose.onAllNodesWithText("db.example.com").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("shop @ db.example.com").assertExists()
        compose.onNodeWithText("3307").assertExists()
        compose.onNodeWithText("reader").assertExists()
        // The URL's TLS setting is kept.
        activity.scenario.onActivity { assertEquals("disabled", ViewModelProvider(it)[DbmViewModel::class.java].draft.tlsMode) }
        capture("connection-url-import")
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithTag("add").performClick()
        compose.onNodeWithText("New connection").assertExists()
        capture("connection-form")
        // The actions sit below the fold, where the lazy form has not composed them yet.
        compose.onNodeWithTag("profile-form").performScrollToNode(hasText("Test"))
        compose.onNodeWithText("Test").performClick()
        val validationError = "invalid input: name, host, and username are required"
        compose.waitUntil(10_000) { compose.onAllNodesWithText(validationError).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText(validationError).performScrollTo().assertIsDisplayed()
        capture("connection-error")
        compose.onNodeWithTag("profile-form").performScrollToNode(hasText("Cancel"))
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Production").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("run").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("results").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Maya Okafor").assertExists()
        capture("query")
        compose.onNodeWithTag("source-toggle").performClick()
        capture("source-list")
        // The schema list is lazy, so scroll the list to the table rather than the (possibly uncomposed) row.
        compose.onNodeWithTag("schema").performScrollToNode(hasText("users"))
        compose.onNode(hasText("users") and hasAnyAncestor(hasTestTag("schema"))).performClick()
        awaitRows("Rows 1–40 of 40")
        compose.onNodeWithTag("editor").assertDoesNotExist()
        compose.onNodeWithText("email").assertExists()
        compose.onNodeWithText("__dbm_xmin").assertDoesNotExist()
        compose.onNodeWithTag("next").assertIsNotEnabled()
        // A smaller page size pages through the same rows.
        compose.onNodeWithTag("filters").performClick()
        compose.onNode(hasText("200") and hasSetTextAction()).performTextReplacement("25")
        compose.onNodeWithTag("apply-filters").performClick()
        awaitRows("Rows 1–25 of 40")
        compose.onNodeWithText("Previous").assertIsNotEnabled()
        compose.onNodeWithTag("next").assertIsEnabled().performClick()
        awaitRows("Rows 26–40 of 40")
        compose.onNodeWithTag("next").assertIsNotEnabled()
        compose.onNodeWithTag("refresh-table").performClick()
        awaitRows("Rows 26–40 of 40")
        compose.onNodeWithText("Previous").performClick()
        awaitRows("Rows 1–25 of 40")
        capture("table")
        val headerTop = compose.onNodeWithTag("results-header").fetchSemanticsNode().boundsInRoot.top
        val firstRowTop = compose.onNodeWithText("Maya Okafor").fetchSemanticsNode().boundsInRoot.top
        compose.onNodeWithTag("results-rows").performTouchInput { swipeUp() }
        compose.onNodeWithText("id ↑").assertIsDisplayed()
        assertEquals(headerTop, compose.onNodeWithTag("results-header").fetchSemanticsNode().boundsInRoot.top, 0.5f)
        // The rows are lazy, so a row scrolled out of view leaves the tree instead of only moving up.
        val scrolledFirstRowTop = compose.onAllNodesWithText("Maya Okafor").fetchSemanticsNodes().singleOrNull()?.boundsInRoot?.top
        check(scrolledFirstRowTop == null || scrolledFirstRowTop < firstRowTop)
        capture("table-scrolled")
        compose.onNodeWithText("SQL query").performClick()
        compose.onNodeWithTag("editor").assertTextEquals("SELECT 1")
        compose.onNodeWithText("Maya Okafor").assertExists()
        compose.onNodeWithText("paid_total").assertExists()
        compose.onNodeWithText("email").assertDoesNotExist()
        compose.onNodeWithTag("source-toggle").performClick()
        compose.onNodeWithText("New connection").performClick()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithTag("editor").assertTextEquals("SELECT 1")
        compose.onNodeWithText("paid_total").assertExists()
        compose.onNodeWithTag("tab-users").performClick()
        compose.onNodeWithTag("row-range").assertTextEquals("Rows 1–25 of 40")

        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        try {
            check(automation.setRotation(UiAutomation.ROTATION_FREEZE_90))
            compose.waitUntil(10_000) { compose.onAllNodesWithTag("source-toggle").fetchSemanticsNodes().isEmpty() }
            compose.onNodeWithTag("tree-filter").assertExists()
            compose.onNodeWithTag("database-picker").assertIsDisplayed()
            compose.onNodeWithTag("row-range").assertTextEquals("Rows 1–25 of 40")
            compose.onNodeWithTag("editor").assertDoesNotExist()
            compose.onNodeWithTag("schema").performScrollToNode(hasText("users"))
            compose.onNode(hasText("users") and hasAnyAncestor(hasTestTag("schema"))).assertIsDisplayed()
            capture("landscape-table")
        } finally { automation.setRotation(UiAutomation.ROTATION_UNFREEZE) }

        activity.scenario.moveToState(Lifecycle.State.CREATED)
        activity.scenario.moveToState(Lifecycle.State.RESUMED)
        awaitConnections()
        compose.onNodeWithTag("editor").assertDoesNotExist()
        compose.onNodeWithTag("results").assertDoesNotExist()
        compose.onNodeWithText("Production").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        // A configuration-change recreation is not backgrounding, so the session and workspace stay.
        activity.scenario.recreate()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("add").assertDoesNotExist()
        compose.onNodeWithTag("run").assertIsEnabled()
        compose.onNodeWithContentDescription("Disconnect").performClick()
        awaitConnections()
        compose.onNodeWithTag("editor").assertDoesNotExist()
    }

    @Test fun queryRefreshRerunsExecutedSqlWithoutReplacingDraft() {
        awaitConnections()
        compose.onNodeWithText("Production").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("refresh-query").assertIsNotEnabled()
        val runTop = compose.onNodeWithTag("run").fetchSemanticsNode().boundsInRoot.top
        check(runTop < compose.onNodeWithTag("editor").fetchSemanticsNode().boundsInRoot.top)
        compose.onNodeWithTag("run").performClick()
        compose.waitUntil(10_000) { compose.onAllNodes(hasTestTag("refresh-query") and isEnabled()).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("editor").performTextReplacement("SHOW DATABASES")
        compose.onNodeWithTag("refresh-query").performClick()
        compose.waitUntil(10_000) { compose.onAllNodes(hasTestTag("refresh-query") and isEnabled()).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("editor").assertTextEquals("SHOW DATABASES")
        compose.onNodeWithText("Maya Okafor").assertExists()
        compose.onNodeWithText("Anybase demo").assertDoesNotExist()
        capture("query-refresh")
        compose.onNodeWithTag("run").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Anybase demo").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Maya Okafor").assertDoesNotExist()
        compose.onNodeWithTag("editor").performTextReplacement("SELECT 1")
        compose.onNodeWithTag("refresh-query").performClick()
        compose.waitUntil(10_000) { compose.onAllNodes(hasTestTag("refresh-query") and isEnabled()).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Anybase demo").assertExists()
        compose.onNodeWithTag("editor").assertTextEquals("SELECT 1")
    }

    @Test fun passwordKeyboardUsesPasswordTypeAndSqlDoesNotAutocorrect() {
        awaitConnections()
        compose.onNodeWithTag("add").performClick()
        compose.onNodeWithTag("password").performScrollTo().performClick().performTextInput("memory-only")
        activity.scenario.onActivity { assertEquals("memory-only", ViewModelProvider(it)[DbmViewModel::class.java].draft.password) }
        compose.waitUntil(10_000) {
            currentInputType()?.let { it and InputType.TYPE_MASK_VARIATION == InputType.TYPE_TEXT_VARIATION_PASSWORD } == true
        }
        val passwordType = requireNotNull(currentInputType())
        assertEquals(InputType.TYPE_CLASS_TEXT, passwordType and InputType.TYPE_MASK_CLASS)
        assertEquals(InputType.TYPE_TEXT_VARIATION_PASSWORD, passwordType and InputType.TYPE_MASK_VARIATION)
        assertEquals(0, passwordType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT)
        capture("password-input")
        compose.onNodeWithTag("profile-form").performScrollToNode(hasText("Cancel"))
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Production").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("editor").performClick()
        compose.waitUntil(10_000) {
            currentInputType()?.let { it and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0 } == true
        }
        val sqlType = requireNotNull(currentInputType())
        assertEquals(InputType.TYPE_CLASS_TEXT, sqlType and InputType.TYPE_MASK_CLASS)
        assertEquals(InputType.TYPE_TEXT_VARIATION_NORMAL, sqlType and InputType.TYPE_MASK_VARIATION)
        assertEquals(0, sqlType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT)
    }

    @Test fun deletingAConnectionRequiresConfirmation() {
        awaitConnections()
        compose.onAllNodesWithText("Delete")[0].performClick()
        compose.onNodeWithText("Delete Production?").assertExists()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Production").assertExists()
        compose.onAllNodesWithText("Delete")[0].performClick()
        compose.onNodeWithText("Delete connection").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Production").fetchSemanticsNodes().isEmpty() }
    }

    @Test fun editingStagesReviewsAndExports() {
        awaitConnections()
        // A read-only connection from a URL, which keeps the URL's TLS mode.
        compose.onNodeWithTag("import-url").performClick()
        compose.onNodeWithTag("connection-url").performTextInput("postgresql://reader@db.example.com:5432/shop?sslmode=prefer")
        compose.waitUntil(10_000) { compose.onAllNodesWithText("db.example.com").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("profile-form").performScrollToNode(hasTestTag("read-only"))
        compose.onNodeWithTag("read-only").assertIsOff().performClick().assertIsOn()
        screen("connection-form")
        compose.onNodeWithTag("profile-form").performScrollToNode(hasTestTag("save"))
        compose.onNodeWithTag("save").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("shop @ db.example.com").fetchSemanticsNodes().isNotEmpty() }
        compose.onAllNodesWithText("Read-only").assertCountEquals(1)
        screen("connections-read-only")

        compose.onNodeWithText("Production").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("editor").fetchSemanticsNodes().isNotEmpty() }
        // Writes without WHERE ask first; the second statement is the one under the cursor.
        compose.onNodeWithTag("editor").performTextReplacement("SELECT 1;\nUPDATE users SET plan = 'pro'")
        compose.onNodeWithTag("run").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Run this query?").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("UPDATE users SET plan = 'pro'").assertExists()
        screen("query-confirm")
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithTag("history").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("history-list").fetchSemanticsNodes().isNotEmpty() }
        screen("query-history")
        compose.onNodeWithText("SELECT plan, count(*) FROM users GROUP BY plan;").performClick()
        compose.onNodeWithTag("editor").assertTextEquals("SELECT plan, count(*) FROM users GROUP BY plan;")

        compose.onNodeWithTag("source-toggle").performClick()
        compose.onNodeWithTag("schema").performScrollToNode(hasText("users"))
        compose.onNode(hasText("users") and hasAnyAncestor(hasTestTag("schema"))).performClick()
        awaitRows("Rows 1–40 of 40")
        // Edit a cell, delete two rows and add one, near the end so one screen shows them all.
        compose.onNodeWithTag("results-rows").performScrollToIndex(35)
        compose.onNodeWithTag("cell-35-1").performClick()
        compose.onNodeWithTag("cell-editor").performTextReplacement("billing@acme.test")
        compose.onNodeWithTag("cell-done").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("billing@acme.test").fetchSemanticsNodes().isNotEmpty() }
        hideKeyboard()
        compose.onNodeWithTag("results-rows").performScrollToIndex(36)
        compose.onNodeWithTag("select-36").performClick()
        compose.onNodeWithTag("select-37").performClick()
        compose.onNodeWithTag("delete-selected").performClick()
        compose.onNodeWithTag("add-row").performClick()
        compose.onNodeWithTag("results-rows").performScrollToIndex(40)
        compose.onNodeWithTag("cell-40-1").performClick()
        compose.onNodeWithTag("cell-editor").performTextInput("new.user@example.com")
        compose.onNodeWithTag("cell-done").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("new.user@example.com").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("pending-count").assertTextEquals("4 pending changes")
        screen("table-staged")
        compose.onNodeWithTag("review").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("review-list").fetchSemanticsNodes().isNotEmpty() }
        compose.onNode(hasText("billing@acme.test") and hasAnyAncestor(hasTestTag("review-list"))).assertExists()
        screen("review")
        // The demo refuses writes, so the changes stay staged with the reason.
        compose.onNodeWithTag("apply-changes").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("review-list").fetchSemanticsNodes().isEmpty() }
        compose.onNodeWithTag("pending-count").assertTextEquals("4 pending changes")
        compose.onNodeWithTag("discard-changes").performClick()
        compose.onNodeWithTag("pending-count").assertDoesNotExist()

        compose.onNodeWithTag("export").performClick()
        // The system share sheet takes over the screen until it is dismissed.
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        val focused = {
            android.os.ParcelFileDescriptor.AutoCloseInputStream(automation.executeShellCommand("dumpsys window"))
                .bufferedReader().use { r -> r.lineSequence().firstOrNull { "mCurrentFocus" in it } ?: "" }
        }
        val chooser = { focused().let { "intentresolver" in it || "Chooser" in it || "Resolver" in it } }
        val deadline = System.currentTimeMillis() + 15_000
        // Idling lets the test clock run the effect that opens the sheet; once it covers the app there is nothing to idle.
        while (!chooser() && System.currentTimeMillis() < deadline) {
            runCatching { compose.waitForIdle() }
            Thread.sleep(250)
        }
        check(chooser()) { "The share sheet didn't open: ${focused()}" }
        Thread.sleep(2_500)
        screen("share-sheet")
        automation.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Exported 40 rows.").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("results-rows").performScrollToIndex(0)
        compose.onNodeWithTag("select-0").performClick()
        compose.onNodeWithTag("select-1").performClick()
        compose.onNodeWithTag("copy-selected").performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Copied 2 rows as CSV.").fetchSemanticsNodes().isNotEmpty() }
        activity.scenario.onActivity {
            val clip = (it.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager).primaryClip
            assertEquals("id,email", clip?.getItemAt(0)?.text?.lines()?.first()?.split(",")?.take(2)?.joinToString(","))
        }
    }

    private fun hideKeyboard() {
        activity.scenario.onActivity { androidx.core.view.WindowCompat.getInsetsController(it.window, it.window.decorView).hide(androidx.core.view.WindowInsetsCompat.Type.ime()) }
        compose.waitForIdle()
        Thread.sleep(500)
    }

    private fun awaitRows(text: String) {
        compose.waitUntil(10_000) { compose.onAllNodes(hasTestTag("row-range") and hasText(text)).fetchSemanticsNodes().isNotEmpty() }
    }

    /** A full-screen capture, including dialogs, sheets and the system share sheet. */
    private fun screen(name: String) {
        hideKeyboard()
        compose.waitForIdle()
        Thread.sleep(600)
        val directory = File(requireNotNull(InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")))
        check(directory.mkdirs() || directory.isDirectory)
        // Screenshots are rate-limited, so a capture right after another can come back empty.
        var shot: Bitmap? = null
        repeat(10) { if (shot == null) shot = InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot() ?: run { Thread.sleep(500); null } }
        val image = requireNotNull(shot)
        try { File(directory, "$name.png").outputStream().use { check(image.compress(Bitmap.CompressFormat.PNG, 100, it)) } }
        finally { image.recycle() }
    }

    private fun awaitConnections() {
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasTestTag("add") and isEnabled()).fetchSemanticsNodes().isNotEmpty() &&
                compose.onAllNodesWithText("Production").fetchSemanticsNodes().isNotEmpty()
        }
    }

    /** The input type the focused field hands the keyboard, read from the same EditorInfo the IME receives. */
    private fun currentInputType(): Int? {
        var inputType: Int? = null
        activity.scenario.onActivity {
            val editorInfo = EditorInfo()
            if (it.window.decorView.findFocus()?.onCreateInputConnection(editorInfo) != null) inputType = editorInfo.inputType
        }
        return inputType
    }

    private fun capture(name: String) {
        val directory = File(requireNotNull(InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")))
        check(directory.mkdirs() || directory.isDirectory)
        val image = compose.onRoot().captureToImage().asAndroidBitmap()
        try { File(directory, "$name.png").outputStream().use { check(image.compress(Bitmap.CompressFormat.PNG, 100, it)) } }
        finally { image.recycle() }
    }
}
