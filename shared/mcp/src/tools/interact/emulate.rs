//! Émulation d'un appareil, d'un réseau, d'un lieu ou de préférences.

use std::time::Duration;

use serde_json::{Map, Value, json};

use super::navigate::reload_and_wait;
use super::page::{Page, Stop};
use super::{choice, text};
use crate::ctx::{Ctx, Output, lock};
use crate::tools::page_id;

/// Réseaux de Chrome : octets par seconde reçus et envoyés, latence en ms, et
/// allongement des délais d'attente.
const NETWORKS: &[(&str, f64, f64, f64, f64)] = &[
    ("Offline", 0., 0., 0., 1.),
    ("Slow 3G", 50_000., 50_000., 2000., 10.),
    ("Fast 3G", 180_000., 84_375., 562.5, 5.),
    ("Slow 4G", 180_000., 84_375., 562.5, 2.5),
    ("Fast 4G", 1_012_500., 168_750., 165., 1.),
];

/// Préférences CSS : paramètre, propriété, nom affiché et valeurs.
const MEDIA: &[(&str, &str, &str, &[&str])] = &[
    ("colorScheme", "prefers-color-scheme", "color scheme", &["dark", "light", "auto"]),
    ("forcedColors", "forced-colors", "forced-colors", &["active", "none", "auto"]),
    ("prefersContrast", "prefers-contrast", "prefers-contrast", &["more", "less", "custom", "no-preference", "auto"]),
    ("prefersReducedMotion", "prefers-reduced-motion", "prefers-reduced-motion", &["reduce", "no-preference", "auto"]),
];

pub fn params() -> Vec<(&'static str, Value)> {
    let networks: Vec<&str> = NETWORKS.iter().map(|network| network.0).collect();
    let mut params = vec![
        page_id(),
        ("networkConditions", choice(&networks, "Réseau bridé. Sans lui, le réseau n'est pas limité.")),
        (
            "cpuThrottlingRate",
            json!({ "type": "number", "minimum": 1, "maximum": 20, "description": "Ralentissement du processeur (4 : quatre fois plus lent). 1 ou rien : aucun." }),
        ),
        ("geolocation", text("Position émulée, `<latitude>,<longitude>` (-90 à 90, -180 à 180). Rien : la vraie.")),
        ("userAgent", text("Agent utilisateur émulé. Rien ou vide : le vrai.")),
        (
            "viewport",
            text(
                "Écran émulé, `<largeur>x<hauteur>x<densité>[,mobile][,touch][,landscape]` ; « mobile » et « touch » pour un téléphone, « landscape » pour l'orientation paysage. Rien : le vrai.",
            ),
        ),
        (
            "extraHttpHeaders",
            text(
                "En-têtes HTTP ajoutés à chaque requête de la page, en JSON : {\"X-Essai\": \"valeur\"}. Ils restent jusqu'à ce qu'un texte vide les retire.",
            ),
        ),
    ];
    params.extend(
        MEDIA
            .iter()
            .map(|(name, feature, _, values)| (*name, choice(values, &format!("Préférence CSS `{feature}` émulée. Rien ou « auto » : la vraie.")))),
    );
    params
}

#[derive(Clone, PartialEq)]
struct Viewport {
    width: u32,
    height: u32,
    scale: f64,
    mobile: bool,
    touch: bool,
    landscape: bool,
}

/// Réglages d'émulation d'une page.
#[derive(Clone, Default, PartialEq)]
pub struct Emulation {
    /// Place dans [`NETWORKS`].
    network: Option<usize>,
    cpu: Option<f64>,
    geolocation: Option<(f64, f64)>,
    user_agent: String,
    /// Valeurs des préférences de [`MEDIA`], vides sans émulation.
    media: [String; MEDIA.len()],
    viewport: Option<Viewport>,
    headers: Map<String, Value>,
}

