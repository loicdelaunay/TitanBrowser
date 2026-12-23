//! Problèmes relevés par le moteur (domaine Audits), l'onglet « Issues » de Chrome.

use serde_json::{Value, json};

/// Exemples gardés pour un même problème.
const EXAMPLES: usize = 20;

/// Problèmes de même nature, regroupés.
pub struct Issue {
    /// Code du moteur, suivi de sa raison s'il en donne une.
    pub key: String,
    pub count: usize,
    pub details: Vec<Value>,
}

impl Issue {
    /// `issue` : `Audits.InspectorIssue`.
    pub fn new(issue: &Value) -> Self {
        let code = issue["code"].as_str().unwrap_or("Issue");
        // `details` n'a qu'une propriété : celle du code.
        let details = issue["details"].as_object().and_then(|details| details.values().next()).cloned().unwrap_or(Value::Null);
        let key = match reason(&details) {
            Some(reason) => format!("{code}::{reason}"),
            None => code.to_owned(),
        };
        Self { key, count: 1, details: vec![details] }
    }

    /// Ajoute un problème de même clé, sauf s'il est déjà connu.
    pub fn merge(&mut self, other: Self) {
        if self.details.contains(&other.details[0]) {
            return;
        }
        self.count += 1;
        if self.details.len() < EXAMPLES {
            self.details.extend(other.details);
        }
    }

    pub fn title(&self) -> String {
        let (code, reason) = self.key.split_once("::").unwrap_or((&self.key, ""));
        if let Some((_, title)) = TITLES.iter().find(|(known, _)| *known == reason) {
            return (*title).to_owned();
        }
        let title = TITLES.iter().find(|(known, _)| *known == code).map_or(code, |(_, title)| title);
        if reason.is_empty() { title.to_owned() } else { format!("{title} : {reason}") }
    }
}

/// Raison précise : le premier champ dont le nom l'annonce.
fn reason(details: &Value) -> Option<String> {
    let cors = details["corsErrorStatus"]["corsError"].as_str().map(str::to_owned);
    cors.or_else(|| {
        details.as_object()?.iter().find_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            if !["reason", "reasons", "type", "error"].iter().any(|end| name.ends_with(end)) || name == "resourcetype" {
                return None;
            }
            match value {
                Value::String(text) => Some(text.clone()),
                Value::Array(list) => list.first()?.as_str().map(str::to_owned),
                _ => None,
            }
        })
    })
}

/// Ligne « ressource touchée » d'un exemple. `reqid` : numéro d'une requête du
/// moteur ; `uid` : uid d'un nœud.
pub fn affected(details: &Value, control: bool, reqid: impl Fn(&str) -> Option<u64>, uid: impl Fn(u64) -> Option<String>) -> String {
    let mut data = details.clone();
    let mut parts = Vec::new();
    let Some(fields) = data.as_object_mut() else { return format!("data={data}") };
    for name in ["violatingNodeId", "nodeId", "documentNodeId"] {
        if let Some(uid) = fields.get(name).and_then(Value::as_u64).and_then(&uid) {
            parts.push(format!("uid={uid}"));
            fields.remove(name);
        }
    }
    let request = fields.get("request").or_else(|| fields.get("affectedRequest"));
    if let Some(request) = request {
        let known = request["requestId"].as_str().and_then(&reqid);
        match (known, request["url"].as_str()) {
            (Some(id), _) => parts.push(format!("reqid={id}")),
            (None, Some(url)) => parts.push(format!("url={url}")),
            _ => {},
        }
    }
    fields.remove("errorType");
    fields.remove("frameId");
    // La ligne d'un cookie contient sa valeur.
    if !control && fields.contains_key("rawCookieLine") {
        fields.insert("rawCookieLine".into(), json!(super::network::MASKED));
    }
    parts.push(format!("data={data}"));
    parts.join(" ")
}

