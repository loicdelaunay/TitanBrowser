//! Entrées de TitanFox dans le menu contextuel des pages, qui est celui de
//! WebView2 : « Lire plus tard », « Capturer la page ». Le choix part au
//! shell, qui agit.

use std::rc::Rc;

use titanfox_ipc::{EngineMsg, PageCommand, TabId};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{CustomItemSelectedEventHandler, take_pwstr};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, Result};

use super::Shared;

const CAPTURES: [(&str, PageCommand); 3] = [
    ("Toute la page", PageCommand::CaptureFull),
    ("La page visible", PageCommand::CaptureVisible),
    ("Un élément…", PageCommand::CaptureElement),
];

/// « Lire plus tard » : le lien visé, s'il mène au Web, sinon la page.
fn read_later(args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<(&'static str, PageCommand)> {
    // SAFETY: appels COM pendant le rappel du menu, sur des objets vivants.
    let (link, title) = unsafe {
        let target = args.ContextMenuTarget()?;
        let (mut has_link, mut has_text) = (BOOL::default(), BOOL::default());
        target.HasLinkUri(&mut has_link)?;
        target.HasLinkText(&mut has_text)?;
        let (mut link, mut text) = (PWSTR::null(), PWSTR::null());
        if has_link.as_bool() {
            target.LinkUri(&mut link)?;
        }
        if has_text.as_bool() {
            target.LinkText(&mut text)?;
        }
        (take_pwstr(link), take_pwstr(text))
    };
    if link.starts_with("https://") || link.starts_with("http://") {
        return Ok(("Lire le lien plus tard", PageCommand::ReadLater { link: Some(link), title }));
    }
    Ok(("Lire la page plus tard", PageCommand::ReadLater { link: None, title: String::new() }))
}

/// Ajoute les entrées à la fin du menu qui va s'ouvrir.
pub(super) fn extend(shared: &Rc<Shared>, id: TabId, args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<()> {
    let Some(environment) = shared.environment.borrow().clone() else { return Ok(()) };
    let environment: ICoreWebView2Environment9 = environment.cast()?;
    // SAFETY: appels COM pendant le rappel du menu, sur des objets vivants.
    unsafe {
        let create = |label: &str, kind| environment.CreateContextMenuItem(&HSTRING::from(label), None, kind);
        let command = |label: &str, command: PageCommand| -> Result<ICoreWebView2ContextMenuItem> {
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
            Ok(item)
        };
        let captures = create("Capturer la page", COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU)?;
        let children = captures.Children()?;
        for (index, (label, capture)) in CAPTURES.into_iter().enumerate() {
            children.InsertValueAtIndex(index as u32, &command(label, capture)?)?;
        }
        let (label, later) = read_later(args)?;
        let items = args.MenuItems()?;
        // « Capturer la page » reste la dernière (essais : flèche du haut).
        for item in [create("", COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR)?, command(label, later)?, captures] {
            let mut count = 0;
            items.Count(&mut count)?;
            items.InsertValueAtIndex(count, &item)?;
        }
    }
    Ok(())
}