impl Emulation {
    pub fn cpu_factor(&self) -> f64 {
        self.cpu.unwrap_or(1.)
    }

    pub fn network_factor(&self) -> f64 {
        self.network.map_or(1., |network| NETWORKS[network].4)
    }

    /// Rappel des réglages en cours, joint à chaque réponse.
    pub fn describe(&self, timeout: Duration) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(network) = self.network {
            lines.push(format!("Emulating network conditions: {}", NETWORKS[network].0));
            lines.push(format!("Default navigation timeout set to {} ms", timeout.as_millis()));
        }
        if let Some((latitude, longitude)) = self.geolocation {
            lines.push(format!("Emulating geolocation: latitude={latitude}, longitude={longitude}"));
        }
        if let Some(Viewport { width, height, scale, mobile, touch, landscape }) = &self.viewport {
            lines.push(format!(
                "Emulating viewport: {{\"deviceScaleFactor\":{scale},\"isMobile\":{mobile},\"hasTouch\":{touch},\"isLandscape\":{landscape},\"width\":{width},\"height\":{height}}}"
            ));
        }
        if !self.user_agent.is_empty() {
            lines.push(format!("Emulating user agent: {}", self.user_agent));
        }
        if let Some(cpu) = self.cpu {
            lines.push(format!("Emulating CPU throttling: {cpu}x slowdown"));
        }
        let media = MEDIA.iter().zip(&self.media).filter(|(_, value)| !value.is_empty());
        lines.extend(media.map(|((_, _, name, _), value)| format!("Emulating {name}: {value}")));
        lines
    }

    /// Lit les réglages voulus ; ceux d'en-têtes restent s'ils ne sont pas donnés.
    fn read(args: &Value, previous: &Self) -> Result<Self, String> {
        let field = |name: &str| args.get(name).and_then(Value::as_str).filter(|value| !value.is_empty());
        let network = field("networkConditions")
            .map(|name| NETWORKS.iter().position(|network| network.0 == name).ok_or_else(|| format!("réseau inconnu : {name}")))
            .transpose()?;
        let cpu = match args.get("cpuThrottlingRate").and_then(Value::as_f64) {
            Some(rate) if !(1. ..=20.).contains(&rate) => return Err("« cpuThrottlingRate » va de 1 à 20".into()),
            rate => rate.filter(|rate| *rate > 1.),
        };
        let mut media = <[String; MEDIA.len()]>::default();
        for (value, (name, _, _, known)) in media.iter_mut().zip(MEDIA) {
            match field(name) {
                None | Some("auto") => {},
                Some(chosen) if known.contains(&chosen) => *value = chosen.to_owned(),
                Some(other) => return Err(format!("« {name} » ne connaît pas « {other} » : {}", known.join(", "))),
            }
        }
        Ok(Self {
            network,
            cpu,
            geolocation: field("geolocation").map(geolocation).transpose()?,
            user_agent: field("userAgent").unwrap_or_default().to_owned(),
            media,
            viewport: field("viewport").map(viewport).transpose()?,
            headers: match args.get("extraHttpHeaders") {
                None | Some(Value::Null) => previous.headers.clone(),
                Some(value) => headers(value)?,
            },
        })
    }

    /// Commandes de ces réglages, sauf ceux déjà en place dans `current`.
    /// `whole` : la page entière, et non un de ses cadres.
    fn commands(&self, current: &Self, whole: bool) -> Vec<(&'static str, Value)> {
        let mut commands = Vec::new();
        if self.network != current.network {
            let (_, download, upload, latency, _) = self.network.map_or(("", -1., -1., 0., 1.), |network| NETWORKS[network]);
            let offline = self.network == Some(0);
            commands.push(("Network.enable", json!({})));
            commands.push((
                "Network.emulateNetworkConditions",
                json!({ "offline": offline, "downloadThroughput": download, "uploadThroughput": upload, "latency": latency }),
            ));
        }
        if self.cpu != current.cpu {
            commands.push(("Emulation.setCPUThrottlingRate", json!({ "rate": self.cpu_factor() })));
        }
        if self.user_agent != current.user_agent {
            commands.push(("Emulation.setUserAgentOverride", json!({ "userAgent": self.user_agent })));
        }
        if self.media != current.media {
            let features: Vec<Value> = MEDIA.iter().zip(&self.media).map(|(media, value)| json!({ "name": media.1, "value": value })).collect();
            commands.push(("Emulation.setEmulatedMedia", json!({ "features": features })));
        }
        if self.headers != current.headers {
            commands.push(("Network.enable", json!({})));
            commands.push(("Network.setExtraHTTPHeaders", json!({ "headers": self.headers })));
        }
        if self.geolocation != current.geolocation {
            commands.push(match self.geolocation {
                Some((latitude, longitude)) => {
                    ("Emulation.setGeolocationOverride", json!({ "latitude": latitude, "longitude": longitude, "accuracy": 0 }))
                },
                None => ("Emulation.clearGeolocationOverride", json!({})),
            });
        }
        if self.viewport != current.viewport {
            let touch = self.viewport.as_ref().is_some_and(|viewport| viewport.touch);
            if whole {
                commands.push(match &self.viewport {
                    Some(viewport) => {
                        let (kind, angle) = if viewport.landscape { ("landscapePrimary", 90) } else { ("portraitPrimary", 0) };
                        let screen = json!({
                            "width": viewport.width,
                            "height": viewport.height,
                            "deviceScaleFactor": viewport.scale,
                            "mobile": viewport.mobile,
                            "screenOrientation": { "type": kind, "angle": angle },
                        });
                        ("Emulation.setDeviceMetricsOverride", screen)
                    },
                    None => ("Emulation.clearDeviceMetricsOverride", json!({})),
                });
            }
            commands.push(("Emulation.setTouchEmulationEnabled", json!({ "enabled": touch })));
        }
        commands
    }

    /// Un site ne regarde qu'au chargement s'il est sur un téléphone.
    fn phone(&self) -> (bool, bool) {
        self.viewport.as_ref().map_or((false, false), |viewport| (viewport.mobile, viewport.touch))
    }
}

