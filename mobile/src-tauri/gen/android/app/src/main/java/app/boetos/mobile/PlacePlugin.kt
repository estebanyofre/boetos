package app.boetos.mobile

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationManager
import android.os.CancellationSignal
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONArray
import org.json.JSONObject

private const val CHANNEL = "places"
private const val REMINDER = "reminder"

@InvokeArg
class PlacesArgs {
  lateinit var state: String
}

/**
 * Los lugares y sus recordatorios, guardados solo en este teléfono, y las geocercas del sistema
 * (sin servicios de Google). El estado es el JSON de `places.ts`; acá se agregan `fired` (ya
 * avisado) y `armed` (un «al llegar» creado estando adentro espera a que se salga primero).
 */
object Places {
  private fun preferences(context: Context) = context.getSharedPreferences("places", Context.MODE_PRIVATE)

  fun read(context: Context) = JSONObject(preferences(context).getString("state", null) ?: """{"places":[],"reminders":[]}""")

  private fun write(context: Context, state: JSONObject) {
    preferences(context).edit().putString("state", state.toString()).commit()
  }

  private fun JSONArray.objects() = (0 until length()).map { getJSONObject(it) }

  fun granted(context: Context, permission: String) =
    context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

  /** Una intención por recordatorio; mutable porque Android le agrega si se entra o se sale. */
  private fun intent(context: Context, id: Int) = PendingIntent.getBroadcast(
    context,
    id,
    Intent(context, PlaceReceiver::class.java).putExtra(REMINDER, id),
    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
  )

  @SuppressLint("MissingPermission")
  private fun register(context: Context, reminder: JSONObject, place: JSONObject) {
    val manager = context.getSystemService(LocationManager::class.java)
    manager.addProximityAlert(
      place.getDouble("lat"), place.getDouble("lon"), place.getDouble("radius").toFloat(), -1,
      intent(context, reminder.getInt("id")),
    )
  }

  /** `true` si la última posición conocida está dentro del lugar. */
  @SuppressLint("MissingPermission")
  private fun inside(context: Context, place: JSONObject): Boolean {
    val manager = context.getSystemService(LocationManager::class.java)
    val last = manager.getProviders(true).mapNotNull { manager.getLastKnownLocation(it) }.maxByOrNull { it.time } ?: return false
    val result = FloatArray(1)
    Location.distanceBetween(last.latitude, last.longitude, place.getDouble("lat"), place.getDouble("lon"), result)
    return result[0] <= place.getDouble("radius")
  }

  /** Reemplaza el estado y deja las geocercas iguales. Requiere el permiso si queda algo pendiente. */
  fun sync(context: Context, next: JSONObject) {
    val old = read(context)
    val before = old.getJSONArray("reminders").objects().associateBy { it.getInt("id") }
    val places = next.getJSONArray("places").objects().associateBy { it.getInt("id") }
    val reminders = next.getJSONArray("reminders").objects()
    val manager = context.getSystemService(LocationManager::class.java)
    val kept = reminders.map { it.getInt("id") }.toSet()
    before.keys.filter { it !in kept }.forEach { manager.removeProximityAlert(intent(context, it)) }
    for (reminder in reminders) {
      val previous = before[reminder.getInt("id")]
      val place = places[reminder.getInt("place")] ?: continue
      // Lo avisado lo sabe este lado: la pantalla pudo leer antes del aviso.
      if (previous?.optBoolean("fired") == true) reminder.put("fired", true)
      reminder.put("armed", previous?.optBoolean("armed", true) ?: !inside(context, place))
      if (reminder.optBoolean("fired")) manager.removeProximityAlert(intent(context, reminder.getInt("id")))
      else register(context, reminder, place)
    }
    write(context, next)
  }

  /** Tras reiniciar o actualizar, Android olvida las geocercas. */
  fun restore(context: Context) {
    if (!granted(context, Manifest.permission.ACCESS_FINE_LOCATION)) return
    val state = read(context)
    val places = state.getJSONArray("places").objects().associateBy { it.getInt("id") }
    for (reminder in state.getJSONArray("reminders").objects().filter { !it.optBoolean("fired") }) {
      val place = places[reminder.getInt("place")] ?: continue
      reminder.put("armed", !inside(context, place))
      register(context, reminder, place)
    }
    write(context, state)
  }

  fun clear(context: Context) {
    val manager = context.getSystemService(LocationManager::class.java)
    read(context).getJSONArray("reminders").objects().forEach { manager.removeProximityAlert(intent(context, it.getInt("id"))) }
    preferences(context).edit().clear().commit()
  }

  /** Android avisó que se entró o se salió del lugar de un recordatorio. */
  fun crossed(context: Context, id: Int, entering: Boolean) {
    val state = read(context)
    val reminder = state.getJSONArray("reminders").objects().find { it.getInt("id") == id } ?: return
    if (reminder.optBoolean("fired")) return
    val arrive = reminder.getString("on") == "arrive"
    if (entering != arrive) {
      reminder.put("armed", true)
    } else if (!arrive || reminder.optBoolean("armed", true)) {
      reminder.put("fired", true)
      context.getSystemService(LocationManager::class.java).removeProximityAlert(intent(context, id))
      val place = state.getJSONArray("places").objects().find { it.getInt("id") == reminder.getInt("place") }
      notify(context, id, place?.getString("name") ?: "Boetos", reminder.getString("text"))
    }
    write(context, state)
  }

