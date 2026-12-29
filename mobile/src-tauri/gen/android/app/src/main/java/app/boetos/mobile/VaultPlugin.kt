package app.boetos.mobile

import android.app.Activity
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import android.util.Base64
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private const val STORE = "AndroidKeyStore"
private const val ALIAS = "boetos-vault"
private const val PREFERENCES = "vault"
private const val TRANSFORMATION = "AES/GCM/NoPadding"
/** Cuánto habilita la clave una huella o PIN: alcanza para vincular. */
private const val VALID_SECONDS = 180

@InvokeArg
class AuthenticateArgs {
  lateinit var title: String
}

@InvokeArg
class SealArgs {
  lateinit var value: String
}

/**
 * Un secreto cifrado con una clave de Android Keystore que solo funciona después de la huella o
 * el PIN del teléfono. Los rechazos llevan un código estable.
 */
@TauriPlugin
class VaultPlugin(private val activity: Activity) : Plugin(activity) {
  private val preferences
    get() = activity.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

  @Command
  fun authenticate(invoke: Invoke) {
    val args = invoke.parseArgs(AuthenticateArgs::class.java)
    val host = activity as FragmentActivity
    host.runOnUiThread {
      val callback = object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
          invoke.resolve()
        }

        override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
          val code = if (errorCode == BiometricPrompt.ERROR_NO_DEVICE_CREDENTIAL) "no_screen_lock" else "auth"
          invoke.reject(errString.toString(), code)
        }
      }
      val info = BiometricPrompt.PromptInfo.Builder()
        .setTitle(args.title)
        .setAllowedAuthenticators(BIOMETRIC_STRONG or DEVICE_CREDENTIAL)
        .build()
      BiometricPrompt(host, ContextCompat.getMainExecutor(host), callback).authenticate(info)
    }
  }

  @Command
  fun open(invoke: Invoke) {
    val result = JSObject()
    val iv = preferences.getString("iv", null)
    val data = preferences.getString("data", null)
    if (iv == null || data == null) {
      result.put("value", null as String?)
      invoke.resolve(result)
      return
    }
    try {
      val cipher = Cipher.getInstance(TRANSFORMATION)
      cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, decode(iv)))
      result.put("value", String(cipher.doFinal(decode(data)), Charsets.UTF_8))
      invoke.resolve(result)
    } catch (error: UserNotAuthenticatedException) {
      invoke.reject(error.message, "auth")
    } catch (error: KeyPermanentlyInvalidatedException) {
      discard(invoke, result)
    } catch (error: AEADBadTagException) {
      // Lo guardado no corresponde a la clave actual.
      discard(invoke, result)
    } catch (error: Exception) {
      // Un fallo pasajero no puede costar la vinculación.
      invoke.reject(error.message, "storage")
    }
  }

  @Command
  fun seal(invoke: Invoke) {
    val args = invoke.parseArgs(SealArgs::class.java)
    try {
      val cipher = Cipher.getInstance(TRANSFORMATION)
      cipher.init(Cipher.ENCRYPT_MODE, key())
      val data = cipher.doFinal(args.value.toByteArray(Charsets.UTF_8))
      preferences.edit().putString("iv", encode(cipher.iv)).putString("data", encode(data)).apply()
      invoke.resolve()
    } catch (error: UserNotAuthenticatedException) {
      invoke.reject(error.message, "auth")
    } catch (error: Exception) {
      invoke.reject(error.message, "storage")
    }
  }

  @Command
  fun clear(invoke: Invoke) {
    forget()
    invoke.resolve()
  }

  /** La clave ya no sirve (por ejemplo, se quitó el bloqueo): hay que vincular de nuevo. */
  private fun discard(invoke: Invoke, result: JSObject) {
    forget()
    result.put("value", null as String?)
    invoke.resolve(result)
  }

  private fun forget() {
    preferences.edit().clear().apply()
    KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(ALIAS)
  }

  private fun key(): SecretKey {
    val store = KeyStore.getInstance(STORE).apply { load(null) }
    (store.getKey(ALIAS, null) as SecretKey?)?.let { return it }
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
    generator.init(
      KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setUserAuthenticationRequired(true)
        .setUserAuthenticationParameters(
          VALID_SECONDS,
          KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
        )
        .build()
    )
    return generator.generateKey()
  }

  private fun encode(bytes: ByteArray) = Base64.encodeToString(bytes, Base64.NO_WRAP)

  private fun decode(text: String) = Base64.decode(text, Base64.NO_WRAP)
}
