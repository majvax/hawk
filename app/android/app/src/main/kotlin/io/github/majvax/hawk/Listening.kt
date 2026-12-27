package io.github.majvax.hawk

/**
 * A connection to the relay that hears about alerts (app/rust/src/listen.rs).
 * One thread calls [next] until it's over; the rest may come from any.
 */
class Listening private constructor(private var listener: Long) {
    /** What's next, as JSON: it waits for it. Null once it's over, and then it's never to be called again. */
    fun next(): ByteArray? {
        val heard = next(listener)
        if (heard == null) free()
        return heard
    }

    /** The network changed. */
    @Synchronized
    fun again() {
        if (listener != 0L) again(listener)
    }

    /** [leave] has the relay forget this phone. */
    @Synchronized
    fun end(leave: Boolean) {
        if (listener != 0L) end(listener, leave)
    }

    @Synchronized
    private fun free() {
        free(listener)
        listener = 0
    }

    private external fun next(listener: Long): ByteArray?

    private external fun again(listener: Long)

    private external fun end(listener: Long, leave: Boolean)

    private external fun free(listener: Long)

    companion object {
        init {
            System.loadLibrary("hawk_bridge")
        }

        /** Null if [config] makes no sense. */
        fun to(config: String): Listening? = open(config.toByteArray()).takeIf { it != 0L }?.let(::Listening)

        @JvmStatic private external fun open(config: ByteArray): Long
    }
}
