package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.GroupColor
import io.github.loicdelaunay.titanfox.browser.Tab
import io.github.loicdelaunay.titanfox.browser.TabGroup

/**
 * Toucher et appui long sur un onglet ou un groupe (comme Chrome) ;
 * `onLongClick` null : pas d'appui long (réglage désactivé).
 */
@OptIn(ExperimentalFoundationApi::class)
fun Modifier.tabClicks(onClick: () -> Unit, onLongClick: (() -> Unit)?): Modifier = composed {
    val haptics = LocalHapticFeedback.current
    combinedClickable(
        onClick = onClick,
        onLongClick = onLongClick?.let { long ->
            {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                long()
            }
        },
    )
}

/** L'écran est assez large pour deux onglets côte à côte, et le réglage le permet. */
@Composable
fun canShowBeside(model: AppModel): Boolean {
    val settings by model.settings.settings.collectAsState()
    return settings.splitView && LocalConfiguration.current.screenWidthDp >= WIDE_SCREEN.value
}

/** Appui long activé dans les réglages. */
@Composable
fun longPressEnabled(model: AppModel): Boolean {
    val settings by model.settings.settings.collectAsState()
    return settings.tabLongPress
}

/** Nom affiché d'un groupe : son nom, ou son nombre d'onglets. */
fun groupLabel(group: TabGroup, count: Int): String = group.title.ifBlank { if (count > 1) "$count onglets" else "1 onglet" }

/** Pastille de couleur d'un groupe. */
@Composable
fun GroupDot(color: GroupColor, size: Dp = 12.dp, modifier: Modifier = Modifier) {
    Box(modifier.size(size).clip(CircleShape).background(groupSwatch(color)))
}

/** Teinte d'un groupe pour le thème affiché. */
@Composable
fun groupSwatch(color: GroupColor): Color = color.swatch(MaterialTheme.colorScheme.surface.luminance() < 0.5f)

/**
 * Menu d'appui long sur un onglet : l'afficher à côté (écran large),
 * le grouper, le sortir de son groupe, le fermer.
 */
@Composable
fun TabMenu(model: AppModel, ui: UiState, tab: Tab, expanded: Boolean, onDismiss: () -> Unit) {
    val browser = model.browser
    val beside = canShowBeside(model)
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        if (beside && tab.id != browser.activeId && browser.splitTab?.id != tab.id) {
            DropdownMenuItem(text = { Text("Afficher à côté") }, leadingIcon = { TfIcon(R.drawable.ic_dock_to_left, null) }, onClick = {
                onDismiss()
                browser.showBeside(tab)
                ui.screen = null
            })
        }
        if (browser.splitTab?.id == tab.id) {
            DropdownMenuItem(text = { Text("Ne plus afficher à côté") }, leadingIcon = { TfIcon(R.drawable.ic_close, null) }, onClick = {
                onDismiss()
                browser.showBeside(null)
            })
        }
        DropdownMenuItem(text = { Text("Ajouter à un nouveau groupe") }, leadingIcon = { TfIcon(R.drawable.ic_layers, null) }, onClick = {
            onDismiss()
            val group = browser.newGroup(tab)
            ui.editGroupId = group.id
        })
        browser.groups
            .filter { group -> group.id != tab.groupId && browser.tabsIn(group).any { it.incognito == tab.incognito } }
            .forEach { group ->
                DropdownMenuItem(
                    text = { Text("Ajouter à « ${groupLabel(group, browser.tabsIn(group).size)} »") },
                    leadingIcon = { GroupDot(group.color, 14.dp) },
                    onClick = {
                        onDismiss()
                        browser.moveIntoGroup(tab, group)
                    },
                )
            }
        if (tab.groupId != null) {
            DropdownMenuItem(text = { Text("Retirer du groupe") }, leadingIcon = { TfIcon(R.drawable.ic_remove, null) }, onClick = {
                onDismiss()
                browser.removeFromGroup(tab)
            })
        }
        HorizontalDivider()
        DropdownMenuItem(text = { Text("Fermer l'onglet") }, leadingIcon = { TfIcon(R.drawable.ic_close, null) }, onClick = {
            onDismiss()
            browser.close(tab)
        })
    }
}

/** Menu d'un groupe : nom et couleur, replier, nouvel onglet, dissocier, fermer. */
@Composable
fun GroupMenu(model: AppModel, ui: UiState, group: TabGroup, expanded: Boolean, onDismiss: () -> Unit) {
    val browser = model.browser
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        DropdownMenuItem(text = { Text("Nom et couleur…") }, leadingIcon = { TfIcon(R.drawable.ic_edit, null) }, onClick = {
            onDismiss()
            ui.editGroupId = group.id
        })
        DropdownMenuItem(
            text = { Text(if (group.collapsed) "Déplier" else "Replier") },
            leadingIcon = { TfIcon(if (group.collapsed) R.drawable.ic_expand_more else R.drawable.ic_expand_less, null) },
            onClick = {
                onDismiss()
                browser.toggleCollapsed(group)
            },
        )
        DropdownMenuItem(text = { Text("Nouvel onglet dans le groupe") }, leadingIcon = { TfIcon(R.drawable.ic_add, null) }, onClick = {
            onDismiss()
            val incognito = browser.tabsIn(group).firstOrNull()?.incognito == true
            browser.moveIntoGroup(browser.newTab(incognito = incognito), group)
            ui.screen = null
        })
        DropdownMenuItem(text = { Text("Dissocier le groupe") }, leadingIcon = { TfIcon(R.drawable.ic_filter_none, null) }, onClick = {
            onDismiss()
            browser.ungroup(group)
        })
        DropdownMenuItem(text = { Text("Fermer le groupe") }, leadingIcon = { TfIcon(R.drawable.ic_close, null) }, onClick = {
            onDismiss()
            if (ui.openGroupId == group.id) ui.openGroupId = null
            browser.closeGroup(group)
        })
    }
}

/** Nom et couleur d'un groupe. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun GroupEditDialog(model: AppModel, ui: UiState) {
    val browser = model.browser
    val group = browser.group(ui.editGroupId) ?: return
    var name by remember(group.id) { mutableStateOf(group.title) }
    var color by remember(group.id) { mutableStateOf(group.color) }
    AlertDialog(
        onDismissRequest = { ui.editGroupId = null },
        title = { Text("Groupe d'onglets") },
        text = {
            Column {
                OutlinedTextField(
                    name, { name = it }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text("Nom") }, placeholder = { Text("Travail, Voyage…") },
                )
                Spacer(Modifier.height(16.dp))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    GroupColor.entries.forEach { option ->
                        val selected = option == color
                        Box(
                            Modifier.size(36.dp).clip(CircleShape).background(groupSwatch(option))
                                .then(if (selected) Modifier.border(3.dp, MaterialTheme.colorScheme.onSurface, CircleShape) else Modifier)
                                .clickable { color = option },
                            contentAlignment = Alignment.Center,
                        ) {
                            if (selected) TfIcon(R.drawable.ic_check, option.label, tint = MaterialTheme.colorScheme.surface, size = 18.dp)
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                browser.editGroup(group, name, color)
                ui.editGroupId = null
            }) { Text("OK") }
        },
        dismissButton = { TextButton(onClick = { ui.editGroupId = null }) { Text("Annuler") } },
    )
}
