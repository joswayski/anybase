package com.dbm.nativeapp

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class ModelsTest {
    @Test fun queryColumnsAreObjectsAndTableColumnsAreStrings() {
        val query = Json.decodeFromString<QueryResult>("""{"columns":[{"name":"answer"}],"rows":[[42]]}""")
        val table = Json.decodeFromString<TablePage>("""{"columns":["id"],"rows":[[1]],"offset":0,"limit":50,"hasMore":false}""")
        assertEquals("answer", query.columns.single().name)
        assertEquals("id", table.columns.single())
    }

    @Test fun mobileDraftDefaultsToPostgresTlsPort() { assertEquals("5432", ProfileDraft().port) }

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
