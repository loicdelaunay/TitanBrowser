package io.github.loicdelaunay.titanfox.passwords

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.titanfox_core_ffi.KeyGuard

/**
 * Protège la clé du coffre des mots de passe par une clé du Keystore
 * d'Android, qui ne quitte pas le téléphone. Le coffre copié ailleurs est
 * donc illisible. Un refus (Keystore vidé, téléphone changé) rend null : le
 * cœur Rust le signale, sans rien effacer.
 */
object KeystoreGuard : KeyGuard {
    private const val ALIAS = "titanfox-mots-de-passe"
    private const val STORE = "AndroidKeyStore"
    private const val CIPHER = "AES/GCM/NoPadding"
    private const val IV = 12

    private fun existing(): SecretKey? =
        (KeyStore.getInstance(STORE).apply { load(null) }.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey

    private fun create(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply {
        init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
    }.generateKey()

    override fun protect(vault: String, key: ByteArray): ByteArray? = runCatching {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, existing() ?: create())
        // Liée à ce coffre : celle d'un autre est refusée.
        cipher.updateAAD(vault.toByteArray())
        cipher.iv + cipher.doFinal(key)
    }.onFailure { android.util.Log.w("TitanFox", "Clé du coffre non protégée", it) }.getOrNull().also { key.fill(0) }

    override fun unprotect(vault: String, kept: ByteArray): ByteArray? = runCatching {
        // Jamais de clé neuve ici : elle n'ouvrirait rien et masquerait la perte de l'ancienne.
        val secret = existing() ?: return null
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.DECRYPT_MODE, secret, GCMParameterSpec(128, kept, 0, IV))
        cipher.updateAAD(vault.toByteArray())
        cipher.doFinal(kept, IV, kept.size - IV)
    }.onFailure { android.util.Log.w("TitanFox", "Clé du coffre refusée", it) }.getOrNull()
}
