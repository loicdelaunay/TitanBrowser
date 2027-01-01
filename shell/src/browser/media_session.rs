//! Vidéos de YouTube au nom du compte de l'utilisateur, quand le site exige
//! une connexion : l'accord, demandé par TitanFox lui-même, puis la lecture de
//! la session par le moteur et sa remise au gestionnaire de téléchargements.
//!
//! Ni la page ni l'addon ne voient la session, et aucun des deux ne peut
//! donner l'accord : ils ne font que demander « avec la session ».

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{Context, Div, Stateful, Window, div, prelude::*, px};
use serde_json::Value;
use titanfox_addons::{Reply, SESSION_ALWAYS};
use titanfox_downloads::{Cookie, MediaRequest, Session};
use titanfox_ipc::{ShellMsg, TabId};

use super::Browser;
use crate::theme::{Theme, Typography, sp};
use crate::ui::{filled_button, switch, text_button};

/// Accord donné pour une vidéo : vaut pour son analyse puis ses téléchargements.
const GRANT_TIME: Duration = Duration::from_secs(3600);
/// Le moteur répond aussitôt ; au-delà, il ne répondra pas.
const COOKIES_TIME: Duration = Duration::from_secs(15);

/// Ce qui est demandé au nom du compte.
pub(super) enum Work {
    Info { url: String },
    Download { request: MediaRequest },
}

impl Work {
    fn url(&self) -> &str {
        match self {
            Self::Info { url } => url,
            Self::Download { request } => &request.url,
        }
    }
}

pub(super) struct Asked {
    tab: TabId,
    addon: String,
    work: Work,
    reply: Reply,
}

/// Question affichée.
struct Prompt {
    asked: Asked,
    addon_name: String,
    /// « Toujours pour YouTube » : proposé, et choisi.
    can_remember: bool,
    always: bool,
}

struct Grant {
    addon: String,
    url: String,
    at: Instant,
}

#[derive(Default)]
pub(super) struct MediaSessionState {
    prompt: Option<Prompt>,
    grant: Option<Grant>,
    /// Lectures de cookies demandées au moteur.
    reading: HashMap<u64, Asked>,
    next: u64,
}

impl MediaSessionState {
    pub fn is_asking(&self) -> bool {
        self.prompt.is_some()
    }
}

/// Adresse de YouTube, en https.
pub(super) fn is_youtube(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https" && url.host_str().is_some_and(|host| host == "youtube.com" || host.ends_with(".youtube.com"))
    })
}

fn origin(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    Some(format!("{}/", url.origin().ascii_serialization()))
}

impl Browser {
    /// Origine de la page de l'onglet, si c'est YouTube et qu'elle est affichée.
    fn youtube_in_front(&self, tab: TabId) -> Option<String> {
        let shown = self.tabs.get(self.active).filter(|active| active.id == tab)?;
        is_youtube(&shown.url).then(|| origin(&shown.url)).flatten()
    }

    /// Un addon demande `work` avec la session YouTube de l'utilisateur.
    pub(super) fn ask_media_session(&mut self, tab: TabId, addon: String, work: Work, reply: Reply, cx: &mut Context<Self>) {
        let asked = Asked { tab, addon, work, reply };
        if self.youtube_in_front(tab).is_none() || !is_youtube(asked.work.url()) {
            return self.refuse_media(&asked, "votre session ne sert que sur la page YouTube affichée", "session");
        }
        let registry = self.addons.registry();
        let always = !self.is_private() && registry.is_some_and(|registry| registry.session_always(&asked.addon));
        let granted = self
            .media_session
            .grant
            .as_ref()
            .is_some_and(|grant| grant.addon == asked.addon && grant.url == asked.work.url() && grant.at.elapsed() < GRANT_TIME);
        if always || granted {
            return self.read_media_session(asked, cx);
        }
        if self.media_session.prompt.is_some() || self.page_dialog.is_some() {
            return self.refuse_media(&asked, "une autre question est déjà affichée", "session");
        }
        let (addon_name, can_remember) = registry.map_or_else(Default::default, |registry| {
            // Navigation privée : rien n'est retenu.
            let can = !self.is_private() && registry.offers_session_always(&asked.addon);
            (registry.name(&asked.addon).unwrap_or_default().to_owned(), can)
        });
        self.media_session.prompt = Some(Prompt { asked, addon_name, can_remember, always: false });
        // La page est cachée pendant la question : elle ne peut ni l'imiter ni la recouvrir.
        self.sync_content();
        cx.notify();
    }

    fn refuse_media(&self, asked: &Asked, reason: &str, code: &str) {
        self.run_in_page(asked.tab, asked.reply.refusal(reason, code));
    }

    fn answer_media_session(&mut self, accepted: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.media_session.prompt.take() else { return };
        self.sync_content();
        cx.notify();
        if !accepted {
            return self.refuse_media(&prompt.asked, "votre session n'a pas été utilisée", "cancelled");
        }
        let (addon, url) = (prompt.asked.addon.clone(), prompt.asked.work.url().to_owned());
        self.media_session.grant = Some(Grant { addon: addon.clone(), url, at: Instant::now() });
        if prompt.always && prompt.can_remember {
            self.set_addon_setting(addon, SESSION_ALWAYS.into(), Value::Bool(true), window, cx);
        }
        self.read_media_session(prompt.asked, cx);
    }

