//! Entrées de TitanFox dans le menu contextuel des pages, qui est celui de
//! WebView2 : « Capturer la page ». Le choix part au shell, qui agit.

use std::rc::Rc;

use titanfox_ipc::{EngineMsg, PageCommand, TabId};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::CustomItemSelectedEventHandler;
use windows::core::{HSTRING, Interface, Result};

use super::Shared;

const CAPTURES: [(&str, PageCommand); 3] = [
    ("Toute la page", PageCommand::CaptureFull),
    ("La page visible", PageCommand::CaptureVisible),
    ("Un élément…", PageCommand::CaptureElement),
];

/// Ajoute les entrées à la fin du menu qui va s'ouvrir.
pub(super) fn extend(shared: &Rc<Shared>, id: TabId, args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<()> {
    let Some(environment) = shared.environment.borrow().clone() else { return Ok(()) };
    let environment: ICoreWebView2Environment9 = environment.cast()?;
    // SAFETY: appels COM pendant le rappel du menu, sur des objets vivants.
    unsafe {
        let create = |label: &str, kind| environment.CreateContextMenuItem(&HSTRING::from(label), None, kind);
        let captures = create("Capturer la page", COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU)?;
        let children = captures.Children()?;
        for (index, (label, command)) in CAPTURES.into_iter().enumerate() {
            let item = create(label, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND)?;
            let shared = shared.clone();
            let mut token = 0;
            item.add_CustomItemSelected(
                &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                    shared.send(&EngineMsg::PageCommand { id, command: command.clone() });
                    Ok(())
                })),
                &mut token,
            )?;
            children.InsertValueAtIndex(index as u32, &item)?;
        }
        let items = args.MenuItems()?;
        for item in [create("", COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR)?, captures] {
            let mut count = 0;
            items.Count(&mut count)?;
            items.InsertValueAtIndex(count, &item)?;
        }
    }
    Ok(())
}