/// Titres, par raison ou par code.
const TITLES: &[(&str, &str)] = &[
    ("FormLabelForNameError", "L'attribut « for » d'une étiquette donne le nom d'un champ au lieu de son id"),
    ("FormLabelForMatchesNonExistingIdError", "L'attribut « for » d'une étiquette ne correspond à aucun id"),
    ("FormLabelHasNeitherForNorNestedInputError", "Une étiquette n'est liée à aucun champ de formulaire"),
    ("FormInputWithNoLabelError", "Un champ de formulaire n'a pas d'étiquette"),
    ("FormDuplicateIdForInputError", "Plusieurs champs de formulaire ont le même id"),
    ("FormEmptyIdAndNameAttributesForInputError", "Un champ de formulaire n'a ni id ni name"),
    ("FormAutocompleteAttributeEmptyError", "Un champ de formulaire a un attribut autocomplete vide"),
    ("FormAriaLabelledByToNonExistingIdError", "Un attribut aria-labelledby ne correspond à aucun id"),
    ("CrossOriginPortalPostMessageError", "Message refusé entre deux origines"),
    ("kInlineViolation", "La politique de sécurité (CSP) bloque du code en ligne"),
    ("kEvalViolation", "La politique de sécurité (CSP) bloque « eval »"),
    ("kURLViolation", "La politique de sécurité (CSP) bloque une adresse"),
    ("AttributionReportingIssue", "Problème d'attribution publicitaire"),
    ("BlockedByResponseIssue", "Réponse bloquée par les en-têtes COEP, COOP ou CORP"),
    ("BounceTrackingIssue", "État effacé : pistage par rebond"),
    ("ClientHintIssue", "Indications client (Client Hints) mal déclarées"),
    ("ContentSecurityPolicyIssue", "Contenu bloqué par la politique de sécurité (CSP)"),
    ("CookieDeprecationMetadataIssue", "Cookies tiers bientôt refusés"),
    ("CookieIssue", "Cookie refusé ou bientôt refusé"),
    ("CorsIssue", "Requête bloquée par les règles CORS"),
    ("DeprecationIssue", "Fonction du web obsolète"),
    ("ElementAccessibilityIssue", "Élément mal utilisable par les outils d'accessibilité"),
    ("FederatedAuthRequestIssue", "Échec d'une connexion fédérée (FedCM)"),
    ("FederatedAuthUserInfoRequestIssue", "Échec d'une demande d'identité fédérée (FedCM)"),
    ("GenericIssue", "Problème dans la page"),
    ("HeavyAdIssue", "Publicité trop gourmande"),
    ("LowTextContrastIssue", "Texte trop peu contrasté"),
    ("MixedContentIssue", "Contenu non chiffré dans une page chiffrée"),
    ("NavigatorUserAgentIssue", "La page lit la chaîne d'agent utilisateur"),
    ("PartitioningBlobURLIssue", "Adresse blob d'une autre partition"),
    ("PropertyRuleIssue", "Règle @property mal écrite"),
    ("QuirksModeIssue", "Page affichée en mode de compatibilité (DOCTYPE absent ou ancien)"),
    ("SharedArrayBufferIssue", "SharedArrayBuffer sans isolation de la page"),
    ("SharedDictionaryIssue", "Dictionnaire de compression refusé"),
    ("SRIMessageSignatureIssue", "Signature d'intégrité refusée"),
    ("StylesheetLoadingIssue", "Feuille de styles non chargée"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_problems_are_grouped() {
        let raw = |node: u64| json!({ "code": "GenericIssue", "details": { "genericIssueDetails": { "errorType": "FormInputWithNoLabelError", "violatingNodeId": node } } });
        let mut issue = Issue::new(&raw(1));
        issue.merge(Issue::new(&raw(2)));
        issue.merge(Issue::new(&raw(2)));
        assert_eq!(issue.count, 2);
        assert_eq!(issue.title(), "Un champ de formulaire n'a pas d'étiquette");
        let line = affected(&issue.details[0], true, |_| None, |node| Some(format!("1_{node}")));
        assert_eq!(line, "uid=1_1 data={}");
    }

    #[test]
    fn cookie_lines_are_hidden_from_read_only_keys() {
        let details = json!({ "rawCookieLine": "a=1234", "request": { "requestId": "7", "url": "http://a/" } });
        let line = affected(&details, false, |id| (id == "7").then_some(3), |_| None);
        assert!(line.starts_with("reqid=3 ") && !line.contains("a=1234"), "{line}");
    }
}
