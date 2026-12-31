package de.romanozumbe.homenet

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONException
import org.json.JSONObject
import java.io.IOException

/** Why an access was not given. [message] is meant for the user. */
class PairingException(val reason: Reason, message: String) : IOException(message) {
    enum class Reason { NOT_AT_HOME, DENIED, EXPIRED, REFUSED }
}

/** A request that waits until the user has allowed it at [url] in the browser. Holds the private key. */
class PendingAccess(val id: String, val secret: String, val code: String, val url: String, internal val privateKey: String) {
    fun toJson(): String = JSONObject(mapOf("id" to id, "secret" to secret, "code" to code, "url" to url, "key" to privateKey)).toString()

    override fun toString() = "PendingAccess($id, keys=<redacted>)"

    companion object {
        fun fromJson(text: String) = JSONObject(text).run {
            PendingAccess(getString("id"), getString("secret"), getString("code"), getString("url"), getString("key"))
        }
    }
}

/** The right to give an access back ([Pairing.giveBack]). */
class Access(val id: String, val secret: String) {
    fun toJson(): String = JSONObject(mapOf("id" to id, "secret" to secret)).toString()

    override fun toString() = "Access($id)"

    companion object {
        fun fromJson(text: String) = JSONObject(text).run { Access(getString("id"), getString("secret")) }
    }
}

/** An allowed access; hand it to [HomeNetStore.save]. */
class Paired(val config: String, val access: Access)

/**
 * Gets the app its own WireGuard access from the pairing service (docs/protocol.md). Only works at
 * home. [http] needs no routing through [HomeNet].
 *
 *     val p = pairing.begin("hearth", Build.MODEL); store.pending = p
 *     // show p.code, open p.url in the browser
 *     homeNet.setConfig(store.save(pairing.await(p)))
 */
class Pairing(
    private val http: OkHttpClient,
    server: String,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    private val pollMs: Long = 2_000,
    private val newKeys: () -> Pair<String, String> = ::newKeyPair,
) {
    private val api: HttpUrl = server.toHttpUrl().newBuilder().addPathSegments("api/v1").build()

    /** Asks for an access to the zone [app] for this device. */
    suspend fun begin(app: String, device: String): PendingAccess {
        val (private, public) = withContext(io) { newKeys() }
        val body = JSONObject(mapOf("app" to app, "device" to device, "public_key" to public))
        val r = call(request("requests").post(body.toString().toRequestBody(JSON)).build())
        return PendingAccess(r.getString("id"), r.getString("secret"), r.getString("code"), r.getString("url"), private)
    }

    /** Waits for the user's decision. Survives short network losses; cancel the coroutine to stop. */
    suspend fun await(p: PendingAccess): Paired {
        var lost = 0
        while (true) {
            val r = try {
                call(request("requests/${p.id}", p.secret).build()).also { lost = 0 }
            } catch (e: PairingException) {
                // The phone may change networks while the browser is open.
                if (e.reason != PairingException.Reason.NOT_AT_HOME || ++lost >= MAX_LOST) throw e
                null
            }
            when (r?.getString("state")) {
                "approved" -> return Paired(configText(p.privateKey, r.getJSONObject("config")), Access(p.id, p.secret))
                "denied" -> throw PairingException(PairingException.Reason.DENIED, tx("Der Zugang wurde abgelehnt", "The access was denied"))
            }
            delay(pollMs)
        }
    }

    /** Deletes the access on the server. True also when it was gone already. */
    suspend fun giveBack(a: Access): Boolean = try {
        call(request("peers/${a.id}", a.secret).delete().build())
        true
    } catch (e: PairingException) {
        e.reason == PairingException.Reason.EXPIRED
    }

    private fun request(path: String, secret: String? = null) = Request.Builder().url(api.newBuilder().addPathSegments(path).build()).apply {
        header("Accept", "application/json")
        if (secret != null) header("Authorization", "Bearer $secret")
    }

    private suspend fun call(q: Request): JSONObject = withContext(io) {
        val (status, text) = try {
            http.newCall(q).execute().use { it.code to it.body!!.string() }
        } catch (e: IOException) {
            throw PairingException(
                PairingException.Reason.NOT_AT_HOME,
                tx("Der Zugangsdienst ist nicht erreichbar. Einrichten geht nur zu Hause.", "The access service is not reachable. Setting up only works at home."),
            )
        }
        when (status) {
            200, 201 -> try {
                JSONObject(text)
            } catch (e: JSONException) {
                throw PairingException(PairingException.Reason.REFUSED, tx("Unerwartete Antwort des Zugangsdienstes", "Unexpected answer from the access service"))
            }
            204 -> JSONObject()
            403 -> throw PairingException(PairingException.Reason.NOT_AT_HOME, tx("Einrichten geht nur zu Hause", "Setting up only works at home"))
            404 -> throw PairingException(PairingException.Reason.EXPIRED, tx("Die Anfrage ist abgelaufen", "The request has expired"))
            else -> throw PairingException(PairingException.Reason.REFUSED, tx("Der Zugangsdienst lehnt die Anfrage ab ($status)", "The access service refuses the request ($status)"))
        }
    }

    companion object {
        private val JSON = "application/json".toMediaType()
        private const val MAX_LOST = 15

        /** The wg-quick text of an approved access. */
        internal fun configText(privateKey: String, c: JSONObject): String = buildString {
            fun list(name: String) = c.optJSONArray(name)?.let { a -> List(a.length()) { a.getString(it) } }.orEmpty()
            append("[Interface]\nPrivateKey = ").append(privateKey)
            append("\nAddress = ").append(c.getString("address"))
            list("dns").takeIf { it.isNotEmpty() }?.let { append("\nDNS = ").append(it.joinToString(", ")) }
            append("\nMTU = ").append(c.getInt("mtu")).append('\n')
            c.optJSONObject("hosts")?.let { h -> h.keys().asSequence().sorted().forEach { append("#homenet-host = ").append(it).append(' ').append(h.getString(it)).append('\n') } }
            append("\n[Peer]\nPublicKey = ").append(c.getString("server_public_key"))
            append("\nEndpoint = ").append(c.getString("endpoint"))
            append("\nAllowedIPs = ").append(list("allowed_ips").joinToString(", ")).append('\n')
        }
    }
}
