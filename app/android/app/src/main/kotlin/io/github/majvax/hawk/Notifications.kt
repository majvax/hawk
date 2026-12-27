package io.github.majvax.hawk

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/** The system's notifications, for app/lib/notifications.dart. */
class Notifications(private val activity: Activity, private val channel: MethodChannel) : MethodChannel.MethodCallHandler {
    private val manager = activity.getSystemService(NotificationManager::class.java)
    private var asking: MethodChannel.Result? = null

    /** What the app was opened with, until Dart asks. */
    private var opened = activity.intent?.getStringExtra(OPEN)

    init {
        prepare(activity)
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "allow" -> allow(result)
            "show" -> {
                show(activity, call.argument("tag")!!, call.argument("title")!!, call.argument("body")!!, call.argument("open")!!)
                result.success(null)
            }
            "opened" -> {
                result.success(opened)
                opened = null
            }
            else -> result.notImplemented()
        }
    }

    /** From Android 13 it asks, twice at most; after that only its settings change it. */
    private fun allow(result: MethodChannel.Result) {
        val granted =
            Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        if (granted) return result.success(manager.areNotificationsEnabled())
        asking?.success(false)
        asking = result
        activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), ASK)
    }

    /** True if it was the answer to that. */
    fun onAnswer(code: Int): Boolean {
        if (code != ASK) return false
        asking?.success(manager.areNotificationsEnabled())
        asking = null
        return true
    }

    fun onIntent(intent: Intent) {
        intent.getStringExtra(OPEN)?.let { channel.invokeMethod("pressed", it) }
    }

    companion object {
        private const val ALERTS = "alerts"
        private const val OPEN = "open"
        private const val ASK = 3

        fun prepare(context: Context) {
            val channel = NotificationChannel(ALERTS, "Alerts", NotificationManager.IMPORTANCE_HIGH)
            context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        }

        /** [at] is when it happened, in milliseconds. */
        fun show(context: Context, tag: String, title: String, body: String, open: String, at: Long = System.currentTimeMillis()) {
            val pressed =
                PendingIntent.getActivity(
                    context,
                    tag.hashCode(),
                    Intent(context, MainActivity::class.java).setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP).putExtra(OPEN, open),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            val notification =
                Notification.Builder(context, ALERTS)
                    .setSmallIcon(R.drawable.notification)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setStyle(Notification.BigTextStyle().bigText(body))
                    .setWhen(at)
                    .setShowWhen(true)
                    .setContentIntent(pressed)
                    .setAutoCancel(true)
                    .build()
            context.getSystemService(NotificationManager::class.java).notify(tag, 0, notification)
        }
    }
}
