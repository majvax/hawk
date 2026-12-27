package io.github.majvax.hawk

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Keeps a text between runs (lib/kept.dart, and what [PhoneAlerts] needs),
 * encrypted with a key that can't be taken out of the phone's Keystore.
 */
class Vault(context: Context, private val entry: String = "app") {
    private val file = context.getSharedPreferences("vault", Context.MODE_PRIVATE)
    private val keys = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    fun load(): String? {
        val sealed = Base64.decode(file.getString(entry, null) ?: return null, Base64.NO_WRAP)
        return try {
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, IV_SIZE))
            String(cipher.doFinal(sealed, IV_SIZE, sealed.size - IV_SIZE), Charsets.UTF_8)
        } catch (error: GeneralSecurityException) {
            // The key is gone, as on another phone: it will stay unreadable.
            Log.w("hawk", "can't decrypt what was kept", error)
            null
        }
    }

    fun store(text: String) {
        val sealed =
            try {
                seal(text)
            } catch (error: GeneralSecurityException) {
                Log.w("hawk", "making a new key", error)
                keys.deleteEntry(KEY)
                seal(text)
            }
        check(file.edit().putString(entry, Base64.encodeToString(sealed, Base64.NO_WRAP)).commit()) {
            "the phone's storage is full"
        }
    }

    fun clear() {
        file.edit().remove(entry).commit()
    }

    private fun seal(text: String): ByteArray {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        return cipher.iv + cipher.doFinal(text.toByteArray())
    }

    private fun key(): SecretKey {
        (keys.getKey(KEY, null) as SecretKey?)?.let { return it }
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec =
            KeyGenParameterSpec.Builder(KEY, purposes)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(spec)
            generateKey()
        }
    }

    private companion object {
        const val KEY = "vault"
        const val CIPHER = "AES/GCM/NoPadding"
        const val IV_SIZE = 12
    }
}