    /// Demande au moteur les cookies de la page affichée, dans cette fenêtre :
    /// une navigation privée ne donne que les siens, et à elle seule.
    fn read_media_session(&mut self, asked: Asked, cx: &mut Context<Self>) {
        // Vérifié de nouveau : la page a pu changer pendant la question.
        let Some(origin) = self.youtube_in_front(asked.tab) else {
            return self.refuse_media(&asked, "la page YouTube n'est plus affichée", "session");
        };
        self.media_session.next += 1;
        let request = self.media_session.next;
        self.send(ShellMsg::ReadCookies { id: asked.tab, request, origin });
        self.media_session.reading.insert(request, asked);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COOKIES_TIME).await;
            let _ = this.update(cx, |this, _| {
                if let Some(asked) = this.media_session.reading.remove(&request) {
                    this.refuse_media(&asked, "le moteur n'a pas donné votre session", "session");
                }
            });
        })
        .detach();
    }

    /// Cookies lus par le moteur.
    pub(super) fn on_media_cookies(
        &mut self,
        request: u64,
        result: Result<Vec<titanfox_ipc::Cookie>, String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = self.media_session.reading.remove(&request) else { return };
        let cookies: Vec<Cookie> = match result {
            Ok(cookies) => cookies.into_iter().map(convert).collect(),
            Err(error) => return self.refuse_media(&asked, &error, "session"),
        };
        let session = Session::youtube(&cookies);
        if !session.signed_in() {
            return self.refuse_media(&asked, "vous n'êtes pas connecté à YouTube dans TitanFox", "signed_out");
        }
        match asked.work {
            Work::Info { url } => self.find_media(asked.tab, url, Some(session), asked.reply, cx),
            Work::Download { request } => self.add_media(asked.tab, request, Some(session), asked.reply, window, cx),
        }
    }

    pub(super) fn render_media_session_dialog(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let theme = Theme::get(cx);
        let prompt = self.media_session.prompt.as_ref()?;
        let text = |text: String| div().body_medium().text_color(theme.on_surface_variant).child(text);
        let private = if self.is_private() { " de cette fenêtre privée" } else { "" };
        let mut body = div()
            .w(sp(460.))
            .p(sp(24.))
            .flex()
            .flex_col()
            .gap(sp(14.))
            .rounded(px(28.))
            .bg(theme.surface_container_high)
            .text_color(theme.on_surface)
            .child(div().title_large().child("Utiliser votre session YouTube ?"))
            .child(text(format!(
                "L'addon « {} » demande à télécharger cette vidéo au nom du compte connecté à YouTube{private}.",
                prompt.addon_name
            )))
            .child(text("YouTube peut limiter ou suspendre un compte qui télécharge beaucoup.".into()))
            .child(text(
                "Votre session reste sur cet ordinateur : TitanFox la confie à yt-dlp le temps du téléchargement, puis l'efface. Ni la page ni l'addon ne la voient."
                    .into(),
            ));
        if prompt.can_remember {
            let toggle = |this: &mut Self, cx: &mut Context<Self>| {
                if let Some(prompt) = &mut this.media_session.prompt {
                    prompt.always = !prompt.always;
                    cx.notify();
                }
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().body_medium().child("Toujours pour YouTube"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .child("Quand YouTube l'exige, sans reposer la question. Se retire dans Réglages › Extensions et addons › Addons."),
                            ),
                    )
                    .child(switch("media-session-always", prompt.always, &theme).on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap(sp(8.))
                .child(
                    text_button("media-session-cancel", "Annuler", theme.primary)
                        .on_click(cx.listener(|this, _, window, cx| this.answer_media_session(false, window, cx))),
                )
                .child(
                    filled_button("media-session-ok", "Utiliser ma session", &theme)
                        .on_click(cx.listener(|this, _, window, cx| this.answer_media_session(true, window, cx))),
                ),
        );
        Some(
            div()
                .id("media-session-scrim")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.on_surface.opacity(0.32))
                .child(body),
        )
    }
}

fn convert(cookie: titanfox_ipc::Cookie) -> Cookie {
    Cookie {
        value: cookie.value.expose().to_owned(),
        name: cookie.name,
        domain: cookie.domain,
        path: cookie.path,
        secure: cookie.secure,
        http_only: cookie.http_only,
        expires: cookie.expires,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_youtube_is_accepted() {
        for url in ["https://www.youtube.com/watch?v=a", "https://m.youtube.com/", "https://youtube.com/"] {
            assert!(is_youtube(url), "{url}");
        }
        for url in ["http://www.youtube.com/", "https://youtube.com.pirate.net/", "https://notyoutube.com/", "https://pirate.net/?youtube.com", "titanfox://settings", ""] {
            assert!(!is_youtube(url), "{url}");
        }
        assert_eq!(origin("https://www.youtube.com/watch?v=a#t").as_deref(), Some("https://www.youtube.com/"));
    }
}
