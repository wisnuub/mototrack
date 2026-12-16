package id.mototrack.app

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec

/**
 * Signing key that lives in the phone's secure hardware and cannot be copied
 * out. Its certificate states which app created it and whether the phone's
 * system is untouched; the server checks that against Google's root.
 */
object Keys {
    private const val ALIAS = "moto"
    private val store by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) } }

    @Synchronized
    fun create(challenge: ByteArray): Array<String>? = try {
        if (store.containsAlias(ALIAS)) store.deleteEntry(ALIAS)
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setAttestationChallenge(challenge)
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").run {
            initialize(spec)
            generateKeyPair()
        }
        store.getCertificateChain(ALIAS).map { Base64.encodeToString(it.encoded, Base64.NO_WRAP) }.toTypedArray()
    } catch (e: Exception) {
        Log.w("moto", "attestation failed", e)
        null
    }

    @Synchronized
    fun sign(msg: ByteArray): ByteArray? = try {
        val key = store.getKey(ALIAS, null) as PrivateKey
        Signature.getInstance("SHA256withECDSA").run {
            initSign(key)
            update(msg)
            sign()
        }
    } catch (e: Exception) {
        Log.w("moto", "signing failed", e)
        null
    }
}
