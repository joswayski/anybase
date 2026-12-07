package com.dbm.nativeapp

import android.content.Context
import android.util.Base64
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.*
import kotlinx.serialization.serializer
import java.io.ByteArrayInputStream
import java.io.File
import java.security.KeyStore
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

@Serializable
private class BridgeEnvelope<T>(val ok: Boolean = false, val value: T? = null, val error: String? = null)

internal object NativeBridge {
    init { System.loadLibrary("dbm_android") }
    external fun create(path: ByteArray): Long
    external fun createDemo(): Long
    external fun call(handle: Long, request: ByteArray): ByteArray?
    external fun free(handle: Long)
}

class BridgeClient(private val context: Context, private val io: CoroutineDispatcher = Dispatchers.IO.limitedParallelism(1)) {
    @PublishedApi internal val json = Json { ignoreUnknownKeys = true }
    private var handle = 0L
    @Volatile private var cachedCaBundlePath: String? = null

    suspend fun open(demo: Boolean = false) = withContext(io) {
        if (handle != 0L) return@withContext
        handle = if (demo) {
            check(BuildConfig.ALLOW_DEMO) { "Demo mode is debug-only" }; NativeBridge.createDemo()
        } else NativeBridge.create(File(context.filesDir, "dbm-mobile.sqlite3").absolutePath.encodeToByteArray())
        check(handle != 0L) { "Anybase couldn't start. Reopen it to try again." }
    }

    @OptIn(ExperimentalSerializationApi::class)
    private fun <T> callSync(request: JsonObject, valueSerializer: KSerializer<T>): T? {
        val current = handle
        check(current != 0L) { "Session is closed" }
        val reply = NativeBridge.call(current, request.toString().encodeToByteArray())
            ?: error("The request stopped unexpectedly.")
        val envelope = json.decodeFromStream(BridgeEnvelope.serializer(valueSerializer), ByteArrayInputStream(reply))
        if (!envelope.ok) error(envelope.error ?: "The request failed unexpectedly.")
        return envelope.value
    }

    suspend fun call(request: JsonObject): JsonElement = withContext(io) {
        callSync(request, JsonElement.serializer()) ?: JsonNull
    }

    @PublishedApi internal suspend fun <T> callAndDecode(request: JsonObject, valueSerializer: KSerializer<T>): T = withContext(io) {
        callSync(request, valueSerializer) ?: error("The request failed unexpectedly.")
    }

    internal suspend inline fun <reified T> decode(request: JsonObject): T = callAndDecode(request, serializer<T>())
    suspend fun close() = withContext(io) { handle.takeIf { it != 0L }?.let(NativeBridge::free); handle = 0 }

    fun invalidateCaBundleCache() {
        cachedCaBundlePath = null
    }

    fun writePlatformCaBundle(): String {
        cachedCaBundlePath?.let { path -> if (File(path).isFile) return path }
        synchronized(this) {
            cachedCaBundlePath?.let { path -> if (File(path).isFile) return path }
            val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            factory.init(null as KeyStore?)
            val certificates = factory.trustManagers.filterIsInstance<X509TrustManager>().flatMap { it.acceptedIssuers.toList() }
            check(certificates.isNotEmpty()) { "Android trust store has no accepted issuers" }
            val target = File(context.filesDir, "android-ca-bundle.pem")
            val tmp = File(context.filesDir, "android-ca-bundle.pem.tmp")
            tmp.outputStream().bufferedWriter(Charsets.US_ASCII).use { out ->
                certificates.forEach { certificate ->
                    out.appendLine("-----BEGIN CERTIFICATE-----")
                    val encoded = Base64.encodeToString(certificate.encoded, Base64.NO_WRAP)
                    var index = 0
                    while (index < encoded.length) {
                        val end = minOf(index + 64, encoded.length)
                        out.append(encoded, index, end)
                        out.append('\n')
                        index = end
                    }
                    out.appendLine("-----END CERTIFICATE-----")
                }
            }
            if (!tmp.renameTo(target)) {
                tmp.copyTo(target, overwrite = true)
                tmp.delete()
            }
            cachedCaBundlePath = target.absolutePath
            return target.absolutePath
        }
    }
}
