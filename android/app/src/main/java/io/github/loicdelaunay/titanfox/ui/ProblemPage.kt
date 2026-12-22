package io.github.loicdelaunay.titanfox.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.PageProblem
import io.github.loicdelaunay.titanfox.browser.ProblemKind
import io.github.loicdelaunay.titanfox.browser.Tab

/** Ce que dit la page selon le problème. */
private class ProblemText(val icon: Int, val title: String, val body: String)

private fun textOf(problem: PageProblem): ProblemText {
    val host = problem.host
    return when (problem.kind) {
        ProblemKind.INSECURE -> ProblemText(
            R.drawable.ic_lock_open, "Ce site n'est pas sécurisé",
            "La connexion à $host n'est pas chiffrée (http). Quelqu'un sur le même réseau pourrait lire ou modifier ce que vous échangez : évitez d'y saisir un mot de passe.",
        )
        ProblemKind.CERTIFICATE -> ProblemText(
            R.drawable.ic_gpp_maybe, "Connexion non fiable",
            "TitanFox ne peut pas vérifier qu'il s'agit bien de $host. ${problem.detail}",
        )
        ProblemKind.OFFLINE -> ProblemText(
            R.drawable.ic_wifi_off, "Vous êtes hors ligne",
            "Vérifiez le Wi-Fi, les données mobiles ou le mode avion, puis réessayez.",
        )
        ProblemKind.NOT_FOUND -> ProblemText(
            R.drawable.ic_travel_explore, "Site introuvable",
            "Aucun site ne répond au nom $host. Vérifiez l'orthographe de l'adresse.",
        )
        ProblemKind.REFUSED -> ProblemText(
            R.drawable.ic_link_off, "Connexion impossible",
            "$host ne répond pas. Le site est peut-être arrêté, ou l'appareil éteint s'il est sur votre réseau.",
        )
        ProblemKind.TIMEOUT -> ProblemText(
            R.drawable.ic_hourglass_empty, "Le site met trop de temps à répondre",
            "$host est peut-être surchargé, ou votre connexion trop lente. Réessayez dans un instant.",
        )
        ProblemKind.OTHER -> ProblemText(
            R.drawable.ic_error, "La page ne s'affiche pas",
            "Une erreur est survenue pendant le chargement de $host.",
        )
    }
}

/**
 * Page de TitanFox à la place d'une page qui ne s'affiche pas. Un risque
 * (http, certificat) propose de revenir en arrière ou de continuer quand
 * même ; une panne, de réessayer.
 */
@Composable
fun ProblemPage(browser: Browser, tab: Tab, problem: PageProblem) {
    val cs = MaterialTheme.colorScheme
    val text = textOf(problem)
    val risk = problem.kind == ProblemKind.INSECURE || problem.kind == ProblemKind.CERTIFICATE
    var details by remember(problem) { mutableStateOf(false) }
    // La surface prend les gestes : rien ne passe à la page en dessous.
    Surface(Modifier.fillMaxSize(), color = cs.surface) {
        BoxWithConstraints {
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).heightIn(min = maxHeight).padding(horizontal = 24.dp, vertical = 32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Box(
                    Modifier.size(96.dp).clip(CircleShape).background(if (risk) cs.errorContainer else cs.primaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    TfIcon(text.icon, null, size = 48.dp, tint = if (risk) cs.onErrorContainer else cs.onPrimaryContainer)
                }
                Spacer(Modifier.height(24.dp))
                Text(text.title, style = MaterialTheme.typography.headlineSmall, color = cs.onSurface, textAlign = TextAlign.Center)
                Spacer(Modifier.height(12.dp))
                Text(
                    text.body, Modifier.widthIn(max = 480.dp),
                    style = MaterialTheme.typography.bodyLarge, color = cs.onSurfaceVariant, textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(28.dp))
                Column(Modifier.widthIn(max = 360.dp).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    val wide = Modifier.fillMaxWidth().height(48.dp)
                    if (risk) {
                        val https = browser.httpsVersion(problem)
                        if (https != null) {
                            Button(onClick = { browser.load(tab, https) }, wide) { Text("Essayer en HTTPS") }
                            FilledTonalButton(onClick = { browser.leaveProblem(tab) }, wide) { Text("Retour") }
                        } else {
                            Button(onClick = { browser.leaveProblem(tab) }, wide) { Text("Retour") }
                        }
                        if (problem.exception != null) {
                            OutlinedButton(onClick = { browser.continueAnyway(tab) }, wide) { Text("Continuer quand même") }
                        }
                    } else {
                        Button(onClick = { browser.retry(tab) }, wide) {
                            TfIcon(R.drawable.ic_refresh, null, size = 18.dp)
                            Spacer(Modifier.width(8.dp))
                            Text("Réessayer")
                        }
                        FilledTonalButton(onClick = { browser.leaveProblem(tab) }, wide) { Text("Retour") }
                    }
                }
                if (problem.exception != null) {
                    Spacer(Modifier.height(12.dp))
                    Text(
                        if (tab.incognito) "Votre choix est oublié à la fermeture des onglets privés." else "Votre choix est gardé 30 jours pour ce site.",
                        style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant, textAlign = TextAlign.Center,
                    )
                }
                Spacer(Modifier.height(8.dp))
                TextButton(onClick = { details = !details }) { Text(if (details) "Masquer les détails" else "Détails") }
                AnimatedVisibility(details) {
                    Column(
                        Modifier.widthIn(max = 480.dp).fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(cs.surfaceContainerHigh).padding(16.dp),
                    ) {
                        Text(problem.url, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, maxLines = 6, overflow = TextOverflow.Ellipsis)
                        if (problem.code.isNotEmpty()) {
                            Spacer(Modifier.height(6.dp))
                            Text(problem.code, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, color = cs.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
}
