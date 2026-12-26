package io.github.majvax.hawk

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/**
 * The system's file dialogs, for app/lib/local_files.dart. Rust reads and
 * writes the files (app/rust/src/files.rs), by descriptors it then owns.
 */
class Documents(private val activity: Activity) : MethodChannel.MethodCallHandler {
    private var asking: MethodChannel.Result? = null

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "open" ->
                ask(
                    OPEN,
                    Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true),
                    result,
                )
            "save" ->
                ask(
                    SAVE,
                    Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        // Any other type could add an extension of its own.
                        .setType("application/octet-stream")
                        .putExtra(Intent.EXTRA_TITLE, call.arguments<String>()),
                    result,
                )
            "discard" ->
                answer(result) {
                    DocumentsContract.deleteDocument(activity.contentResolver, Uri.parse(call.arguments<String>()))
                    null
                }
            else -> result.notImplemented()
        }
    }

    private fun ask(code: Int, dialog: Intent, result: MethodChannel.Result) {
        asking?.success(null)
        asking = result
        try {
            @Suppress("DEPRECATION") // Its successor needs another kind of activity than Flutter's.
            activity.startActivityForResult(dialog, code)
        } catch (error: Exception) {
            asking = null
            result.error("documents", error.message ?: error.toString(), null)
        }
    }

    /** True if it was the answer to one of these dialogs. */
    fun onResult(code: Int, resultCode: Int, data: Intent?): Boolean {
        if (code != OPEN && code != SAVE) return false
        val result = asking ?: return true
        asking = null
        val chosen = data.takeIf { resultCode == Activity.RESULT_OK }
        answer(result) {
            if (code == SAVE) {
                chosen?.data?.let { mapOf("uri" to it.toString(), "descriptor" to descriptor(it, "w")) }
            } else {
                val several = chosen?.clipData
                val files = if (several != null) List(several.itemCount) { several.getItemAt(it).uri } else listOfNotNull(chosen?.data)
                files.map { mapOf("name" to name(it), "descriptor" to descriptor(it, "r")) }
            }
        }
        return true
    }

    private fun answer(result: MethodChannel.Result, act: () -> Any?) {
        val answer =
            try {
                act()
            } catch (error: Exception) {
                return result.error("documents", error.message ?: error.toString(), null)
            }
        result.success(answer)
    }

    private fun descriptor(file: Uri, mode: String): Int =
        checkNotNull(activity.contentResolver.openFileDescriptor(file, mode)) { "the file can't be opened" }.detachFd()

    private fun name(file: Uri): String =
        activity.contentResolver.query(file, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        } ?: "file"

    private companion object {
        const val OPEN = 1
        const val SAVE = 2
    }
}
