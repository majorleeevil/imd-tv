package org.imdtv.iptvtv.data.sync

import org.imdtv.iptvtv.R
import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.util.Log
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.imdtv.iptvtv.data.backup.BackupRepository
import org.imdtv.iptvtv.data.security.Secrets
import org.imdtv.iptvtv.data.support.lanAddress
import kotlin.coroutines.resume

enum class SyncRole { OFF, MASTER, FOLLOWER }

/** [key] is the hex key, encrypted with [Secrets]. */
@Serializable
data class FollowerBox(val id: String, val name: String, val key: String, val lastSynced: Long? = null,
                       /** Google Drive: what was last left for it, and the change time of its file last read. */ val driveHash: String? = null, val driveSeen: String? = null)

@Serializable
data class MasterBox(val name: String, val host: String, val port: Int, val followerId: String, val key: String,
                     val lastSynced: Long? = null, val lastHash: String? = null,
                     /** When what was watched here was last sent to it (this box's clock). */ val historyAt: Long = 0,
                     /** The master's clock when it made the settings here: an older copy in Google Drive never goes over them. */ val masterAt: Long = 0,
                     val driveHash: String? = null, val driveSeen: String? = null)

/** This box's sync role and pairings. Per box: never in a backup or a snapshot. */
@Serializable
data class SyncState(val role: SyncRole = SyncRole.OFF, val followers: List<FollowerBox> = emptyList(), val master: MasterBox? = null,
                     val via: SyncVia = SyncVia.LOCAL)

/** A master found on the network. */
data class FoundBox(val name: String, val host: String, val port: Int)

private const val TAG = "IptvSync"
private const val MAX_HISTORY = 8 shl 20
/** Android 14's advertiser wants names unique across service types, and a TV's own services already use its name. */
private const val SERVICE_SUFFIX = " (IMD TV)"
/** The box name in an advertised service name. Android numbers a name it sees taken ("Box (IMD TV) (5)", from an earlier
 *  registration still cached on the network), and a follower then never found its master by name again (#167). */
internal fun advertisedBox(serviceName: String) = serviceName.replace(Regex(" \\(\\d+\\)$"), "").removeSuffix(SERVICE_SUFFIX)

private val stateJson = Json { ignoreUnknownKeys = true; encodeDefaults = true }

/**
 * LAN settings sync (plan 2026-11-17): a master serves its backup + logins, sealed per follower; followers pull it and
 * mirror it on start, on return to the app and every 6 h.
 * Through Google Drive (user, 28 Dec) each side leaves a sealed file per pairing for the other instead: see [DrivePacket].
 */
