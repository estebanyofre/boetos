package app.boetos.mobile

import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  /** Protege la miniatura antes del primer cuadro de la WebView. */
  override fun onCreate(savedInstanceState: Bundle?) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      setRecentsScreenshotEnabled(false)
    } else {
      // En Android 11 y 12 la misma bandera también bloquea capturas de pantalla.
      window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
