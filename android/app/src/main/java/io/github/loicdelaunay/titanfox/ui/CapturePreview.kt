package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.CapturedPage

/** Capture copiée : son aperçu, un instant, avec de quoi la garder. */
@Composable
internal fun CapturePreview(captured: CapturedPage, modifier: Modifier = Modifier, onSave: () -> Unit, onShare: () -> Unit, onClose: () -> Unit) {
    Surface(
        modifier.widthIn(max = 560.dp).fillMaxWidth().padding(8.dp),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shadowElevation = 6.dp,
    ) {
        Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Image(
                remember(captured) { captured.preview.asImageBitmap() }, "Aperçu de la capture", Modifier.size(88.dp, 72.dp).clip(RoundedCornerShape(12.dp)),
                contentScale = ContentScale.Crop, alignment = Alignment.TopCenter,
            )
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text("Capture copiée", style = MaterialTheme.typography.titleSmall)
                Text(
                    if (captured.cut) "Page très longue : seul le début est gardé." else "À coller où vous voulez.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row {
                    TextButton(onClick = onSave, enabled = !captured.saved, contentPadding = PaddingValues(horizontal = 8.dp)) { Text(if (captured.saved) "Enregistrée" else "Enregistrer") }
                    TextButton(onClick = onShare, contentPadding = PaddingValues(horizontal = 8.dp)) { Text("Partager") }
                }
            }
            TfIconButton(R.drawable.ic_close, "Fermer l'aperçu", onClose)
        }
    }
}