class SyncManager(
    private val context: Context,
    private val prefs: DataStore<Preferences>,
    private val backup: BackupRepository,
    private val afterMirror: suspend (org.imdtv.iptvtv.data.backup.MirrorResult) -> Unit,
    private val scope: CoroutineScope,
    private val lan: () -> InetAddress? = ::lanAddress,
    /** Google Drive, null while not signed in. */ private val drive: () -> SyncStore? = { null },
) {
    private val stateKey = stringPreferencesKey("sync_state")
    val state: StateFlow<SyncState> = prefs.data.map { stored(it) }.distinctUntilChanged().stateIn(scope, SharingStarted.Eagerly, SyncState())

    /** Master: the pairing whose code is on screen. */
    val pairing = MutableStateFlow<Pairing?>(null)
    /** Follower: the last pull's problem, null when it went fine. */
    val problem = MutableStateFlow<String?>(null)
    val pulling = MutableStateFlow(false)

    private var server: Server? = null
    @get:androidx.annotation.VisibleForTesting internal val served: FoundBox? get() = server?.let { FoundBox(boxName, it.addr.hostAddress!!, it.port) }
    private val pullLock = Mutex()
    private val nsd get() = context.getSystemService(NsdManager::class.java)
    val boxName: String get() = android.provider.Settings.Global.getString(context.contentResolver, "device_name")
        ?.takeIf { it.isNotBlank() } ?: android.os.Build.MODEL

    private fun stored(p: Preferences) = p[stateKey]?.let { runCatching { stateJson.decodeFromString(SyncState.serializer(), it) }.getOrNull() } ?: SyncState()
    private suspend fun current() = stored(prefs.data.first())
    private suspend fun edit(f: (SyncState) -> SyncState) = prefs.edit { p -> p[stateKey] = stateJson.encodeToString(SyncState.serializer(), f(stored(p))) }

    /** Once per process: the master's server follows the role, as does the follower's 6 h worker. */
    fun start() {
        scope.launch {
            // The stored role, not [state]'s placeholder Off first (that would cancel the follower's worker).
            prefs.data.map { stored(it).let { s -> s.role to s.via } }.distinctUntilChanged().collect { (role, via) ->
                if (role == SyncRole.MASTER && via.local) startServer() else stopServer()
                // runCatching: JVM tests boot the app without WorkManager.
                runCatching { if (role == SyncRole.FOLLOWER || role == SyncRole.MASTER && via.drive) org.imdtv.iptvtv.work.SyncWorker.schedule(context) else org.imdtv.iptvtv.work.SyncWorker.cancel(context) }
                    .onFailure { Log.w(TAG, "Sync worker not (un)scheduled", it) }
            }
        }
    }

    /** The app came to the front: a master re-advertises if its address changed; a follower pulls. */
    fun onForeground() {
        scope.launch {
            val s = current()
            when (s.role) {
                SyncRole.MASTER -> {
                    if (s.via.local) restartIfMoved()
                    if (s.via.drive) { kotlinx.coroutines.delay(20_000); shareThroughDrive() } // after the app's own start
                }
                SyncRole.FOLLOWER -> pull()
                SyncRole.OFF -> Unit
            }
        }
    }

    /** The app left the screen: a follower sends what was watched here, so the master has it when someone carries on there. [saving]: the position being written. */
    fun onBackground(saving: kotlinx.coroutines.Job?) {
        scope.launch {
            saving?.join()
            if (current().role == SyncRole.MASTER) return@launch shareThroughDrive()
            pullLock.withLock {
                val m = current().master?.takeIf { current().role == SyncRole.FOLLOWER } ?: return@withLock
                val key = Secrets.decrypt(m.key)?.unhex() ?: return@withLock
                val via = current().via
                val sent = if (via.local) shareHistory(m, key) else null
                val hash = if (sent == null && via.drive) try { drive()?.let { leaveHistory(it, m, key, it.syncFiles()) } }
                    catch (e: CancellationException) { throw e } catch (e: Exception) { Log.w(TAG, "Watch history not left in Google Drive: $e"); null } else null
                edit { s -> if (s.master?.followerId == m.followerId) s.copy(master = s.master.copy(historyAt = sent ?: s.master.historyAt, driveHash = hash ?: s.master.driveHash)) else s }
            }
        }
    }

    /** The master's history entries this follower already has (or had, and removed). */
    private val seenFile = java.io.File(context.filesDir, "sync_seen")

    /** Watch history both ways; returns the new [MasterBox.historyAt], null when it failed (quietly: what wasn't sent goes next time). */
    private suspend fun shareHistory(m: MasterBox, key: ByteArray): Long? {
        val t0 = System.currentTimeMillis()
        try {
            val mine = seal(key, encodeHistory(backup.history(m.historyAt)).toByteArray())
            val (status, body) = request(m.host, m.port, SyncPath.HISTORY, mapOf("X-Follower" to m.followerId), mine)
            if (status != 200) return m.historyAt.also { Log.i(TAG, "Watch history not taken ($status)") } // 404: a master before 1.3
            merge(decodeHistory(String(open(key, body))), seenFile)
            Log.i(TAG, "Watch history: sent ${mine.size} B, got ${body.size} B in ${System.currentTimeMillis() - t0} ms")
            return t0
        } catch (e: CancellationException) { throw e } catch (e: Exception) {
            Log.w(TAG, "Watch history not shared: $e")
            return null
        }
    }

    private suspend fun merge(theirs: List<SHistory>, seenFile: java.io.File) {
        val seen = withContext(Dispatchers.IO) { if (seenFile.exists()) seenFile.readLines().toSet() else emptySet() }
        val known = backup.mergeHistory(theirs, seen)
        withContext(Dispatchers.IO) { seenFile.writeText(known.joinToString("\n")) }
    }

    // --- Google Drive ---

    /** Every 6 h and Sync Now, whichever this box is. */
    suspend fun syncNow(force: Boolean = false) = if (current().role == SyncRole.MASTER) shareThroughDrive() else pull(force)

    /** Master: takes in what each follower left, then leaves them this box's settings and history when they changed. */
    private suspend fun shareThroughDrive() = pullLock.withLock {
        val s = current()
        if (s.role != SyncRole.MASTER || !s.via.drive || s.followers.isEmpty()) return@withLock
        val store = drive() ?: return@withLock run { problem.value = context.getString(R.string.sync_drive_signed_out) }
        pulling.value = true
        try {
            val files = store.syncFiles()
            val read = s.followers.map { f ->
                val file = files.find { it.name == boxFile(f.id) }?.takeIf { it.changed != f.driveSeen } ?: return@map f
                try {
                    val p = openPacket(Secrets.decrypt(f.key)!!.unhex(), store.readSync(file.id))
                    merge(p.history, java.io.File(context.filesDir, "sync_seen_${f.id}"))
                    f.copy(name = cleanName(p.name, f.name), lastSynced = maxOf(p.at, f.lastSynced ?: 0), driveSeen = file.changed)
                } catch (e: CancellationException) { throw e } catch (e: IOException) { throw e }
                catch (e: Exception) { Log.w(TAG, "A follower's file can't be read", e); f } // the others go on
            }
            val at = System.currentTimeMillis()
            val snapshot = encodeSnapshot(backup.syncSnapshot(withProgress = false))
            val history = backup.history(0)
            val hash = sha256((snapshot + encodeHistory(history)).toByteArray())
            read.forEach { f ->
                val file = files.find { it.name == masterFile(f.id) }
                val key = Secrets.decrypt(f.key)?.unhex()
                // Removed, or Google Drive switched off, while this ran: nothing is left behind for it.
                val wanted = current().let { it.via.drive && it.followers.any { o -> o.id == f.id } }
                val left = key != null && wanted && (f.driveHash != hash || file == null)
                if (left) store.writeSync(masterFile(f.id), sealPacket(key!!, DrivePacket(boxName, at, snapshot, history)), file?.id)
                edit { n -> n.copy(followers = n.followers.map { if (it.id == f.id) it.copy(name = f.name, lastSynced = maxOf(f.lastSynced ?: 0, it.lastSynced ?: 0).takeIf { t -> t > 0 },
                    driveSeen = f.driveSeen, driveHash = if (left) hash else it.driveHash) else it }) }
            }
            Log.i(TAG, "Google Drive: ${read.size} follower(s) in ${System.currentTimeMillis() - at} ms")
            problem.value = null
        } catch (e: CancellationException) { throw e } catch (e: Exception) { failed(e) } finally { pulling.value = false }
    }

    private fun failed(e: Exception) {
        Log.w(TAG, "Sync failed", e)
        problem.value = (e as? org.imdtv.iptvtv.data.backup.BackupException)?.localized(context) ?: context.getString(R.string.set_b_sync_failed, e.message ?: e::class.simpleName ?: "")
    }

    /** Follower: its whole history, when that or the master's copy here changed; returns the new [MasterBox.driveHash]. */
    private suspend fun leaveHistory(store: SyncStore, m: MasterBox, key: ByteArray, files: List<SyncFile>): String {
        val history = backup.history(0)
        val hash = sha256("${m.masterAt} ${encodeHistory(history)}".toByteArray())
        val file = files.find { it.name == boxFile(m.followerId) }
        if (hash != m.driveHash || file == null) store.writeSync(boxFile(m.followerId), sealPacket(key, DrivePacket(boxName, System.currentTimeMillis(), history = history)), file?.id)
        return hash
    }

    /** Follower: the master's copy in Google Drive. Null when there is none (the problem says so), else [m] brought up to date and what couldn't be copied. */
    private suspend fun pullFromDrive(m: MasterBox, key: ByteArray, force: Boolean, onPlaylist: (org.imdtv.iptvtv.data.backup.BPlaylist) -> Unit, onStage: (org.imdtv.iptvtv.data.repo.SyncStage) -> Unit): Pair<MasterBox, String?>? {
        val store = drive() ?: return null.also { problem.value = context.getString(R.string.sync_drive_signed_out) }
        val files = store.syncFiles()
        val file = files.find { it.name == masterFile(m.followerId) } ?: return null.also { problem.value = context.getString(R.string.sync_drive_none) }
        var at = m
        var notCopied: String? = null
        if (force || file.changed != m.driveSeen) {
            val p = openPacket(key, store.readSync(file.id))
            val snapshot = p.snapshot ?: throw IOException("not a master's file")
            // Older than what the home network brought: only what was watched counts.
            if (p.at >= m.masterAt) {
                val hash = sha256(snapshot.toByteArray())
                if (force || hash != m.lastHash) notCopied = apply(snapshot, onPlaylist, onStage)
                at = at.copy(name = if (m.host.isEmpty()) cleanName(p.name, m.name) else m.name, lastHash = hash.takeIf { notCopied == null }, masterAt = p.at)
            }
            merge(p.history, seenFile)
            at = at.copy(driveSeen = file.changed.takeIf { notCopied == null })
        }
        return at.copy(driveHash = leaveHistory(store, at, key, files)) to notCopied
    }

    /** Mirrors the master's snapshot here; returns what couldn't be copied, in words. */
    private suspend fun apply(json: String, onPlaylist: (org.imdtv.iptvtv.data.backup.BPlaylist) -> Unit, onStage: (org.imdtv.iptvtv.data.repo.SyncStage) -> Unit): String? {
        val t1 = System.currentTimeMillis()
        val r = backup.mirror(decodeSnapshot(json), onPlaylist, onStage) {}
        val t2 = System.currentTimeMillis()
        afterMirror(r)
        Log.i(TAG, "Copied ${json.length} characters: apply ${t2 - t1} ms, after ${System.currentTimeMillis() - t2} ms (guide changed: ${r.guideChanged})")
        // With a playlist left out the copy isn't remembered as done, so the next pull tries again.
        return r.failed.takeIf { it.isNotEmpty() }?.let { context.getString(R.string.set_b_not_copied, it.joinToString()) }
    }

    /** Master: a pairing for a box elsewhere. The code is shown once and is the key, so it is never stored or sent. */
    suspend fun addByCode(): String {
        val code = newSyncCode()
        edit { s -> s.copy(followers = s.followers + FollowerBox(codeId(code), context.getString(R.string.set_b_a_box), Secrets.encrypt(codeKey(code))!!)) }
        scope.launch { shareThroughDrive() }
        return code
    }

    /** Follower: pairs with the master that made [typed], once its file is there and opens with it; returns its name. */
    suspend fun pairByCode(typed: String, pullNow: Boolean = true): String? {
        val code = syncCode(typed) ?: return null
        val name = try {
            val store = drive() ?: return null
            val file = store.syncFiles().find { it.name == masterFile(codeId(code)) } ?: return null
            cleanName(openPacket(codeKey(code).unhex(), store.readSync(file.id)).name, context.getString(R.string.set_b_a_box))
        } catch (e: CancellationException) { throw e } catch (e: Exception) { Log.w(TAG, "Pairing by code failed", e); return null }
        seenFile.delete()
        edit { it.copy(master = MasterBox(name, "", 0, codeId(code), Secrets.encrypt(codeKey(code))!!)) }
        problem.value = null
        if (pullNow) scope.launch { pull() }
        return name
    }

    suspend fun setVia(v: SyncVia) {
        val old = current()
        edit { it.copy(via = v) }
        problem.value = null
        if (old.via.drive && !v.drive) clearDrive(old)
        else if (v.drive && !old.via.drive) scope.launch { syncNow() }
    }

    /** Takes [s]'s files out of Google Drive (best effort: they are sealed, and the keys are gone with the pairing). */
    private fun clearDrive(s: SyncState) {
        if (!s.via.drive) return
        val names = if (s.role == SyncRole.MASTER) s.followers.flatMap { listOf(masterFile(it.id), boxFile(it.id)) } else listOfNotNull(s.master?.let { boxFile(it.followerId) })
        if (s.role == SyncRole.MASTER) s.followers.forEach { java.io.File(context.filesDir, "sync_seen_${it.id}").delete() }
        if (names.isNotEmpty()) scope.launch { pullLock.withLock {
            try { drive()?.let { d -> d.syncFiles().filter { it.name in names }.forEach { d.deleteSync(it.id) } } }
            catch (e: CancellationException) { throw e } catch (e: Exception) { Log.w(TAG, "Sync files not removed from Google Drive: $e") }
        } }
    }

    /** A new role forgets the old pairings. */
    suspend fun setRole(r: SyncRole) { val old = current(); if (old.role != r) { edit { SyncState(role = r, via = it.via) }; problem.value = null; clearDrive(old) } }
    suspend fun removeFollower(id: String) { val old = current(); edit { s -> s.copy(followers = s.followers.filter { it.id != id }) }; clearDrive(old.copy(followers = old.followers.filter { it.id == id })) }
    suspend fun forgetMaster() { val old = current(); edit { it.copy(master = null) }; clearDrive(old) }

    // --- Master ---

    // Synchronized: start() and onForeground() both run at launch, and each made a server (advertised twice, "(2)"; Frazer, 22 Dec).
    @Synchronized private fun startServer() {
        if (server != null) return
        val addr = lan() ?: return Log.w(TAG, "No LAN address; not serving").let { }
        server = runCatching { Server(addr) }.onFailure { Log.w(TAG, "Sync server failed", it) }.getOrNull()
    }

    @Synchronized private fun restartIfMoved() { if (server?.addr != lan()) { stopServer(); startServer() } }
    @Synchronized private fun stopServer() { server?.stop(); server = null; pairing.value = null }

    private inner class Server(val addr: InetAddress) {
        private val socket = ServerSocket(0, 4, addr)
        val port get() = socket.localPort
        private val reg = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) = Log.i(TAG, "Advertised as ${info.serviceName}").let { }
            override fun onRegistrationFailed(info: NsdServiceInfo, code: Int) = Log.w(TAG, "NSD register failed $code").let { }
            override fun onServiceUnregistered(info: NsdServiceInfo) = Unit
            override fun onUnregistrationFailed(info: NsdServiceInfo, code: Int) = Unit
        }

        init {
            Thread({ loop() }, "sync-server").apply { isDaemon = true }.start()
            // Not advertised, a paired follower still reaches it at the address it knows.
            runCatching { nsd.registerService(NsdServiceInfo().apply { serviceName = boxName + SERVICE_SUFFIX; serviceType = SYNC_SERVICE; port = socket.localPort },
                NsdManager.PROTOCOL_DNS_SD, reg) }.onFailure { Log.w(TAG, "Not advertised", it) }
        }

        fun stop() { runCatching { nsd.unregisterService(reg) }; runCatching { socket.close() } }

        private fun loop() {
            while (!socket.isClosed) {
                val c = try { socket.accept() } catch (e: IOException) { continue /* closed */ }
                // A thread each: a history merge waiting on a guide import's write held up every hello and pull (1.3.0).
                Thread({
                    try { c.use { handle(it) } } catch (e: IOException) { /* a client went away */ }
                    catch (e: Exception) { Log.w(TAG, "Sync request failed", e) }
                }, "sync-request").apply { isDaemon = true }.start()
            }
        }

        private fun handle(c: Socket) {
            c.soTimeout = 5000
            val inp = c.getInputStream()
            val head = StringBuilder()
            while (head.length < 8192 && !head.endsWith("\r\n\r\n")) { val b = inp.read(); if (b < 0) break; head.append(b.toChar()) }
            val out = c.getOutputStream()
            fun reply(code: String, body: ByteArray = ByteArray(0), extra: String = "") {
                out.write("HTTP/1.1 $code\r\nContent-Length: ${body.size}\r\nCache-Control: no-store\r\nConnection: close\r\n$extra\r\n".toByteArray())
                out.write(body); out.flush()
            }
            val r = parseSyncRequest(head.toString()) ?: return reply("404 Not Found")
            when (r.path) {
                SyncPath.HELLO -> {
                    pairing.value = Pairing(cleanName(runCatching { java.net.URLDecoder.decode(r.headers["x-name"].orEmpty(), "UTF-8") }.getOrNull(), context.getString(R.string.set_b_a_box)))
                    reply("200 OK")
                }
                SyncPath.PAIR -> {
                    val p = pairing.value
                    if (p == null || !p.tryCode(r.headers["x-code"].orEmpty())) {
                        if (p != null && !p.open) pairing.value = null
                        return reply("403 Forbidden")
                    }
                    pairing.value = null
                    val id = newFollowerId()
                    val key = newSyncKey().hex()
                    runBlocking { edit { s -> s.copy(followers = s.followers + FollowerBox(id, p.followerName, Secrets.encrypt(key)!!)) } }
                    reply("200 OK", "$id $key".toByteArray())
                }
                SyncPath.SNAPSHOT -> {
                    val f = runBlocking { current() }.followers.find { it.id == r.headers["x-follower"] } ?: return reply("403 Forbidden")
                    val key = Secrets.decrypt(f.key)?.unhex() ?: return reply("403 Forbidden")
                    val at = "X-At: ${System.currentTimeMillis()}\r\n"
                    val json = runBlocking { encodeSnapshot(backup.syncSnapshot(withProgress = "x-history" !in r.headers)) }.toByteArray()
                    val hash = sha256(json)
                    runBlocking { edit { s -> s.copy(followers = s.followers.map { if (it.id == f.id) it.copy(lastSynced = System.currentTimeMillis(),
                        // It takes something newer than its copy in Google Drive from here: that copy is dated again, even if the settings go back to what it holds.
                        driveHash = it.driveHash.takeIf { _ -> r.headers["x-hash"] == hash }) else it }) } }
                    if (hash == r.headers["x-hash"]) reply("304 Not Modified", extra = at)
                    else reply("200 OK", seal(key, json), "Content-Type: application/octet-stream\r\nX-Hash: $hash\r\n$at")
                }
                SyncPath.HISTORY -> {
                    val f = runBlocking { current() }.followers.find { it.id == r.headers["x-follower"] } ?: return reply("403 Forbidden")
                    val key = Secrets.decrypt(f.key)?.unhex() ?: return reply("403 Forbidden")
                    val size = r.headers["content-length"]?.toIntOrNull()?.takeIf { it in 28..MAX_HISTORY } ?: return reply("400 Bad Request")
                    val sealed = ByteArray(size).also { java.io.DataInputStream(inp).readFully(it) }
                    val theirs = decodeHistory(String(runCatching { open(key, sealed) }.getOrNull() ?: return reply("403 Forbidden")))
                    val mine = runBlocking { backup.mergeHistory(theirs); encodeHistory(backup.history(0)) }
                    reply("200 OK", seal(key, mine.toByteArray()), "Content-Type: application/octet-stream\r\n")
                }
            }
        }
    }

    // --- Follower ---

    /** Masters advertising on the network, resolved one at a time (older Android allows one resolve at once). */
    fun browse(): Flow<List<FoundBox>> = callbackFlow {
        val found = linkedMapOf<String, FoundBox>()
        val queue = kotlinx.coroutines.channels.Channel<NsdServiceInfo>(kotlinx.coroutines.channels.Channel.UNLIMITED)
        val resolver = launch {
            for (info in queue) resolve(info)?.let { if (it.name != boxName) synchronized(found) { found[it.name] = it; trySend(found.values.toList()) } }
        }
        val listener = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(info: NsdServiceInfo) { queue.trySend(info) }
            override fun onServiceLost(info: NsdServiceInfo) = synchronized(found) { if (found.remove(advertisedBox(info.serviceName)) != null) trySend(found.values.toList()) }.let { }
            override fun onDiscoveryStarted(type: String) = Unit
            override fun onDiscoveryStopped(type: String) = Unit
            override fun onStartDiscoveryFailed(type: String, code: Int) { Log.w(TAG, "NSD discovery failed $code"); close() }
            override fun onStopDiscoveryFailed(type: String, code: Int) = Unit
        }
        trySend(emptyList())
        nsd.discoverServices(SYNC_SERVICE, NsdManager.PROTOCOL_DNS_SD, listener)
        awaitClose { resolver.cancel(); runCatching { nsd.stopServiceDiscovery(listener) } }
    }

    @Suppress("DEPRECATION") // resolveService: the replacement needs API 34
    private suspend fun resolve(info: NsdServiceInfo): FoundBox? = withTimeoutOrNull(5000) {
        suspendCancellableCoroutine { k ->
            nsd.resolveService(info, object : NsdManager.ResolveListener {
                override fun onResolveFailed(i: NsdServiceInfo, code: Int) { if (k.isActive) k.resume(null) }
                override fun onServiceResolved(i: NsdServiceInfo) {
                    val host = i.host?.hostAddress
                    if (k.isActive) k.resume(host?.let { FoundBox(advertisedBox(i.serviceName), it, i.port) })
                }
            })
        }
    }

    /** [hash] and [at] (the master's clock; masters before 1.4 don't say) come with a snapshot. */
    private class Answer(val status: Int, val body: ByteArray, val hash: String?, val at: Long?) { operator fun component1() = status; operator fun component2() = body }

    private suspend fun request(host: String, port: Int, path: SyncPath, headers: Map<String, String>, body: ByteArray = ByteArray(0)): Answer =
        withContext(Dispatchers.IO) {
            val c = URL("http", host, port, path.path).openConnection() as HttpURLConnection
            try {
                c.requestMethod = path.method; c.connectTimeout = 5000; c.readTimeout = 30_000; c.useCaches = false
                headers.forEach { (k, v) -> c.setRequestProperty(k, v) }
                if (path.method == "POST") { c.doOutput = true; c.setFixedLengthStreamingMode(body.size); c.outputStream.use { it.write(body) } }
                val code = c.responseCode
                Answer(code, if (code == 200) c.inputStream.use { it.readBytes() } else ByteArray(0), c.getHeaderField("X-Hash"), c.getHeaderField("X-At")?.toLongOrNull())
            } finally { c.disconnect() }
        }

    /** Asks [m] to show a pairing code. */
    suspend fun hello(m: FoundBox): Boolean = runCatching { request(m.host, m.port, SyncPath.HELLO, mapOf("X-Name" to java.net.URLEncoder.encode(boxName, "UTF-8"))).status == 200 }.getOrDefault(false)

    /** Sends the code typed in; on success [m] becomes this box's master and a first pull runs ([pullNow] false: the caller does it). */
    suspend fun pair(m: FoundBox, code: String, pullNow: Boolean = true): Boolean {
        val (status, body) = runCatching { request(m.host, m.port, SyncPath.PAIR, mapOf("X-Name" to boxName, "X-Code" to code)) }.getOrNull() ?: return false
        if (status != 200) return false
        val (id, key) = String(body).split(' ').takeIf { it.size == 2 } ?: return false
        seenFile.delete()
        edit { it.copy(master = MasterBox(m.name, m.host, m.port, id, Secrets.encrypt(key)!!)) }
        problem.value = null
        if (pullNow) scope.launch { pull() }
        return true
    }

    /** Pulls and mirrors the master's snapshot; quiet when the master can't be reached (the problem shows on its row). [force]: even if unchanged. */
    suspend fun pull(force: Boolean = false, onPlaylist: (org.imdtv.iptvtv.data.backup.BPlaylist) -> Unit = {}, onStage: (org.imdtv.iptvtv.data.repo.SyncStage) -> Unit = {}) = pullLock.withLock {
        val m = current().master?.takeIf { current().role == SyncRole.FOLLOWER } ?: return@withLock
        val key = Secrets.decrypt(m.key)?.unhex() ?: return@withLock run { problem.value = context.getString(R.string.set_b_pair_again) }
        pulling.value = true
        try {
            val via = current().via
            val headers = mapOf("X-Follower" to m.followerId, "X-Hash" to (m.lastHash?.takeIf { !force } ?: ""), "X-History" to "1")
            var at = m
            var notCopied: String? = null
            val res = if (!via.local) null else runCatching { request(m.host, m.port, SyncPath.SNAPSHOT, headers) }.getOrNull()
                ?: run {
                    // The master's address or port changed (DHCP, app restart): find it again by name.
                    val name = advertisedBox(m.name) // paired before #167, the stored name may carry the number
                    val found = try { withTimeoutOrNull(8000) { browse().first { l -> l.any { it.name == name } }.first { it.name == name } } }
                        catch (e: CancellationException) { throw e } catch (e: Exception) { Log.w(TAG, "Not looked for on the network", e); null }
                    found?.let { f ->
                        at = m.copy(host = f.host, port = f.port)
                        runCatching { request(f.host, f.port, SyncPath.SNAPSHOT, headers) }.getOrNull()
                    }
                }
            if (res == null) {
                if (!via.drive) return@withLock run { problem.value = context.getString(R.string.set_b_unreachable, m.name) }
                val (now, missed) = pullFromDrive(m, key, force, onPlaylist, onStage) ?: return@withLock
                at = now; notCopied = missed
            } else {
                when (res.status) {
                    304 -> Unit
                    200 -> { notCopied = apply(String(open(key, res.body)), onPlaylist, onStage); at = at.copy(lastHash = res.hash.takeIf { notCopied == null }) }
                    403 -> return@withLock run { problem.value = context.getString(R.string.set_b_no_longer_allows, m.name) }
                    else -> return@withLock run { problem.value = context.getString(R.string.set_b_sync_failed_status, m.name, res.status) }
                }
                at = at.copy(masterAt = res.at ?: System.currentTimeMillis())
                at = at.copy(historyAt = shareHistory(at, key) ?: at.historyAt) // after the mirror: titles of a new playlist are here now
            }
            val done = at.copy(lastSynced = System.currentTimeMillis())
            edit { s -> if (s.master?.followerId == m.followerId) s.copy(master = done) else s }
            problem.value = notCopied
        } catch (e: Exception) {
            if (e is CancellationException) throw e
            failed(e)
        } finally {
            pulling.value = false
        }
    }
}

/** Shown on the master's screen: printable, one line, short. */
internal fun cleanName(s: String?, fallback: String = "A box") = s.orEmpty().filter { !it.isISOControl() }.trim().take(40).ifEmpty { fallback }
