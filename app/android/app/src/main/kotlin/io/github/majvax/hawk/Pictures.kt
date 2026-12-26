package io.github.majvax.hawk

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.net.Uri
import androidx.core.content.FileProvider
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

/**
 * Pictures on the clipboard, for app/lib/picture_clipboard.dart. Android's
 * holds where they are, not what they are: other apps read ours through the
 * provider in the manifest, which the clipboard lets them.
 */
class Pictures(private val activity: Activity) : MethodChannel.MethodCallHandler {
    private val clipboard = activity.getSystemService(ClipboardManager::class.java)
    private val worker = Executors.newSingleThreadExecutor()

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "read" -> {
                val picture = picture()
                answer(result) { picture?.let(::read) }
            }
            "write" -> {
                val png = call.arguments<ByteArray>()!!
                answer(result) {
                    clipboard.setPrimaryClip(ClipData.newUri(activity.contentResolver, "Picture", write(png)))
                    null
                }
            }
            else -> result.notImplemented()
        }
    }

    /** Where the copied picture is, if one was. */
    private fun picture(): Uri? {
        val clip = clipboard.primaryClip ?: return null
        if (clip.itemCount == 0 || !clip.description.hasMimeType("image/*")) return null
        return clip.getItemAt(0).uri
    }

    private fun read(picture: Uri): ByteArray? =
        activity.contentResolver.openInputStream(picture)?.use { input ->
            val bytes = input.readNBytesUpTo(MOST + 1)
            check(bytes.size <= MOST) { "the picture is too large" }
            bytes
        }

    /** The last one goes: an app that was told of it has read it by now. */
    private fun write(png: ByteArray): Uri {
        val folder = File(activity.cacheDir, "clipboard")
        folder.deleteRecursively()
        folder.mkdirs()
        val file = File(folder, "picture-${System.currentTimeMillis()}.png")
        file.writeBytes(png)
        return FileProvider.getUriForFile(activity, "${activity.packageName}.pictures", file)
    }

    /** Off the main thread: the picture may be on its way from a server. */
    private fun answer(result: MethodChannel.Result, act: () -> Any?) =
        worker.execute {
            try {
                val answer = act()
                activity.runOnUiThread { result.success(answer) }
            } catch (error: Exception) {
                activity.runOnUiThread { result.error("clipboard", error.message ?: error.toString(), null) }
            }
        }

    fun close() = worker.shutdown()

    private companion object {
        const val MOST = 64 * 1024 * 1024
    }
}

/** Its namesake in InputStream needs Android 13. */
private fun java.io.InputStream.readNBytesUpTo(most: Int): ByteArray {
    val all = java.io.ByteArrayOutputStream()
    val part = ByteArray(64 * 1024)
    while (all.size() < most) {
        val read = read(part, 0, minOf(part.size, most - all.size()))
        if (read < 0) break
        all.write(part, 0, read)
    }
    return all.toByteArray()
}
