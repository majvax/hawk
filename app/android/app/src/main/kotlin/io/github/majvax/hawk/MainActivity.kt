package io.github.majvax.hawk

import android.content.Intent
import android.media.AudioManager
import android.view.Surface
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/** Gives the decoder in Rust a Surface to draw on, and Flutter its texture, a [Vault], [Documents], [Pictures], [Notifications], [PhoneAlerts] and [Updates]. */
class MainActivity : FlutterActivity() {
    private var producer: TextureRegistry.SurfaceProducer? = null
    private val documents = Documents(this)
    private var pictures: Pictures? = null
    private var notifications: Notifications? = null
    private var updates: Updates? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        // The volume keys are for the PC's sound, even while it's quiet.
        volumeControlStream = AudioManager.STREAM_MUSIC
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/video").setMethodCallHandler { call, result ->
            when (call.method) {
                "texture" -> result.success(texture(flutterEngine).id())
                "resize" -> {
                    resize(call.argument<Int>("width")!!, call.argument<Int>("height")!!)
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/documents").setMethodCallHandler(documents)
        pictures = Pictures(this)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/clipboard").setMethodCallHandler(pictures)
        val notifier = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/notifications")
        notifications = Notifications(this, notifier).also(notifier::setMethodCallHandler)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/phone-alerts").setMethodCallHandler(PhoneAlerts(this))
        val updater = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/updates")
        updates = Updates(this, updater).also(updater::setMethodCallHandler)
        val vault = Vault(this)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "hawk/vault").setMethodCallHandler { call, result ->
            try {
                when (call.method) {
                    "load" -> result.success(vault.load())
                    "store" -> {
                        vault.store(call.arguments<String>()!!)
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            } catch (error: Exception) {
                result.error("vault", error.message ?: error.toString(), null)
            }
        }
    }

    @Deprecated("Its successor needs another kind of activity than Flutter's.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (!documents.onResult(requestCode, resultCode, data)) super.onActivityResult(requestCode, resultCode, data)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        if (notifications?.onAnswer(requestCode) != true) super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        notifications?.onIntent(intent)
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        setSurface(null)
        producer?.release()
        producer = null
        pictures?.close()
        pictures = null
        notifications = null
        updates?.close()
        updates = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    private fun texture(engine: FlutterEngine): TextureRegistry.SurfaceProducer =
        producer
            ?: engine.renderer.createSurfaceProducer().also {
                it.setSize(1920, 1080)
                it.setCallback(
                    object : TextureRegistry.SurfaceProducer.Callback {
                        override fun onSurfaceAvailable() = setSurface(it.surface)

                        override fun onSurfaceCleanup() = setSurface(null)
                    },
                )
                setSurface(it.surface)
                producer = it
            }

    /** A new size means a new Surface, and waiting for the next keyframe. */
    private fun resize(width: Int, height: Int) {
        val producer = producer ?: return
        if (producer.width == width && producer.height == height) return
        producer.setSize(width, height)
        setSurface(producer.surface)
    }

    /** app/rust/src/video/android.rs; null when there's nowhere to draw. */
    private external fun setSurface(surface: Surface?)

    companion object {
        init {
            System.loadLibrary("hawk_bridge")
        }
    }
}
