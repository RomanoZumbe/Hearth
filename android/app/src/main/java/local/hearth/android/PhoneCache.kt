package local.hearth.android

import android.content.Context
import android.net.Uri
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.ContentMetadata
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.datasource.okhttp.OkHttpDataSource
import okhttp3.OkHttpClient
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * Where the phone's own player gets its bytes (offline plan): a downloaded file when there is
 * one, else the server through the read-ahead cache (least recently used goes first). Requests
 * to the server carry the person's app token.
 */
@UnstableApi
object PhoneCache {
    private var cache: SimpleCache? = null
    private var client: OkHttpClient? = null

    @Synchronized
    fun cache(ctx: Context): SimpleCache = cache ?: SimpleCache(
        File(ctx.applicationContext.cacheDir, "tracks"),
        LeastRecentlyUsedCacheEvictor(Prefs.cacheMb(ctx) * MB),
        StandaloneDatabaseProvider(ctx.applicationContext),
    ).also { cache = it }

    /** The cache's size limit in bytes (as opened: a new size applies after the app restarts). */
    fun limitBytes(ctx: Context): Long = Prefs.cacheMb(ctx) * MB

    @Synchronized
    fun http(ctx: Context): OkHttpClient = client ?: OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .addInterceptor { chain ->
            val req = chain.request()
            val server = Prefs.server(ctx)?.let(Uri::parse)
            val token = Prefs.userToken(ctx)
            val ours = server != null && req.url.host == server.host
            chain.proceed(if (ours && token != null) req.newBuilder().header("Authorization", "Bearer $token").build() else req)
        }
        .build().also { client = it }

    private fun upstream(ctx: Context) = OkHttpDataSource.Factory(http(ctx)).setUserAgent("Hearth Android")

    /** Through the cache to the server (also what read-ahead writes with). */
    fun cached(ctx: Context): CacheDataSource.Factory = CacheDataSource.Factory()
        .setCache(cache(ctx))
        .setUpstreamDataSourceFactory(upstream(ctx))
        .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)

    /** For the player: file:// for downloads, the cache for the server. */
    fun forPlayer(ctx: Context): DataSource.Factory = DefaultDataSource.Factory(ctx, cached(ctx))

    /** For covers: also with the token (the server's covers need a login on servers with accounts). */
    fun forImages(ctx: Context): DataSource.Factory = DefaultDataSource.Factory(ctx, upstream(ctx))

    fun url(ctx: Context, t: PhoneTrack): String? = Prefs.server(ctx)?.let { "$it/api/tracks/${t.id}/file" }

    fun artUrl(ctx: Context, t: PhoneTrack): String? =
        OfflineStore.cover(ctx, t.albumId)?.let { Uri.fromFile(it).toString() }
            ?: Prefs.server(ctx)?.takeIf { t.albumId > 0 }?.let { "$it/api/albums/${t.albumId}/art" }

    /** Fully cached (all its bytes). */
    fun isCached(ctx: Context, t: PhoneTrack): Boolean {
        val c = cache(ctx)
        val len = t.size.takeIf { it > 0 } ?: ContentMetadata.getContentLength(c.getContentMetadata(t.cacheKey)).takeIf { it > 0 } ?: return false
        return c.isCached(t.cacheKey, 0, len)
    }

    /** On the phone: downloaded or fully cached. */
    fun isReady(ctx: Context, t: PhoneTrack): Boolean = OfflineStore.file(ctx, t) != null || isCached(ctx, t)

    fun usedBytes(ctx: Context): Long = cache(ctx).cacheSpace

    /** Empty the read-ahead cache (not the downloads). */
    fun clear(ctx: Context) {
        val c = cache(ctx)
        for (key in c.keys.toList()) runCatching { c.removeResource(key) }
    }

    private const val MB = 1024L * 1024L
}
