//! Lien entre les uid de `take_snapshot` et les nœuds du moteur.

use crate::ctx::{Ctx, PageId};

/// Nœud (`backendNodeId`) désigné par un uid, et la session de son cadre.
pub fn resolve(_ctx: &Ctx, _page: PageId, uid: &str) -> Result<(u64, Option<String>), String> {
    // Essais : un nœud donné directement, sans instantané.
    #[cfg(feature = "chromium")]
    if let Some(node) = uid.strip_prefix("node:").and_then(|id| id.parse().ok()) {
        return Ok((node, None));
    }
    Err(format!("aucun élément « {uid} » : prendre un nouvel instantané (take_snapshot)"))
}

/// Chemin inverse : uid d'un nœud, s'il figure dans le dernier instantané.
/// Appelé pendant que l'état de `collect` est verrouillé : ne doit ni le
/// reprendre, ni questionner le navigateur.
pub fn uid_of(_ctx: &Ctx, _page: PageId, _node: u64, _session: Option<&str>) -> Option<String> {
    None
}
