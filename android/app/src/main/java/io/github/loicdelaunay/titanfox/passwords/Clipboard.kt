package io.github.loicdelaunay.titanfox.passwords

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle

/** Copie d'un mot de passe : marquée sensible, et effacée au bout de 30 secondes comme sur ordinateur. */
object SecretClipboard {
    private const val LABEL = "TitanFox : mot de passe"
    private const val LIFE = 30_000L

    /** Android 13+ masque l'aperçu d'une copie marquée ainsi ; avant, des claviers lisent la même clé. */
    private val SENSITIVE =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE"

    fun clip(secret: String): ClipData = ClipData.newPlainText(LABEL, secret).apply {
        description.extras = PersistableBundle().apply { putBoolean(SENSITIVE, true) }
    }

    fun copy(context: Context, secret: String) {
        val clipboard = context.getSystemService(ClipboardManager::class.java)
        clipboard.setPrimaryClip(clip(secret))
        // Seulement si rien d'autre n'a été copié entre-temps. Android ne laisse
        // pas lire le presse-papiers en arrière-plan : quitté avant, il reste.
        Handler(Looper.getMainLooper()).postDelayed({
            runCatching { if (clipboard.primaryClipDescription?.label == LABEL) clipboard.clearPrimaryClip() }
        }, LIFE)
    }
}