/// Lit `<latitude>,<longitude>`.
fn geolocation(value: &str) -> Result<(f64, f64), String> {
    let numbers = value.split_once(',').and_then(|(latitude, longitude)| Some((latitude.trim().parse().ok()?, longitude.trim().parse().ok()?)));
    numbers
        .filter(|(latitude, longitude)| (-90. ..=90.).contains(latitude) && (-180. ..=180.).contains(longitude))
        .ok_or_else(|| format!("position « {value} » illisible : donner <latitude>,<longitude>"))
}

/// Lit `<largeur>x<hauteur>x<densité>[,mobile][,touch][,landscape]`.
fn viewport(value: &str) -> Result<Viewport, String> {
    let error = || format!("écran « {value} » illisible : donner <largeur>x<hauteur>x<densité>[,mobile][,touch][,landscape]");
    let mut parts = value.split(',').map(str::trim);
    let sizes: Vec<&str> = parts.next().unwrap_or_default().split('x').collect();
    let (width, height, scale) = match sizes[..] {
        [width, height] => (width, height, "1"),
        [width, height, scale] => (width, height, scale),
        _ => return Err(error()),
    };
    let size = |text: &str| text.parse::<u32>().ok().filter(|size| *size > 0).ok_or_else(error);
    let scale = scale.parse::<f64>().ok().filter(|scale| *scale > 0. && scale.is_finite()).ok_or_else(error)?;
    let mut viewport = Viewport { width: size(width)?, height: size(height)?, scale, mobile: false, touch: false, landscape: false };
    for option in parts {
        match option {
            "mobile" => viewport.mobile = true,
            "touch" => viewport.touch = true,
            "landscape" => viewport.landscape = true,
            _ => return Err(error()),
        }
    }
    Ok(viewport)
}

