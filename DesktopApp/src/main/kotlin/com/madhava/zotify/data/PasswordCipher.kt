package com.madhava.zotify.data

import com.madhava.zotify.AppDirs
import java.io.File
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Encrypts the saved password, so it's never on disk in plain text.
 *
 * The desktop has no keystore like Android's (the system keyring isn't set up), so the key is a
 * random file in ~/.config/zotify-desktop that only you can read. It keeps the password out of plain
 * sight and out of backups of the settings file; it can't stop someone who can read your files.
 */
object PasswordCipher {
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val IV_SIZE = 12
    private const val TAG_BITS = 128
    private val keyFile get() = File(AppDirs.config, "key")
    private val random = SecureRandom()

    fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val encrypted = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.getEncoder().encodeToString(cipher.iv + encrypted)
    }

    /** Returns null if the data can't be decrypted (e.g. the key file was deleted). */
    fun decrypt(stored: String): String? = runCatching {
        val bytes = Base64.getDecoder().decode(stored)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, existingKey() ?: return null, GCMParameterSpec(TAG_BITS, bytes, 0, IV_SIZE))
        String(cipher.doFinal(bytes, IV_SIZE, bytes.size - IV_SIZE), Charsets.UTF_8)
    }.getOrNull()

    private fun existingKey(): SecretKey? =
        keyFile.takeIf { it.isFile }?.readBytes()?.takeIf { it.size == 32 }?.let { SecretKeySpec(it, "AES") }

    @Synchronized
    private fun key(): SecretKey {
        existingKey()?.let { return it }
        val bytes = ByteArray(32).also(random::nextBytes)
        val temp = File(keyFile.parentFile, "key.tmp")
        temp.writeBytes(bytes)
        AppDirs.makePrivate(temp)
        temp.renameTo(keyFile)
        return SecretKeySpec(bytes, "AES")
    }
}
