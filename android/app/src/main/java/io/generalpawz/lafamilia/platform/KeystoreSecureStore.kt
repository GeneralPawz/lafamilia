package io.generalpawz.lafamilia.platform

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import io.generalpawz.lafamilia.core.SecureStore
import io.generalpawz.lafamilia.core.StoreException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The core's secrets, such as the refresh token: encrypted with a key that
 * the Android Keystore holds and never hands out, and kept in the app's
 * private preferences.
 *
 * Each value is bound to its name, so a stored value cannot be passed off
 * under another name.
 */
class KeystoreSecureStore(context: Context) : SecureStore {
    private val prefs = context.getSharedPreferences("secure_store", Context.MODE_PRIVATE)

    @Synchronized
    override fun get(key: String): String? = guarded {
        val stored = prefs.getString(key, null) ?: return@guarded null
        val bytes = Base64.decode(stored, Base64.NO_WRAP)
        if (bytes.size <= IV_BYTES) return@guarded null
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            // Reading never makes a key: a new one could open nothing and
            // would stand in the way of the old one, should it come back.
            val master = keyStore().getKey(ALIAS, null) as? SecretKey ?: return@guarded null
            cipher.init(Cipher.DECRYPT_MODE, master, GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES))
            cipher.updateAAD(key.toByteArray())
            String(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES), Charsets.UTF_8)
        } catch (e: AEADBadTagException) {
            // Written under a key this phone does not have, or the keystore
            // had a bad moment. It counts as absent but stays where it is:
            // among these values is the only key to somebody's records.
            null
        } catch (e: KeyPermanentlyInvalidatedException) {
            null
        }
    }

    @Synchronized
    override fun set(key: String, value: String) = guarded {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.ENCRYPT_MODE, masterKey())
        } catch (e: KeyPermanentlyInvalidatedException) {
            keyStore().deleteEntry(ALIAS)
            cipher.init(Cipher.ENCRYPT_MODE, masterKey())
        }
        cipher.updateAAD(key.toByteArray())
        val sealed = cipher.iv + cipher.doFinal(value.toByteArray(Charsets.UTF_8))
        // `commit`, not `apply`: when this returns, the value is on disk.
        if (!prefs.edit().putString(key, Base64.encodeToString(sealed, Base64.NO_WRAP)).commit()) {
            throw StoreException.Failed("the value could not be written")
        }
    }

    @Synchronized
    override fun remove(key: String) = guarded {
        if (prefs.contains(key) && !prefs.edit().remove(key).commit()) {
            throw StoreException.Failed("the value could not be removed")
        }
    }

    private fun masterKey(): SecretKey {
        (keyStore().getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private inline fun <T> guarded(block: () -> T): T =
        try {
            block()
        } catch (e: GeneralSecurityException) {
            throw StoreException.Failed(e.message ?: e.javaClass.simpleName)
        } catch (e: IllegalArgumentException) {
            throw StoreException.Failed(e.message ?: e.javaClass.simpleName)
        }

    private companion object {
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "lafamilia.secure_store.v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
