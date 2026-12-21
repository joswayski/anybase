package com.dbm.nativeapp

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelsTest {
    @Test fun queryColumnsAreObjectsAndTableColumnsAreStrings() {
        val query = Json.decodeFromString<QueryResult>("""{"columns":[{"name":"answer"}],"rows":[[42]]}""")
        val table = Json.decodeFromString<TablePage>("""{"columns":["id"],"rows":[[1]],"offset":0,"limit":50,"hasMore":false}""")
        assertEquals("answer", query.columns.single().name)
        assertEquals("id", table.columns.single())
    }

    @Test fun newConnectionsAreWritableAndRequireTls() {
        val draft = ProfileDraft()
        assertEquals("5432", draft.port)
        assertFalse(draft.readOnly)
        assertEquals("required", draft.tlsMode)
    }

    // The key is the second column and each row carries Postgres's xmin after its values.
    private val page = Json.decodeFromString<TablePage>("""{"metadata":{"columns":[{"name":"name"},{"name":"id"}],
        "primaryKey":["id"],"hasXmin":true},"columns":["name","id","__dbm_xmin"],"rows":[["ann",7,"901"],["bob",8,"902"]],
        "offset":0,"limit":200,"hasMore":false}""")
    private val view = TableView("public", "people", page = page)

    @Test fun stagedEditsUseTheKeyColumnAndXminAndDropWhenUndone() {
        assertEquals(listOf("name", "id"), page.columns)
        val edited = view.stage(1, 0, JsonPrimitive("bobby"))
        val mutation = edited.mutations().single().jsonObject
        assertEquals(JsonArray(listOf(JsonPrimitive(8))), mutation["primaryKey"])
        assertEquals(JsonPrimitive("902"), mutation["xmin"])
        assertEquals(JsonArray(listOf(JsonPrimitive("bob"), JsonPrimitive(8))), mutation["original"])
        assertEquals(JsonArray(listOf(JsonPrimitive("bobby"), JsonPrimitive(8))), mutation["changes"])
        assertEquals(JsonPrimitive(false), mutation["inserted"])
        assertTrue(edited.stage(1, 0, JsonPrimitive("bob")).pending.isEmpty())
    }

    @Test fun undoingADeleteKeepsTheRowsEdits() {
        val deleted = view.stage(0, 0, JsonPrimitive("anna")).toggleDelete(listOf(0, 1))
        assertEquals(listOf(true, true), deleted.pending.values.map { it.deleted })
        assertFalse(deleted.canEdit(0, 0, readOnly = false))
        val restored = deleted.toggleDelete(listOf(0, 1))
        assertEquals(setOf(0), restored.pending.keys)
        assertEquals(JsonPrimitive("anna"), restored.pending.getValue(0).changes[0])
        assertEquals(setOf(0), deleted.discard(0).pending.filterValues { !it.deleted }.keys)
    }

    @Test fun newRowsSetKeysAndFollowSavedRowsInTheBatch() {
        assertFalse(view.canEdit(0, 1, readOnly = false))
        val added = view.addRow().stage(2, 1, JsonPrimitive(9)).stage(0, 0, JsonPrimitive("anna"))
        assertTrue(added.canEdit(2, 1, readOnly = false))
        assertFalse(added.canEdit(2, 1, readOnly = true))
        val (edit, insert) = added.mutations().map { it.jsonObject }
        assertEquals(JsonPrimitive(7), edit["primaryKey"]!!.jsonArray.single())
        assertEquals(JsonPrimitive(true), insert["inserted"])
        assertEquals(JsonArray(listOf(JsonNull, JsonPrimitive(9))), insert["changes"])
        assertEquals(2, added.changeCount)
        assertEquals(0, added.toggleDelete(listOf(2)).added.size)
    }

    @Test fun requestsPageAndSendOnlyCompleteFilters() {
        val filters = appliedFilters(listOf(FilterDraft("name", "contains", "  a "), FilterDraft("name", "equals", " "),
            FilterDraft("id", "isNull", "ignored")))
        val request = view.copy(applied = filters, order = SortOrder("name", true), pageIndex = 2, limit = 50).request("p")
        assertEquals(JsonPrimitive(100), request["offset"])
        val sent = request["filters"]!!.jsonArray.map { it.jsonObject }
        assertEquals(listOf("contains", "isNull"), sent.map { (it["operator"] as JsonPrimitive).content })
        assertEquals(JsonPrimitive("a"), sent[0]["value"])
        assertEquals(JsonNull, sent[1]["value"])
        assertEquals(JsonPrimitive(true), (request["orderBy"] as JsonObject)["descending"])
        assertNull(view.order)
        assertEquals(SortOrder("id", false), view.effectiveOrder)
    }

    @Test fun validatePortAcceptsValidRangeAndRejectsInvalidValues() {
        assertEquals(1, validatePort("1"))
        assertEquals(5432, validatePort(" 5432 "))
        assertEquals(65535, validatePort("65535"))
        listOf("", "0", "-1", "65536", "abc").forEach { invalid ->
            assertThrows(IllegalArgumentException::class.java) { validatePort(invalid) }
        }
    }

    @Test fun formatGridPreformatsNullNewlinesAndLongValues() {
        val longText = "a".repeat(250)
        val grid = formatGrid(
            columns = listOf("a", "b", "c", "d"),
            rows = listOf(listOf(JsonNull, JsonPrimitive("line1\nline2"), JsonPrimitive(longText))),
        )
        assertEquals(listOf("a", "b", "c", "d"), grid.columns)
        assertEquals(listOf("NULL", "line1 line2", "a".repeat(200), "NULL"), grid.rows.single())
    }

    @Test fun flattenSchemaFiltersAndRespectsCollapsedInSinglePass() {
        val tree = listOf(
            SchemaNode(
                name = "public",
                kind = "schema",
                schema = "public",
                children = listOf(
                    SchemaNode(name = "users", kind = "table", schema = "public", table = "users"),
                    SchemaNode(name = "orders", kind = "table", schema = "public", table = "orders"),
                ),
            ),
            SchemaNode(
                name = "audit",
                kind = "schema",
                schema = "audit",
                children = listOf(
                    SchemaNode(name = "events", kind = "table", schema = "audit", table = "events"),
                ),
            ),
        )

        val all = flattenSchema(tree, "", emptySet())
        assertEquals(listOf("public", "users", "orders", "audit", "events"), all.map { it.node.name })

        val collapsedPublic = flattenSchema(tree, "", setOf("/schema:public::public"))
        assertEquals(listOf("public", "audit", "events"), collapsedPublic.map { it.node.name })

        val filteredChild = flattenSchema(tree, "ord", setOf("/schema:public::public"))
        assertEquals(listOf("public", "orders"), filteredChild.map { it.node.name })
        assertEquals(listOf(0, 1), filteredChild.map { it.depth })

        val filteredParent = flattenSchema(tree, "pub", emptySet())
        assertEquals(listOf("public", "users", "orders"), filteredParent.map { it.node.name })
    }
}
