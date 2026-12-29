package app.boetos.mobile

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.Locale

@InvokeArg
class ListenArgs {
  lateinit var language: String
  lateinit var partial: Channel
}

@InvokeArg
class SpeakArgs {
  lateinit var language: String
  lateinit var text: String
}

/**
 * Dictado y lectura en voz alta con los motores del teléfono. Hay a lo sumo una escucha y una
 * lectura a la vez; una nueva termina la anterior. Los rechazos llevan un código estable.
 */
@TauriPlugin(permissions = [Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "microphone")])
class VoicePlugin(private val activity: Activity) : Plugin(activity) {
  private var recognizer: SpeechRecognizer? = null
  private var listening: Invoke? = null
  private var heard = ""
  private var engine: TextToSpeech? = null
  private var speaking: Invoke? = null
  /** Distingue una lectura de la siguiente: los avisos de una cortada llegan tarde. */
  private var reading = 0

  @Command
  fun listen(invoke: Invoke) {
    if (getPermissionState("microphone") != PermissionState.GRANTED) {
      requestPermissionForAlias("microphone", invoke, "microphoneAnswered")
    } else {
      start(invoke)
    }
  }

  @PermissionCallback
  fun microphoneAnswered(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) start(invoke) else invoke.reject("microphone", "microphone")
  }

  private fun start(invoke: Invoke) {
    val args = invoke.parseArgs(ListenArgs::class.java)
    activity.runOnUiThread {
      finishListening()
      if (!SpeechRecognizer.isRecognitionAvailable(activity)) {
        invoke.reject("no recognizer", "no_recognizer")
        return@runOnUiThread
      }
      listening = invoke
      heard = ""
      val created = SpeechRecognizer.createSpeechRecognizer(activity)
      recognizer = created
      created.setRecognitionListener(object : RecognitionListener {
        override fun onPartialResults(results: Bundle) {
          val text = first(results) ?: return
          if (recognizer !== created) return
          heard = text
          args.partial.send(JSObject().apply { put("text", text) })
        }

        override fun onResults(results: Bundle) {
          if (recognizer !== created) return
          heard = first(results) ?: heard
          finishListening()
        }

        override fun onError(error: Int) {
          if (recognizer !== created) return
          when (error) {
            // Silencio o nada reconocible: no es un fallo.
            SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> finishListening()
            else -> {
              val code = if (error == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS) "microphone" else "speech"
              listening?.reject("speech error $error", code)
              listening = null
              finishListening()
            }
          }
        }

        override fun onReadyForSpeech(params: Bundle?) {}
        override fun onBeginningOfSpeech() {}
        override fun onRmsChanged(rmsdB: Float) {}
        override fun onBufferReceived(buffer: ByteArray?) {}
        override fun onEndOfSpeech() {}
        override fun onEvent(eventType: Int, params: Bundle?) {}
      })
      created.startListening(
        Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
          .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
          .putExtra(RecognizerIntent.EXTRA_LANGUAGE, args.language)
          .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
      )
    }
  }

  private fun first(results: Bundle) =
    results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.takeIf { it.isNotBlank() }

  /** Entrega lo oído hasta ahora y suelta el micrófono. */
  private fun finishListening() {
    listening?.resolve(JSObject().apply { put("text", heard) })
    listening = null
    recognizer?.destroy()
    recognizer = null
  }

  @Command
  fun stopListening(invoke: Invoke) {
    activity.runOnUiThread {
      finishListening()
      invoke.resolve()
    }
  }

  @Command
  fun speak(invoke: Invoke) {
    val args = invoke.parseArgs(SpeakArgs::class.java)
    activity.runOnUiThread {
      finishSpeaking(false)
      speaking = invoke
      val current = engine
      if (current != null) {
        read(current, args)
        return@runOnUiThread
      }
      var created: TextToSpeech? = null
      created = TextToSpeech(activity) { status ->
        activity.runOnUiThread {
          val ready = created
          if (status == TextToSpeech.SUCCESS && ready != null) {
            engine = ready
            if (speaking === invoke) read(ready, args)
          } else {
            invoke.reject("no voice", "no_voice")
            if (speaking === invoke) speaking = null
          }
        }
      }
    }
  }

  private fun read(voice: TextToSpeech, args: SpeakArgs) {
    val mine = ++reading
    voice.language = Locale.forLanguageTag(args.language)
    val chunks = args.text.chunked(TextToSpeech.getMaxSpeechInputLength() - 1)
    val last = "$mine:${chunks.size - 1}"
    voice.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
      override fun onStart(utteranceId: String) {}
      override fun onDone(utteranceId: String) {
        if (utteranceId == last) activity.runOnUiThread { if (reading == mine) finishSpeaking(true) }
      }

      @Deprecated("Deprecated in Java")
      override fun onError(utteranceId: String) {
        activity.runOnUiThread { if (reading == mine) finishSpeaking(false) }
      }
    })
    chunks.forEachIndexed { index, chunk ->
      voice.speak(chunk, if (index == 0) TextToSpeech.QUEUE_FLUSH else TextToSpeech.QUEUE_ADD, null, "$mine:$index")
    }
    if (chunks.isEmpty()) finishSpeaking(true)
  }

  /** `completed` es falso si se cortó antes del final. */
  private fun finishSpeaking(completed: Boolean) {
    speaking?.resolve(JSObject().apply { put("completed", completed) })
    speaking = null
  }

  @Command
  fun stopSpeaking(invoke: Invoke) {
    activity.runOnUiThread {
      reading++
      engine?.stop()
      finishSpeaking(false)
      invoke.resolve()
    }
  }
}
