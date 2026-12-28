package com.a1var0w.safeeat.share

import android.app.Activity
import android.content.Intent
import android.net.Uri
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

@InvokeArg
class ShareArgs {
  lateinit var text: String
  var title: String = ""
}

@InvokeArg
class OpenArgs {
  lateinit var url: String
}

/** Opens the system chooser to share a plain-text message (a SafeEat link). */
@TauriPlugin
class SharePlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun share(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(ShareArgs::class.java)
      val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_TEXT, args.text)
        if (args.title.isNotEmpty()) putExtra(Intent.EXTRA_SUBJECT, args.title)
      }
      activity.runOnUiThread {
        activity.startActivity(Intent.createChooser(send, args.title.ifEmpty { null }))
      }
      invoke.resolve()
    } catch (error: Exception) {
      invoke.reject("No se pudo abrir el menú de compartir")
    }
  }

  /** Google Maps, the browser...: inside the app a page would take its place, with no way back. */
  @Command
  fun open(invoke: Invoke) {
    val url = invoke.parseArgs(OpenArgs::class.java).url
    activity.runOnUiThread {
      try {
        activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        invoke.resolve()
      } catch (error: Exception) {
        invoke.reject("No se pudo abrir el enlace")
      }
    }
  }
}
