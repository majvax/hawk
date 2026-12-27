package io.github.majvax.hawk

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Hears about alerts for as long as the user wants, whether or not the app is
 * open, and shows them. Android has it show a notification of its own
 * meanwhile. What it needs is in [PhoneAlerts].
 */
class AlertsService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private val manager by lazy { getSystemService(NotificationManager::class.java) }
    private val networks by lazy { getSystemService(ConnectivityManager::class.java) }
    private var listening: Listening? = null
    private var config: String? = null

    private val network =
        object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                listening?.again()
            }
        }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, "Listening for alerts", NotificationManager.IMPORTANCE_MIN),
        )
        Notifications.prepare(this)
        networks.registerDefaultNetworkCallback(network)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Android wants this at once, even to stop right after.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(STATUS, status(connected = false), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(STATUS, status(connected = false))
        }
        val wanted = PhoneAlerts.config(this)
        if (wanted == null || intent?.action == LEAVE) {
            finish(leave = intent?.action == LEAVE)
            return START_NOT_STICKY
        }
        if (wanted != config) {
            listening?.end(leave = false)
            config = wanted
            listening = Listening.to(wanted)?.also(::listen)
            if (listening == null) finish(leave = false)
        }
        return START_STICKY
    }

    private fun listen(to: Listening) {
        thread(name = "alerts") {
            while (true) {
                val heard = JSONObject(String(to.next() ?: break))
                // Shown before the next is asked for: until then it isn't let go.
                heard.optJSONObject("alert")?.let(::show)
                if (heard.has("connected")) {
                    val connected = heard.getBoolean("connected")
                    main.post { if (listening === to) manager.notify(STATUS, status(connected)) }
                }
                if (heard.optBoolean("removed")) {
                    main.post { if (listening === to) removed() }
                    to.end(leave = false)
                }
            }
        }
    }

    private fun show(alert: JSONObject) {
        val (machine, title, text) = listOf("machine", "title", "text").map(alert::getString)
        // The same one, sent again, takes its own place.
        val tag = "$machine ${alert.getLong("at")} $text"
        Notifications.show(this, tag, title, text, machine, alert.getLong("at") * 1000)
    }

    /** From the dashboard, or another device. */
    private fun removed() {
        Log.i("hawk", "this phone isn't to be told of alerts any more")
        PhoneAlerts.forget(this)
        finish(leave = false)
    }

    private fun finish(leave: Boolean) {
        listening?.end(leave)
        listening = null
        config = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        networks.unregisterNetworkCallback(network)
        listening?.end(leave = false)
        super.onDestroy()
    }

    private fun status(connected: Boolean): Notification =
        Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle(if (connected) "Listening for alerts" else "Waiting for the relay")
            .setContentIntent(
                PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE),
            )
            .setOngoing(true)
            .setShowWhen(false)
            .build()

    companion object {
        private const val CHANNEL = "listening"
        private const val STATUS = 1
        private const val LEAVE = "io.github.majvax.hawk.LEAVE"

        fun start(context: Context) = send(context, Intent(context, AlertsService::class.java))

        /** Ends it, and has the relay forget this phone. */
        fun leave(context: Context) = send(context, Intent(context, AlertsService::class.java).setAction(LEAVE))

        private fun send(context: Context, intent: Intent) {
            try {
                context.startForegroundService(intent)
            } catch (error: IllegalStateException) {
                // Not allowed from here just now; it starts with the app.
                Log.w("hawk", "can't start listening for alerts", error)
            }
        }
    }
}

/** After the phone started, or the app was updated. */
class StartReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val started = intent.action == Intent.ACTION_BOOT_COMPLETED || intent.action == Intent.ACTION_MY_PACKAGE_REPLACED
        if (started && PhoneAlerts.config(context) != null) AlertsService.start(context)
    }
}
