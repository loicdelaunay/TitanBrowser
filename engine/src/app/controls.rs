//! Commandes de page affichées par le shell : menu contextuel, liste
//! `<select>`, `alert()` / `confirm()` / `prompt()` et sélecteur de fichiers.
//!
//! Servo confie ces commandes à l'intégrateur. Le moteur les décrit au shell,
//! garde l'objet de Servo jusqu'à la réponse, puis la transmet. Une seule
//! commande est ouverte à la fois : en ouvrir une autre ferme la précédente
//! (Servo reçoit alors la réponse par défaut).

use std::path::PathBuf;

use servo::{
    ContextMenu, ContextMenuAction, ContextMenuElementInformationFlags, ContextMenuItem,
    EmbedderControl, EmbedderControlId, FilePicker, SelectElement, SelectElementOptionOrOptgroup,
    SimpleDialog,
};
use titanfox_ipc::{
    DialogKind, EngineMsg, PageAction, PageMenuEntry, PageOption, Rect, TabId,
};

use super::Engine;

pub(super) enum PendingControl {
    PageMenu(ContextMenu),
    Select(SelectElement),
    Dialog(SimpleDialog),
    Files(FilePicker),
}

fn page_action(action: ContextMenuAction) -> PageAction {
    match action {
        ContextMenuAction::GoBack => PageAction::GoBack,
        ContextMenuAction::GoForward => PageAction::GoForward,
        ContextMenuAction::Reload => PageAction::Reload,
        ContextMenuAction::CopyLink => PageAction::CopyLink,
        ContextMenuAction::OpenLinkInNewWebView => PageAction::OpenLinkInNewTab,
        ContextMenuAction::CopyImageLink => PageAction::CopyImageLink,
        ContextMenuAction::OpenImageInNewView => PageAction::OpenImageInNewTab,
        ContextMenuAction::Cut => PageAction::Cut,
        ContextMenuAction::Copy => PageAction::Copy,
        ContextMenuAction::Paste => PageAction::Paste,
        ContextMenuAction::SelectAll => PageAction::SelectAll,
    }
}

fn servo_action(action: PageAction) -> ContextMenuAction {
    match action {
        PageAction::GoBack => ContextMenuAction::GoBack,
        PageAction::GoForward => ContextMenuAction::GoForward,
        PageAction::Reload => ContextMenuAction::Reload,
        PageAction::CopyLink => ContextMenuAction::CopyLink,
        PageAction::OpenLinkInNewTab => ContextMenuAction::OpenLinkInNewWebView,
        PageAction::CopyImageLink => ContextMenuAction::CopyImageLink,
        PageAction::OpenImageInNewTab => ContextMenuAction::OpenImageInNewView,
        PageAction::Cut => ContextMenuAction::Cut,
        PageAction::Copy => ContextMenuAction::Copy,
        PageAction::Paste => ContextMenuAction::Paste,
        PageAction::SelectAll => ContextMenuAction::SelectAll,
    }
}

/// Options d'une liste, à plat, avec le nom de leur groupe.
fn flatten_options(options: &[SelectElementOptionOrOptgroup]) -> Vec<PageOption> {
    let mut out = Vec::new();
    for entry in options {
        match entry {
            SelectElementOptionOrOptgroup::Option(option) => out.push(PageOption {
                id: option.id,
                label: option.label.clone(),
                disabled: option.is_disabled,
                group: None,
            }),
            SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                out.extend(options.iter().map(|option| PageOption {
                    id: option.id,
                    label: option.label.clone(),
                    disabled: option.is_disabled,
                    group: Some(label.clone()),
                }))
            },
        }
    }
    out
}

