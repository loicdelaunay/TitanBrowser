package io.github.loicdelaunay.titanfox.sync

import io.github.loicdelaunay.titanfox.SyncPrefs
import kotlinx.serialization.Serializable

// Formats échangés avec le cœur Rust (voir shared/core-ffi et server/PROTOCOLE.md).

@Serializable
data class TabEntryJson(val url: String, val title: String = "", val group: Int? = null, val active: Boolean = false)

@Serializable
data class GroupEntryJson(val title: String = "", val color: String = "", val collapsed: Boolean = false)

/** Onglets d'un appareil, instantané ou session nommée. */
@Serializable
data class TabSetJson(
    val name: String = "",
    val deviceId: String = "",
    val device: String = "",
    val platform: String = "",
    val updated: Long = 0,
    val tabs: List<TabEntryJson> = emptyList(),
    val groups: List<GroupEntryJson> = emptyList(),
)

@Serializable
data class MirrorTabJson(val key: String, val url: String, val title: String = "")

@Serializable
data class MirrorJson(val revision: Long = 0, val base: List<MirrorTabJson> = emptyList(), val keys: Map<String, Long> = emptyMap())

@Serializable
data class MirrorLocalTabJson(val tabId: Long, val url: String, val title: String)

@Serializable
data class PendingJson(val collection: String, val id: String, val json: String? = null)

@Serializable
data class CycleRequestJson(
    val credentials: String,
    val settings: SyncPrefs,
    val deviceName: String,
    val tabs: TabSetJson?,
    val mirrorTabs: List<MirrorLocalTabJson>?,
    val mirror: MirrorJson,
    val pending: List<PendingJson>,
    val full: Boolean,
    val now: Long,
)

/** Ce que le cycle demande à l'application (`type` : dataChanged, open, mirrorOpen…). */
@Serializable
data class EffectJson(val type: String, val url: String? = null, val key: String? = null, val tabId: Long? = null)

@Serializable
data class CycleResponseJson(
    val effects: List<EffectJson> = emptyList(),
    val mirror: MirrorJson = MirrorJson(),
    val again: Boolean = false,
    val pulled: Long = 0,
    val pushed: Long = 0,
)

@Serializable
data class CommandJson(val target: String, val action: String, val url: String, val from: String, val created: Long)

/** Champs utiles de la connexion enregistrée. */
@Serializable
data class CredentialsInfo(val server: String = "", val login: String = "", val deviceId: String = "")

/** Onglets d'ailleurs : un appareil, un instantané ou une session nommée. */
data class RemoteTabs(val collection: String, val id: String, val modified: Long, val set: TabSetJson)

/** Ce que la page « Onglets synchronisés » montre. */
data class RemoteView(
    val devices: List<RemoteTabs> = emptyList(),
    val sessions: List<RemoteTabs> = emptyList(),
    val snapshots: List<RemoteTabs> = emptyList(),
)