/// Lit des en-têtes, écrits en JSON ou donnés en objet.
fn headers(value: &Value) -> Result<Map<String, Value>, String> {
    let parsed = match value.as_str() {
        Some("") => return Ok(Map::new()),
        Some(text) => serde_json::from_str(text).map_err(|error| format!("en-têtes illisibles : {error}"))?,
        None => value.clone(),
    };
    match parsed {
        Value::Object(headers) if headers.values().all(Value::is_string) => Ok(headers),
        _ => Err("les en-têtes doivent être un objet JSON de textes".into()),
    }
}

pub fn emulate(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = Page::open(ctx, args)?;
    let current = lock(&page.state.interact).emulation.clone();
    let wanted = Emulation::read(args, &current)?;
    // Retenus d'abord : un nouveau cadre les reçoit, et les délais s'allongent.
    lock(&page.state.interact).emulation = wanted.clone();
    let applied = (|| {
        let reload = wanted.phone() != current.phone();
        let offline = wanted.network == Some(0);
        // Hors ligne, la page ne pourrait plus se recharger : elle le fait avant.
        if reload && offline {
            let online = Emulation { network: current.network, ..wanted.clone() };
            page.apply(&online, &current)?;
            page.reload_for_emulation()?;
            return page.apply(&wanted, &online);
        }
        page.apply(&wanted, &current)?;
        if reload { page.reload_for_emulation() } else { Ok(()) }
    })();
    match applied {
        Ok(()) | Err(Stop::Dialog) => page.reply("Emulation configured successfully").done(),
        Err(stop) => Err(page.explain(stop)),
    }
}

impl Page<'_> {
    fn apply(&self, wanted: &Emulation, current: &Emulation) -> Result<(), Stop> {
        for (method, params) in wanted.commands(current, true) {
            self.cdp(None, method, params)?;
        }
        for frame in self.sessions() {
            for (method, params) in wanted.commands(current, false) {
                let _ = self.cdp(Some(&frame), method, params);
            }
        }
        Ok(())
    }

    fn reload_for_emulation(&self) -> Result<(), Stop> {
        match reload_and_wait(self) {
            // Un chargement trop long n'annule pas les réglages.
            Err(Stop::Failed(_)) => Ok(()),
            result => result,
        }
    }
}

/// Donne à un nouveau cadre d'un autre site les réglages de sa page.
pub fn apply_to_frame(page: &Page, session: &str) -> Result<(), Stop> {
    let emulation = lock(&page.state.interact).emulation.clone();
    for (method, params) in emulation.commands(&Emulation::default(), false) {
        page.cdp(Some(session), method, params)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read() {
        let screen = viewport("400x700x2,mobile,touch").unwrap();
        assert_eq!((screen.width, screen.height, screen.scale, screen.mobile, screen.landscape), (400, 700, 2., true, false));
        assert!(viewport("400").is_err() && viewport("0x5x1").is_err() && viewport("400x700,tablette").is_err());
        assert_eq!(geolocation("48.8,-2.3").unwrap(), (48.8, -2.3));
        assert!(geolocation("91,0").is_err() && geolocation("Paris").is_err());
        assert!(headers(&json!("{\"A\": 1}")).is_err() && headers(&json!("")).unwrap().is_empty());
    }

    #[test]
    fn headers_alone_survive_a_new_call() {
        let first = Emulation::read(&json!({ "extraHttpHeaders": "{\"A\": \"1\"}", "cpuThrottlingRate": 4 }), &Emulation::default()).unwrap();
        let second = Emulation::read(&json!({}), &first).unwrap();
        assert!(second.headers == first.headers && second.cpu.is_none());
        assert_eq!(second.commands(&first, true), [("Emulation.setCPUThrottlingRate", json!({ "rate": 1. }))]);
    }
}
