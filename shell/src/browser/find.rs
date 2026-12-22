//! Recherche dans la page (Ctrl+F, F3, Maj+F3) : une barre sous la page et
//! un script commun aux deux moteurs, qui surligne les occurrences.

use gpui::{ClickEvent, Context, Div, Entity, Window, div, prelude::*, px};
use serde_json::Value;
use titanfox_ipc::{ShellMsg, TabId};

use super::Browser;
use super::tools::Pending;
use crate::assets::Icon;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::{icon, icon_button};

/// Script de recherche. `__Q__` (requête), `__CS__` (respect de la casse) et
/// `__DIR__` (0 : nouvelle recherche, 1 : suivant, -1 : précédent,
/// 2 : effacer) sont remplacés avant l'envoi. Renvoie `{"total", "current"}`.
const FIND_SCRIPT: &str = r#"(function (q, cs, dir) {
  const W = window;
  let st = W.__tfFind;
  function clear() {
    if (!st) return;
    for (const m of st.marks) {
      const p = m.parentNode;
      if (!p) continue;
      p.replaceChild(document.createTextNode(m.textContent), m);
      p.normalize();
    }
    st.marks = [];
  }
  if (dir === 2) { clear(); W.__tfFind = null; return JSON.stringify({ total: 0, current: 0 }); }
  if (!st || st.q !== q || st.cs !== cs || dir === 0) {
    clear();
    st = W.__tfFind = { q: q, cs: cs, marks: [], current: -1 };
    // Mode lecture : on cherche dans l'article affiché, pas dans la page derrière.
    const root = (W.__tfReader && W.__tfReader.root && W.__tfReader.root()) || document.body;
    if (q && root) {
      const needle = cs ? q : q.toLowerCase();
      const skip = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1, TEMPLATE: 1 };
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
        acceptNode: function (n) {
          const p = n.parentElement;
          if (!p || skip[p.tagName] || !n.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
          return NodeFilter.FILTER_ACCEPT;
        }
      });
      const nodes = [];
      while (walker.nextNode()) nodes.push(walker.currentNode);
      for (const node of nodes) {
        const text = node.nodeValue;
        const hay = cs ? text : text.toLowerCase();
        let idx = hay.indexOf(needle);
        if (idx < 0) continue;
        const frag = document.createDocumentFragment();
        let last = 0;
        while (idx >= 0 && st.marks.length < 5000) {
          frag.appendChild(document.createTextNode(text.slice(last, idx)));
          const m = document.createElement('mark');
          m.setAttribute('data-titanfox-find', '');
          m.style.cssText = 'background:#ffe082;color:#000;border-radius:2px;padding:0;margin:0';
          m.textContent = text.slice(idx, idx + needle.length);
          frag.appendChild(m);
          st.marks.push(m);
          last = idx + needle.length;
          idx = hay.indexOf(needle, last);
        }
        frag.appendChild(document.createTextNode(text.slice(last)));
        node.parentNode.replaceChild(frag, node);
        if (st.marks.length >= 5000) break;
      }
    }
    st.current = st.marks.length ? (dir === -1 ? st.marks.length - 1 : 0) : -1;
  } else if (st.marks.length) {
    st.current = (st.current + dir + st.marks.length) % st.marks.length;
  }
  st.marks.forEach(function (m, i) { m.style.background = i === st.current ? '#ff9632' : '#ffe082'; });
  const cur = st.marks[st.current];
  if (cur) cur.scrollIntoView({ block: 'center', inline: 'nearest' });
  return JSON.stringify({ total: st.marks.length, current: st.current + 1 });
})(__Q__, __CS__, __DIR__)"#;

/// Script prêt à envoyer.
pub(super) fn find_script(query: &str, case_sensitive: bool, direction: i32) -> String {
    let quoted = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    FIND_SCRIPT
        .replace("__Q__", &quoted)
        .replace("__CS__", if case_sensitive { "true" } else { "false" })
        .replace("__DIR__", &direction.to_string())
}

/// Résultat du script : du JSON, éventuellement encodé une seconde fois en
/// chaîne par le moteur.
pub(super) fn parse_result(text: &str) -> Option<(u32, u32)> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    if let Value::String(inner) = &value {
        value = serde_json::from_str(inner).ok()?;
    }
    let total = value.get("total")?.as_u64()? as u32;
    let current = value.get("current")?.as_u64()? as u32;
    Some((total, current))
}

/// Barre de recherche ouverte.
pub(super) struct FindBar {
    pub input: Entity<TextInput>,
    pub tab: TabId,
    pub case_sensitive: bool,
    pub total: u32,
    pub current: u32,
    /// Une recherche a déjà répondu pour la saisie actuelle.
    pub searched: bool,
}

