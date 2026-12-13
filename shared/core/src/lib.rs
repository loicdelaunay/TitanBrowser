//! Cœur partagé de TitanFox, utilisé par le navigateur Windows (shell) et
//! l'application Android :
//!
//! - [`store`] : la base SQLite locale (historique, favoris, session,
//!   applications, autorisations et zoom des sites, état de la synchronisation) ;
//! - [`sync`] : la synchronisation chiffrée de bout en bout avec un serveur
//!   TitanFox Sync (server/PROTOCOLE.md).

pub mod store;
pub mod sync;
