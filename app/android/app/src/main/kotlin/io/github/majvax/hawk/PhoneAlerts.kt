package io.github.majvax.hawk

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import org.json.JSONObject

/**
 * Turns [AlertsService] on and off, for app/lib/phone_alerts.dart. While it's
 * on, its relay and its token are kept, encrypted.
 */
class PhoneAlerts(private val activity: Activity) : MethodChannel.MethodCallHandler {
    init {
        // It may have been stopped by the system, or by the user.
        if (config(activity) != null) AlertsService.start(activity)
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "state" ->
                result.success(
                    mapOf(
                        "phone" to "${Build.MANUFACTURER.replaceFirstChar(Char::uppercase)} ${Build.MODEL}",
                        "way" to config(activity)?.let { JSONObject(it).optString("way") },
                        "unlimited" to isUnlimited(),
                    ),
                )
            "start" -> {
                Vault(activity, ENTRY).store(call.arguments<String>()!!)
                AlertsService.start(activity)
                result.success(null)
            }
            "leave" -> {
                if (config(activity) != null) {
                    AlertsService.leave(activity)
                    forget(activity)
                }
                result.success(null)
            }
            "unlimit" -> {
                askUnlimited()
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    private fun isUnlimited(): Boolean =
        activity.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(activity.packageName)

    /** Otherwise a phone that lies still only hears from the relay now and then. */
    @SuppressLint("BatteryLife")
    private fun askUnlimited() {
        val asking =
            Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${activity.packageName}"))
        try {
            activity.startActivity(asking)
        } catch (error: ActivityNotFoundException) {
            activity.startActivity(Intent(Settings.ACTION_SETTINGS))
        }
    }

    companion object {
        private const val ENTRY = "alerts"

        /** Null while it's off. */
        fun config(context: Context): String? = Vault(context, ENTRY).load()

        fun forget(context: Context) = Vault(context, ENTRY).clear()
    }
}
