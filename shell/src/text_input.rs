//! Champ de texte sur une ligne (barre d'adresse, recherche).
//!
//! Adapté de l'exemple `input.rs` de GPUI (Zed Industries, licence
//! Apache 2.0), avec en plus : défilement horizontal, déplacement par mot,
//! sélection complète au premier clic et événements de validation.

use std::ops::Range;

use gpui::{
    Action, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, Subscription, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::Theme;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Submit,
        Cancel,
        MoveUp,
        MoveDown,
        // Menu Édition de macOS (WebKit reçoit les commandes natives).
        Undo,
        Redo,
    ]
);

const KEY_CONTEXT: &str = "TextInput";

/// Raccourcis du champ de texte, à enregistrer une fois au démarrage.
pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    // Déplacement par mot : Option sur macOS, Ctrl ailleurs. « secondary » :
    // Commande sur macOS, Ctrl ailleurs.
    let word = if cfg!(target_os = "macos") { "alt" } else { "ctrl" };
    let bindings: [(String, Box<dyn Action>); 24] = [
        ("backspace".into(), Box::new(Backspace)),
        ("delete".into(), Box::new(Delete)),
        (format!("{word}-backspace"), Box::new(DeleteWordLeft)),
        (format!("{word}-delete"), Box::new(DeleteWordRight)),
        ("left".into(), Box::new(Left)),
        ("right".into(), Box::new(Right)),
        (format!("{word}-left"), Box::new(WordLeft)),
        (format!("{word}-right"), Box::new(WordRight)),
        ("shift-left".into(), Box::new(SelectLeft)),
        ("shift-right".into(), Box::new(SelectRight)),
        (format!("{word}-shift-left"), Box::new(SelectWordLeft)),
        (format!("{word}-shift-right"), Box::new(SelectWordRight)),
        ("secondary-a".into(), Box::new(SelectAll)),
        ("home".into(), Box::new(Home)),
        ("end".into(), Box::new(End)),
        ("shift-home".into(), Box::new(SelectHome)),
        ("shift-end".into(), Box::new(SelectEnd)),
        ("secondary-v".into(), Box::new(Paste)),
        ("secondary-c".into(), Box::new(Copy)),
        ("secondary-x".into(), Box::new(Cut)),
        ("enter".into(), Box::new(Submit)),
        ("escape".into(), Box::new(Cancel)),
        ("up".into(), Box::new(MoveUp)),
        ("down".into(), Box::new(MoveDown)),
    ];
    bindings
        .into_iter()
        .filter_map(|(keystrokes, action)| {
            crate::keys::binding(cx, &keystrokes, action, Some(KEY_CONTEXT))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextInputEvent {
    /// Entrée : le texte est validé.
    Submit(String),
    /// Le texte a été modifié par l'utilisateur.
    Changed(String),
    /// Échap.
    Cancel,
    Blurred,
    /// Flèches haut et bas (navigation dans une liste de suggestions).
    Up,
    Down,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// Décalage horizontal qui garde le curseur visible.
    scroll_x: Pixels,
    is_selecting: bool,
    /// État du focus avant l'événement en cours (les rappels de focus
    /// arrivent après).
    was_focused: bool,
    select_all_on_focus: bool,
    /// Mot de passe : affiché masqué, jamais copié.
    masked: bool,
    _subscriptions: [Subscription; 2],
}

/// Caractère affiché à la place de chaque caractère d'un mot de passe.
const MASK: char = '•';

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let on_focus = cx.on_focus(&focus_handle, window, |this, _, cx| {
            this.was_focused = true;
            cx.notify();
        });
        let on_blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.was_focused = false;
            this.is_selecting = false;
            let end = this.content.len();
            this.selected_range = end..end;
            this.selection_reversed = false;
            cx.emit(TextInputEvent::Blurred);
            cx.notify();
        });
        Self {
            focus_handle,
            content: SharedString::default(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            was_focused: false,
            select_all_on_focus: false,
            masked: false,
            _subscriptions: [on_focus, on_blur],
        }
    }

    /// Le premier clic sélectionne tout le texte, comme dans une barre d'adresse.
    pub fn select_all_on_focus(mut self) -> Self {
        self.select_all_on_focus = true;
        self
    }

    /// Champ de mot de passe : texte masqué, copie et coupe désactivées.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// Masque ou montre le texte (bouton « Afficher » d'un mot de passe).
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        cx.notify();
    }

    /// Texte tel qu'il est dessiné (masqué pour un mot de passe).
    fn shown(&self) -> SharedString {
        if self.masked { MASK.to_string().repeat(self.content.chars().count()).into() } else { self.content.clone() }
    }

    /// Position dans le texte → position dans le texte dessiné.
    fn to_shown(&self, index: usize) -> usize {
        if self.masked { self.content[..index.min(self.content.len())].chars().count() * MASK.len_utf8() } else { index }
    }

    /// Position dans le texte dessiné → position dans le texte.
    fn from_shown(&self, index: usize) -> usize {
        if !self.masked {
            return index;
        }
        let chars = index / MASK.len_utf8();
        self.content.char_indices().nth(chars).map_or(self.content.len(), |(i, _)| i)
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Remplace le texte sans émettre [`TextInputEvent::Changed`].
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = single_line(&text.into());
        if text == self.content.as_ref() {
            return;
        }
        let end = text.len();
        self.content = text.into();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_x = px(0.);
        cx.notify();
    }

    /// Affiche `typed` suivi de `completion`, cette suite étant sélectionnée :
    /// la frappe suivante la remplace, Entrée la valide.
    pub fn set_text_with_completion(&mut self, typed: &str, completion: &str, cx: &mut Context<Self>) {
        let typed = single_line(typed);
        let content = format!("{typed}{completion}");
        self.selected_range = typed.len()..content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.content = content.into();
        cx.notify();
    }

    /// Le curseur est en fin de texte (aucune complétion n'est possible ailleurs).
    pub fn cursor_at_end(&self) -> bool {
        self.selected_range.end == self.content.len()
    }

    /// Donne le focus au champ et sélectionne tout son texte.
    pub fn focus_and_select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.select_everything(window, cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn select_everything(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(previous_word_start(&self.content, self.cursor_offset()), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(next_word_end(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_word_start(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_word_end(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select_everything(window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(previous_word_start(&self.content, self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(next_word_end(&self.content, self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submit(self.content.to_string()));
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancel);
    }

    fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Up);
    }

    fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Down);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &single_line(&text), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let first_click = !self.was_focused;
        window.focus(&self.focus_handle, cx);
        if (first_click && self.select_all_on_focus) || event.click_count >= 2 {
            self.select_everything(window, cx);
            return;
        }
        self.is_selecting = true;
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        self.from_shown(line.closest_index_for_x(position.x - bounds.left() + self.scroll_x))
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

/// Un champ sur une ligne : les retours à la ligne collés deviennent des
/// espaces, sauf au milieu d'une adresse (voir `omnibox::joined_address`).
fn single_line(text: &str) -> String {
    if let Some(address) = crate::omnibox::joined_address(text) {
        return address;
    }
    text.replace(['\r', '\n'], " ").trim().to_owned()
}

/// Début du mot qui précède `offset` (arrêt aussi sur la ponctuation, utile
/// dans une adresse).
fn previous_word_start(text: &str, offset: usize) -> usize {
    let mut start = 0;
    for (index, word) in text.split_word_bound_indices() {
        if index >= offset {
            break;
        }
        if !word.trim().is_empty() {
            start = index;
        }
    }
    start
}

/// Fin du mot qui suit `offset`.
fn next_word_end(text: &str, offset: usize) -> usize {
    for (index, word) in text.split_word_bound_indices() {
        let end = index + word.len();
        if end > offset && !word.trim().is_empty() {
            return end;
        }
    }
    text.len()
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = new_text.replace(['\r', '\n'], " ");

        let updated: SharedString =
            (self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..]).into();
        let changed = updated != self.content;
        self.content = updated;
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(TextInputEvent::Changed(self.content.to_string()));
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextInputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.shown() {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let left = bounds.left() - self.scroll_x;
        Some(Bounds::from_corners(
            point(left + last_layout.x_for_index(self.to_shown(range.start)), bounds.top()),
            point(left + last_layout.x_for_index(self.to_shown(range.end)), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.shown() {
            return None;
        }
        let utf8_index = self.from_shown(last_layout.closest_index_for_x(line_point.x + self.scroll_x));
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: ShapedLine,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_x: Pixels,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = Theme::get(cx);
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let focused = input.focus_handle.is_focused(window);
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), theme.on_surface_variant)
        } else {
            (input.shown(), style.color)
        };
        let selected_range = input.to_shown(selected_range.start)..input.to_shown(selected_range.end);
        let cursor = input.to_shown(cursor);
        let marked_range = input.marked_range.as_ref().map(|r| input.to_shown(r.start)..input.to_shown(r.end));

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = marked_range.as_ref() {
            vec![
                TextRun { len: marked_range.start, ..run.clone() },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun { len: display_text.len() - marked_range.end, ..run },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(display_text, font_size, &runs, None);

        // Défilement : le curseur reste dans la partie visible ; sans focus,
        // on montre le début du texte (le domaine d'une adresse).
        let cursor_x = if input.content.is_empty() { px(0.) } else { line.x_for_index(cursor) };
        let width = bounds.size.width;
        let mut scroll_x = input.scroll_x;
        if !focused || input.content.is_empty() || line.width() <= width {
            scroll_x = px(0.);
        } else {
            if cursor_x - scroll_x > width - px(2.) {
                scroll_x = cursor_x - width + px(2.);
            }
            if cursor_x < scroll_x {
                scroll_x = cursor_x;
            }
            scroll_x = scroll_x.min(line.width() - width + px(2.)).max(px(0.));
        }
        let left = bounds.left() - scroll_x;

        let (selection, cursor) = if !focused {
            (None, None)
        } else if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(left + cursor_x, bounds.top()),
                        size(px(1.5), bounds.bottom() - bounds.top()),
                    ),
                    theme.primary,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(selected_range.start), bounds.top()),
                        point(left + line.x_for_index(selected_range.end), bounds.bottom()),
                    ),
                    theme.primary.opacity(0.3),
                )),
                None,
            )
        };
        PrepaintState { line, cursor, selection, scroll_x }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);

        let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
        let line_height = window.line_height();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection)
            }
            if let Err(error) =
                prepaint.line.paint(origin, line_height, TextAlign::Left, None, window, cx)
            {
                log::debug!("dessin du champ de texte : {error:#}");
            }
            if let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });

        let line = prepaint.line.clone();
        let scroll_x = prepaint.scroll_x;
        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_stays_on_one_line() {
        assert_eq!(single_line("  https://a.test/\r\n"), "https://a.test/");
        assert_eq!(single_line("a\nb"), "a b");
        assert_eq!(single_line("https://a.test/x?b=1\n  &c=2\n"), "https://a.test/x?b=1&c=2");
    }

    #[test]
    fn word_movement_stops_at_words_and_punctuation() {
        // Mots : « https » 0..5, « example.org » 8..19, « a » 20, « path » 22..26.
        let text = "https://example.org/a path";
        assert_eq!(previous_word_start(text, text.len()), 22);
        assert_eq!(previous_word_start(text, 22), 20);
        assert_eq!(previous_word_start(text, 3), 0);
        assert_eq!(previous_word_start(text, 0), 0);
        assert_eq!(next_word_end(text, 0), 5);
        assert_eq!(next_word_end(text, 21), text.len());
        assert_eq!(next_word_end(text, text.len()), text.len());
    }

    #[test]
    fn word_movement_handles_accents() {
        let text = "météo à Paris";
        let end_of_first = "météo".len();
        assert_eq!(next_word_end(text, 0), end_of_first);
        assert_eq!(previous_word_start(text, end_of_first), 0);
        assert_eq!(previous_word_start(text, text.len()), text.len() - "Paris".len());
    }
}