impl Engine {
    pub(super) fn show_control(&self, id: TabId, control: EmbedderControl) {
        let control_id = control.id();
        let (msg, pending) = match control {
            EmbedderControl::ContextMenu(menu) => {
                let info = menu.element_info().clone();
                let items = menu
                    .items()
                    .iter()
                    .map(|item| match item {
                        ContextMenuItem::Item { label, action, enabled } => PageMenuEntry::Item {
                            label: label.clone(),
                            action: page_action(*action),
                            enabled: *enabled,
                        },
                        ContextMenuItem::Separator => PageMenuEntry::Separator,
                    })
                    .collect();
                // Le menu s'ouvre sous le pointeur, comme dans les autres navigateurs.
                let cursor = self.cursor.get();
                let msg = EngineMsg::PageMenu {
                    id,
                    x: cursor.x as i32,
                    y: cursor.y as i32,
                    items,
                    link_url: info.link_url.map(String::from),
                    image_url: info.image_url.map(String::from),
                    editable: info.flags.contains(ContextMenuElementInformationFlags::EditableText),
                    selection: info.flags.contains(ContextMenuElementInformationFlags::Selection),
                };
                (msg, PendingControl::PageMenu(menu))
            },
            EmbedderControl::SelectElement(select) => {
                let area = select.position();
                let msg = EngineMsg::SelectPopup {
                    id,
                    rect: Rect {
                        x: area.min.x,
                        y: area.min.y,
                        width: area.width().max(0) as u32,
                        height: area.height().max(0) as u32,
                    },
                    options: flatten_options(select.options()),
                    selected: select.selected_options(),
                    multiple: select.allow_select_multiple(),
                };
                (msg, PendingControl::Select(select))
            },
            EmbedderControl::SimpleDialog(dialog) => {
                let (kind, default) = match &dialog {
                    SimpleDialog::Alert(_) => (DialogKind::Alert, String::new()),
                    SimpleDialog::Confirm(_) => (DialogKind::Confirm, String::new()),
                    SimpleDialog::Prompt(prompt) => (DialogKind::Prompt, prompt.current_value().to_owned()),
                };
                let msg = EngineMsg::Dialog { id, kind, message: dialog.message().to_owned(), default };
                (msg, PendingControl::Dialog(dialog))
            },
            EmbedderControl::FilePicker(picker) => {
                let msg = EngineMsg::FilePicker {
                    id,
                    multiple: picker.allow_select_multiple(),
                    directory: picker.select_directory(),
                    filters: picker.filter_patterns().iter().map(|pattern| pattern.0.clone()).collect(),
                };
                (msg, PendingControl::Files(picker))
            },
            // Saisie de texte (clavier virtuel), couleur, infobulle : pas
            // d'interface pour l'instant ; Servo reçoit la réponse par défaut.
            _ => return,
        };
        // Remplacer la commande précédente la ferme.
        *self.pending_control.borrow_mut() = Some((control_id, pending));
        self.outbox.send(&msg);
    }

    pub(super) fn hide_control(&self, id: TabId, control_id: EmbedderControlId) {
        let mut pending = self.pending_control.borrow_mut();
        if pending.as_ref().is_some_and(|(current, _)| *current == control_id) {
            pending.take();
            drop(pending);
            self.outbox.send(&EngineMsg::HideControl { id });
        }
    }

    fn take_control(&self) -> Option<(EmbedderControlId, PendingControl)> {
        self.pending_control.borrow_mut().take()
    }

    /// Remet en attente une commande qui n'attendait pas cette réponse
    /// (réponse tardive à une commande remplacée entre-temps).
    fn restore(&self, control: Option<(EmbedderControlId, PendingControl)>) {
        if let Some(control) = control {
            self.pending_control.borrow_mut().get_or_insert(control);
        }
    }

    pub(super) fn answer_page_menu(&self, action: Option<PageAction>) {
        match self.take_control() {
            Some((_, PendingControl::PageMenu(menu))) => match action {
                Some(action) => menu.select(servo_action(action)),
                None => menu.dismiss(),
            },
            other => self.restore(other),
        }
    }

    pub(super) fn answer_select(&self, selected: Option<Vec<usize>>) {
        match self.take_control() {
            Some((_, PendingControl::Select(mut select))) => {
                if let Some(selected) = selected {
                    select.select(selected);
                }
                select.submit();
            },
            other => self.restore(other),
        }
    }

    pub(super) fn answer_dialog(&self, ok: bool, value: Option<String>) {
        match self.take_control() {
            Some((_, PendingControl::Dialog(mut dialog))) => {
                if let (SimpleDialog::Prompt(prompt), Some(value)) = (&mut dialog, value) {
                    prompt.set_current_value(&value);
                }
                if ok { dialog.confirm() } else { dialog.dismiss() }
            },
            other => self.restore(other),
        }
    }

    pub(super) fn answer_files(&self, paths: Option<Vec<String>>) {
        match self.take_control() {
            Some((_, PendingControl::Files(mut picker))) => match paths {
                Some(paths) => {
                    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                    picker.select(&paths);
                    picker.submit();
                },
                None => picker.dismiss(),
            },
            other => self.restore(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_round_trip() {
        for action in [
            PageAction::GoBack,
            PageAction::GoForward,
            PageAction::Reload,
            PageAction::CopyLink,
            PageAction::OpenLinkInNewTab,
            PageAction::CopyImageLink,
            PageAction::OpenImageInNewTab,
            PageAction::Cut,
            PageAction::Copy,
            PageAction::Paste,
            PageAction::SelectAll,
        ] {
            assert_eq!(page_action(servo_action(action)), action);
        }
    }

    #[test]
    fn options_are_flattened_with_their_group() {
        use servo::SelectElementOption;
        let option = |id, label: &str| SelectElementOption { id, label: label.into(), is_disabled: id == 2 };
        let options = vec![
            SelectElementOptionOrOptgroup::Option(option(0, "Aucun")),
            SelectElementOptionOrOptgroup::Optgroup {
                label: "Fruits".into(),
                options: vec![option(1, "Pomme"), option(2, "Poire")],
            },
        ];
        let flat = flatten_options(&options);
        assert_eq!(flat.len(), 3);
        assert_eq!(flat[0].group, None);
        assert_eq!(flat[2].group.as_deref(), Some("Fruits"));
        assert!(flat[2].disabled);
    }
}
