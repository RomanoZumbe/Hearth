package de.romanozumbe.homenet

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The phone's default network through [ConnectivityManager.registerDefaultNetworkCallback]
 * (no location permission, no SSIDs: only the kind of network and whether it changed).
 */
class NetworkMonitor(context: Context) {
    private val cm = context.getSystemService(ConnectivityManager::class.java)
    private val _state = MutableStateFlow(current())
    val state: StateFlow<NetworkState> = _state

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            _state.value = NetworkState(kindOf(caps), network.networkHandle)
        }

        override fun onLost(network: Network) {
            if (_state.value.id == network.networkHandle) _state.value = NetworkState(NetworkKind.NONE)
        }
    }

    fun start() {
        _state.value = current()
        cm.registerDefaultNetworkCallback(callback)
    }

    fun stop() {
        runCatching { cm.unregisterNetworkCallback(callback) }
    }

    private fun current(): NetworkState {
        val n = cm.activeNetwork ?: return NetworkState(NetworkKind.NONE)
        val caps = cm.getNetworkCapabilities(n) ?: return NetworkState(NetworkKind.NONE)
        return NetworkState(kindOf(caps), n.networkHandle)
    }

    private fun kindOf(c: NetworkCapabilities) = when {
        c.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> NetworkKind.OTHER
        c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> NetworkKind.WIFI
        c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> NetworkKind.ETHERNET
        c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> NetworkKind.CELLULAR
        else -> NetworkKind.OTHER
    }
}

/** AES-GCM sealing with a key from somewhere (Android Keystore in the app, a plain key in tests). */
class SecretBox(private val key: () -> SecretKey) {
    fun seal(plain: ByteArray): ByteArray {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, key())
        val iv = c.iv
        return byteArrayOf(iv.size.toByte()) + iv + c.doFinal(plain)
    }

    fun open(sealed: ByteArray): ByteArray {
        val n = sealed[0].toInt()
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 1, n))
        return c.doFinal(sealed, 1 + n, sealed.size - 1 - n)
    }

    companion object {
        /** A non-exportable AES-256 key in the Android Keystore (created on first use). */
        fun keystore(alias: String) = SecretBox {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            (ks.getKey(alias, null) as? SecretKey) ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
                init(
                    KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build(),
                )
                generateKey()
            }
        }
    }
}

/**
 * The imported WireGuard configuration, sealed with a Keystore key, in the app's no-backup
 * folder (never in backups, never sent anywhere), plus the non-secret options.
 */
class HomeNetStore(private val dir: File, private val box: SecretBox, private val prefs: android.content.SharedPreferences?) {
    private val file = File(dir, "wireguard.conf.sealed")

    fun loadText(): String? = runCatching { if (file.exists()) String(box.open(file.readBytes())) else null }.getOrNull()

    fun load(): WgConfig? = loadText()?.let { runCatching { WgConfig.parse(it) }.getOrNull() }

    /** Validates and stores [text] (an import); returns the parsed configuration. */
    fun save(text: String): WgConfig = store(text).also {
        // Not from the pairing service: there is nothing to give back.
        access = null
    }

    private fun store(text: String): WgConfig {
        val cfg = WgConfig.parse(text)
        dir.mkdirs()
        val tmp = File(dir, "wireguard.conf.tmp")
        tmp.writeBytes(box.seal(text.trim().toByteArray()))
        if (!tmp.renameTo(file)) throw java.io.IOException(tx("Konfiguration konnte nicht gespeichert werden", "Could not save the configuration"))
        return cfg
    }

    fun clear() {
        file.delete()
        accessFile.delete()
        pendingFile.delete()
    }

    private val accessFile = File(dir, "access.sealed")
    private val pendingFile = File(dir, "pending.sealed")

    /** The access from the pairing service, null for an imported configuration. */
    var access: Access?
        get() = sealed(accessFile)?.let { runCatching { Access.fromJson(it) }.getOrNull() }
        set(v) = seal(accessFile, v?.toJson())

    /** A request that waits for the approval in the browser: Android may end the app meanwhile. */
    var pending: PendingAccess?
        get() = sealed(pendingFile)?.let { runCatching { PendingAccess.fromJson(it) }.getOrNull() }
        set(v) = seal(pendingFile, v?.toJson())

    /** Stores what [Pairing.await] returned: the tunnel configuration and the right to give it back. */
    fun save(paired: Paired): WgConfig = store(paired.config).also {
        access = paired.access
        pending = null
    }

    private fun sealed(f: File): String? = runCatching { if (f.exists()) String(box.open(f.readBytes())) else null }.getOrNull()

    private fun seal(f: File, text: String?) {
        if (text == null) {
            f.delete()
            return
        }
        dir.mkdirs()
        val tmp = File(dir, f.name + ".tmp")
        tmp.writeBytes(box.seal(text.toByteArray()))
        if (!tmp.renameTo(f)) throw java.io.IOException(tx("Konfiguration konnte nicht gespeichert werden", "Could not save the configuration"))
    }

    var mode: TunnelMode
        get() = runCatching { TunnelMode.valueOf(prefs?.getString("mode", null) ?: "AUTO") }.getOrDefault(TunnelMode.AUTO)
        set(v) {
            prefs?.edit()?.putString("mode", v.name)?.apply()
        }

    var idleMinutes: Int
        get() = prefs?.getInt("idle_minutes", 5) ?: 5
        set(v) {
            prefs?.edit()?.putInt("idle_minutes", v)?.apply()
        }

    /** DNS servers through the tunnel, comma-separated; empty = the configuration's DNS line. */
    var dnsOverride: String
        get() = prefs?.getString("dns", "") ?: ""
        set(v) {
            prefs?.edit()?.putString("dns", v.trim())?.apply()
        }

    companion object {
        /** The store of app [name] (e.g. "haven"). */
        fun forApp(context: Context, name: String) = HomeNetStore(
            File(context.noBackupFilesDir, "homenet-$name"),
            SecretBox.keystore("homenet.$name"),
            context.getSharedPreferences("homenet.$name", Context.MODE_PRIVATE),
        )

        /** Parses "192.168.43.53, 192.168.43.1" (IPs only). */
        fun parseDns(text: String): List<java.net.InetAddress> =
            text.split(',', ' ').map { it.trim() }.filter { it.isNotEmpty() }.map { parseIp(it) ?: throw WgConfigException(tx("Ungültiger DNS-Server: $it", "Not a DNS server address: $it")) }
    }
}
