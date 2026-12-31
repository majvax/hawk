package io.github.majvax.hawk

import android.annotation.SuppressLint
import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

/**
 * Hands Android the new version that Rust fetched and checked
 * (app/rust/src/update.rs), for app/lib/app_updates.dart. Android takes it only
 * if it's signed with the key this one was, and asks the first time.
 */
class Updates(private val activity: Activity, private val channel: MethodChannel) : MethodChannel.MethodCallHandler {
    private val folder = File(activity.cacheDir, "update")
    private val installer = activity.packageManager.packageInstaller
    private val worker = Executors.newSingleThreadExecutor()
    private val receiver =
        object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) = onStatus(intent)
        }

    init {
        setFolder(folder.path.toByteArray())
        ContextCompat.registerReceiver(activity, receiver, IntentFilter(STATUS), ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    fun close() {
        activity.unregisterReceiver(receiver)
        worker.shutdown()
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "install" ->
                worker.execute {
                    val failed = runCatching(::install).exceptionOrNull()
                    activity.runOnUiThread {
                        if (failed == null) result.success(null) else result.error("updates", failed.message ?: "$failed", null)
                    }
                }
            "open" ->
                try {
                    val link = call.arguments<String>()!!
                    require(link.startsWith("https://")) { "that isn't a link to open" }
                    activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
                    result.success(null)
                } catch (error: Exception) {
                    result.error("updates", error.message ?: "$error", null)
                }
            else -> result.notImplemented()
        }
    }

    /** What comes of it is told to [onStatus]. If it works, this app is closed. */
    @SuppressLint("RequestInstallPackagesPolicy")
    private fun install() {
        val file = File(folder, FILE)
        // Those nobody answered.
        installer.mySessions.forEach { installer.abandonSession(it.sessionId) }
        val about = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        about.setAppPackageName(activity.packageName)
        about.setSize(file.length())
        // Once this app has updated itself, it was agreed to.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            about.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        val id = installer.createSession(about)
        installer.openSession(id).use { session ->
            session.openWrite(FILE, 0, file.length()).use { out ->
                file.inputStream().use { it.copyTo(out) }
                session.fsync(out)
            }
            // Android adds what came of it.
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            val status = Intent(STATUS).setPackage(activity.packageName)
            session.commit(PendingIntent.getBroadcast(activity, id, status, flags).intentSender)
        }
    }

    private fun onStatus(intent: Intent) {
        val problem =
            when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
                PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                    IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java)?.let(activity::startActivity)
                    return
                }
                // They said no.
                PackageInstaller.STATUS_SUCCESS, PackageInstaller.STATUS_FAILURE_ABORTED -> return
                PackageInstaller.STATUS_FAILURE_CONFLICT, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE ->
                    "Android won't put it over this copy, which may be signed with another key: uninstall this one first"
                PackageInstaller.STATUS_FAILURE_STORAGE -> "the phone's storage is full"
                PackageInstaller.STATUS_FAILURE_BLOCKED -> "this phone doesn't let Hawk install it"
                else -> intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "Android didn't install it"
            }
        channel.invokeMethod("failed", problem)
    }

    /** Where Rust puts it, as [FILE]. */
    private external fun setFolder(path: ByteArray)

    private companion object {
        const val STATUS = "io.github.majvax.hawk.UPDATE_STATUS"
        const val FILE = "hawk.apk"
    }
}