impl Browser {
    /// Ctrl+F : ouvre la barre (ou sélectionne sa saisie).
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web() && tab.in_engine) else { return };
        let id = tab.id;
        if self.find.as_ref().is_some_and(|find| find.tab != id) {
            self.close_find(cx);
        }
        if self.find.is_none() {
            let input = cx.new(|cx| TextInput::new("Rechercher dans la page", window, cx));
            let subscription = cx.subscribe_in(&input, window, Self::on_find_event);
            self.find_subscription = Some(subscription);
            self.find = Some(FindBar { input, tab: id, case_sensitive: false, total: 0, current: 0, searched: false });
        }
        if let Some(find) = &self.find {
            find.input.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        }
        cx.notify();
    }

    /// Ferme la barre et retire les surlignages.
    pub(super) fn close_find(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = self.find.take() {
            self.find_subscription = None;
            if self.index_of(find.tab).is_some_and(|index| self.tabs[index].in_engine) {
                self.run_find(find.tab, "", false, 2);
            }
            cx.notify();
        }
    }

    /// F3 / Maj+F3 (et Entrée, flèches dans la saisie).
    pub(super) fn find_step(&mut self, direction: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            self.open_find(window, cx);
            return;
        };
        let query = find.input.read(cx).text().to_owned();
        if query.is_empty() {
            return;
        }
        let (tab, case_sensitive) = (find.tab, find.case_sensitive);
        self.run_find(tab, &query, case_sensitive, direction);
    }

    fn run_find(&mut self, id: TabId, query: &str, case_sensitive: bool, direction: i32) {
        let script = find_script(query, case_sensitive, direction);
        self.request(Pending::Find, |request| ShellMsg::EvalJs { id, request, script });
    }

    /// Réponse du script de recherche.
    pub(super) fn on_find_result(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else { return };
        if let Some((total, current)) = result.ok().as_deref().and_then(parse_result) {
            find.total = total;
            find.current = current;
            find.searched = true;
            cx.notify();
        }
    }

    /// Nouvelle recherche dans la page (saisie modifiée, page rechargée…).
    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else { return };
        let query = find.input.read(cx).text().to_owned();
        let (tab, case_sensitive) = (find.tab, find.case_sensitive);
        if query.is_empty() {
            if let Some(find) = self.find.as_mut() {
                find.total = 0;
                find.current = 0;
                find.searched = false;
            }
            self.run_find(tab, "", case_sensitive, 2);
            cx.notify();
        } else {
            self.run_find(tab, &query, case_sensitive, 0);
        }
    }

    fn on_find_event(&mut self, _: &Entity<TextInput>, event: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Changed(_) => self.refresh_find(cx),
            TextInputEvent::Submit(_) | TextInputEvent::Down => self.find_step(1, window, cx),
            TextInputEvent::Up => self.find_step(-1, window, cx),
            TextInputEvent::Cancel => {
                self.close_find(cx);
                self.focus_content(window, cx);
            },
            TextInputEvent::Blurred => {},
        }
    }

    pub(super) fn render_find_bar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = Theme::get(cx);
        let find = self.find.as_ref()?;
        if self.tabs.get(self.active).map(|tab| tab.id) != Some(find.tab) {
            return None;
        }
        let empty = find.input.read(cx).text().is_empty();
        let status = if empty || !find.searched {
            String::new()
        } else if find.total == 0 {
            "Aucun résultat".to_owned()
        } else if find.total >= 5000 {
            format!("{} sur 5000+", find.current)
        } else {
            format!("{} sur {}", find.current, find.total)
        };
        let status_color = if !empty && find.searched && find.total == 0 { theme.error } else { theme.on_surface_variant };
        let case_sensitive = find.case_sensitive;
        let (case_bg, case_fg) = if case_sensitive {
            (theme.secondary_container, theme.on_secondary_container)
        } else {
            (gpui::transparent_black(), theme.on_surface_variant)
        };
        let case_hover = theme.hover(case_fg);
        Some(
            div()
                .h(sp(44.))
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .gap(sp(6.))
                .px(sp(12.))
                .child(icon(Icon::Search, ic(18.), theme.on_surface_variant))
                .child(
                    div()
                        .w(px(280.))
                        .h(sp(32.))
                        .px(sp(10.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(theme.surface_container_highest)
                        .child(find.input.clone()),
                )
                .child(div().min_w(px(90.)).label_medium().text_color(status_color).child(status))
                .child(
                    icon_button("find-previous", Icon::ArrowUp, &theme)
                        .tooltip(crate::ui::tooltip("Précédent (Maj+F3)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.find_step(-1, window, cx))),
                )
                .child(
                    icon_button("find-next", Icon::ArrowDown, &theme)
                        .tooltip(crate::ui::tooltip("Suivant (F3, Entrée)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.find_step(1, window, cx))),
                )
                .child(
                    div()
                        .id("find-case")
                        .size(sp(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(case_bg)
                        .hover(move |style| style.bg(case_hover))
                        .tooltip(crate::ui::tooltip("Respecter la casse"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(find) = this.find.as_mut() {
                                find.case_sensitive = !find.case_sensitive;
                            }
                            this.refresh_find(cx);
                            cx.notify();
                        }))
                        .child(icon(Icon::MatchCase, ic(20.), case_fg)),
                )
                .child(div().flex_1())
                .child(
                    icon_button("find-close", Icon::Close, &theme)
                        .tooltip(crate::ui::tooltip("Fermer (Échap)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_find(cx);
                            this.focus_content(window, cx);
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_quoted_safely() {
        let script = find_script("l'été \"x\" </script>", true, -1);
        assert!(script.contains(r#"("l'été \"x\" </script>", true, -1)"#));
        assert!(!script.contains("__Q__"));
    }

    #[test]
    fn results_are_read_even_when_encoded_twice() {
        assert_eq!(parse_result(r#"{"total":12,"current":3}"#), Some((12, 3)));
        assert_eq!(parse_result(r#""{\"total\":0,\"current\":0}""#), Some((0, 0)));
        assert_eq!(parse_result("null"), None);
    }
}
