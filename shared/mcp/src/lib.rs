//! Serveur MCP (Model Context Protocol) de TitanFox : un assistant ou un
//! script pilote le navigateur avec les mêmes outils que le serveur MCP de
//! Chrome (« Chrome DevTools MCP »), plus ceux propres à TitanFox.
//!
//! - [`http`] : transport HTTP (`POST /mcp`), sur ce PC ou sur le réseau local ;
//! - [`stdio`] : pont pour les clients qui lancent une commande ;
//! - [`keys`] : clés d'accès nommées et leurs droits ;
//! - [`protocol`] : messages JSON-RPC ;
//! - [`tools`] : les outils ; ils parlent à la page par le protocole DevTools
//!   ([`Backend::cdp`]) ou, quand le moteur ne le connaît pas (WebKit, Servo),
//!   par du JavaScript ([`tools::lite`]).
//!
//! Le crate ne connaît pas l'interface : TitanFox (ou un Chromium d'essai, voir
//! `chromium`) lui fournit un [`Backend`].

#[cfg(feature = "chromium")]
pub mod chromium;
pub mod ctx;
pub mod http;
pub mod keys;
pub mod protocol;
pub mod stdio;
pub mod tools;

pub use ctx::{Backend, Ctx, Output, PageId, PageInfo, Sessions};
pub use keys::{Access, Key, KeyStore};
