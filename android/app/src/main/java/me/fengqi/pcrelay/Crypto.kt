package me.fengqi.pcrelay

import org.json.JSONObject
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

data class NotificationPayload(
    val id: String,
    val ts: Long,
    val pkg: String,
    val app: String,
    val title: String,
    val text: String,
    val subText: String = "",
    val device: String = "",
) {
    fun toJsonBytes(): ByteArray {
        val obj = JSONObject()
            .put("v", 1)
            .put("id", id)
            .put("ts", ts)
            .put("pkg", pkg)
            .put("app", app)
            .put("title", title)
            .put("text", text)
            .put("sub_text", subText)
            .put("device", device)
        return obj.toString().toByteArray(Charsets.UTF_8)
    }
}

object EnvelopeCrypto {
    private const val VERSION: Byte = 0x01
    private const val NONCE_SIZE = 12
    private const val TAG_BITS = 128
    private val secureRandom = SecureRandom()

    /**
     * Encrypts plaintext into `[version(1) || nonce(12) || ciphertext || tag(16)]` using AES-256-GCM.
     */
    fun encrypt(payload: NotificationPayload, keyBytes: ByteArray): ByteArray {
        require(keyBytes.size == 32) { "E2EE key must be 32 bytes" }

        val nonce = ByteArray(NONCE_SIZE)
        secureRandom.nextBytes(nonce)

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(keyBytes, "AES"), GCMParameterSpec(TAG_BITS, nonce))
        val ciphertextWithTag = cipher.doFinal(payload.toJsonBytes())

        val out = ByteArray(1 + NONCE_SIZE + ciphertextWithTag.size)
        out[0] = VERSION
        System.arraycopy(nonce, 0, out, 1, NONCE_SIZE)
        System.arraycopy(ciphertextWithTag, 0, out, 1 + NONCE_SIZE, ciphertextWithTag.size)
        return out
    }
}