  private fun notify(context: Context, id: Int, place: String, text: String) {
    val manager = context.getSystemService(NotificationManager::class.java)
    manager.createNotificationChannel(NotificationChannel(CHANNEL, "Boetos", NotificationManager.IMPORTANCE_HIGH))
    val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
    val notification = Notification.Builder(context, CHANNEL)
      .setSmallIcon(context.applicationInfo.icon)
      .setContentTitle(place)
      .setContentText(text)
      .setStyle(Notification.BigTextStyle().bigText(text))
      .setVisibility(Notification.VISIBILITY_PRIVATE)
      .setAutoCancel(true)
      .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
      .build()
    // Lejos de los ids de los recordatorios con hora.
    manager.notify(1_000_000 + id, notification)
  }
}

class PlaceReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    if (intent.hasExtra(REMINDER)) {
      Places.crossed(context, intent.getIntExtra(REMINDER, 0), intent.getBooleanExtra(LocationManager.KEY_PROXIMITY_ENTERING, false))
    } else if (intent.action == Intent.ACTION_BOOT_COMPLETED || intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
      Places.restore(context)
    }
  }
}

/** Puente con la pantalla. La ubicación se pide solo al guardar un lugar o crear un aviso. */
@TauriPlugin(
  permissions = [
    Permission(strings = [Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION], alias = "location"),
    Permission(strings = [Manifest.permission.ACCESS_BACKGROUND_LOCATION], alias = "background"),
  ],
)
class PlacePlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun read(invoke: Invoke) {
    val result = JSObject()
    result.put("state", Places.read(activity).toString())
    invoke.resolve(result)
  }

  @Command
  fun locate(invoke: Invoke) {
    if (getPermissionState("location") != PermissionState.GRANTED) {
      requestPermissionForAlias("location", invoke, "located")
    } else {
      current(invoke)
    }
  }

  @PermissionCallback
  fun located(invoke: Invoke) {
    // Sin la ubicación precisa no sirve para un radio de cientos de metros.
    if (Places.granted(activity, Manifest.permission.ACCESS_FINE_LOCATION)) current(invoke)
    else invoke.reject("sin permiso", "location")
  }

  @SuppressLint("MissingPermission")
  private fun current(invoke: Invoke) {
    val manager = activity.getSystemService(LocationManager::class.java)
    val provider = listOf(LocationManager.FUSED_PROVIDER, LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER)
      .firstOrNull { manager.allProviders.contains(it) && manager.isProviderEnabled(it) }
    if (provider == null) {
      invoke.reject("ubicación apagada", "location")
      return
    }
    val timeout = CancellationSignal()
    android.os.Handler(activity.mainLooper).postDelayed({ timeout.cancel(); }, 30_000)
    var answered = false
    timeout.setOnCancelListener { if (!answered) { answered = true; invoke.reject("sin señal", "location") } }
    manager.getCurrentLocation(provider, timeout, activity.mainExecutor) { location ->
      if (answered) return@getCurrentLocation
      answered = true
      if (location == null) {
        invoke.reject("sin señal", "location")
      } else {
        val result = JSObject()
        result.put("lat", location.latitude)
        result.put("lon", location.longitude)
        invoke.resolve(result)
      }
    }
  }

  @Command
  fun sync(invoke: Invoke) {
    val pending = JSONObject(invoke.parseArgs(PlacesArgs::class.java).state).getJSONArray("reminders")
    val waiting = (0 until pending.length()).any { !pending.getJSONObject(it).optBoolean("fired") }
    // Con la app cerrada, Android solo avisa con la ubicación «todo el tiempo».
    if (waiting && getPermissionState("background") != PermissionState.GRANTED) {
      if (Places.granted(activity, Manifest.permission.ACCESS_FINE_LOCATION)) {
        requestPermissionForAlias("background", invoke, "backgrounded")
      } else {
        invoke.reject("sin permiso", "location")
      }
    } else {
      apply(invoke)
    }
  }

  @PermissionCallback
  fun backgrounded(invoke: Invoke) {
    if (Places.granted(activity, Manifest.permission.ACCESS_BACKGROUND_LOCATION)) apply(invoke)
    else invoke.reject("sin permiso", "background")
  }

  private fun apply(invoke: Invoke) {
    try {
      Places.sync(activity, JSONObject(invoke.parseArgs(PlacesArgs::class.java).state))
      invoke.resolve()
    } catch (error: Exception) {
      invoke.reject(error.message, "places")
    }
  }

  @Command
  fun clear(invoke: Invoke) {
    Places.clear(activity)
    invoke.resolve()
  }
}
