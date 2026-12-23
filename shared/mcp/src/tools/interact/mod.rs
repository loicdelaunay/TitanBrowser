//! Voir la page et y agir : pages, navigation, instantané, souris, clavier,
//! formulaires, captures, émulation, JavaScript.
//!
//! - `page` : la page pilotée, ses cadres d'autres sites, ses dialogues et
//!   l'attente qui suit chaque action ;
//! - `element` : retrouver un élément par son uid et le point où cliquer ;
//! - les autres modules : les outils, par thème.
//!
//! Les réponses et les erreurs que Chrome DevTools MCP connaît aussi sont dans
//! ses mots, que les assistants connaissent ; ce qui est propre à TitanFox est
//! en français.

mod element;
mod emulate;
mod fill;
mod input;
mod keyboard;
mod navigate;
mod page;
mod screenshot;
mod script;
mod snapshot;
mod text;

use serde_json::{Value, json};

use super::{Tool, page_id};
pub use page::{State, on_event};

fn uid(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn flag(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn choice(values: &[&str], description: &str) -> Value {
    json!({ "type": "string", "enum": values, "description": description })
}

fn timeout() -> (&'static str, Value) {
    ("timeout", json!({ "type": "integer", "description": "Attente maximale en millisecondes ; 0 : le délai par défaut." }))
}

fn include_snapshot() -> (&'static str, Value) {
    ("includeSnapshot", flag("Joindre un instantané de la page à la réponse. Non par défaut."))
}

const UID: &str = "uid d'un élément de l'instantané de la page.";
const FILL_VALUE: &str = "Valeur à donner : le texte ; le nom de l'option pour une liste ; « true » ou « false » pour une case ou un interrupteur, « true » pour un bouton radio.";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "list_pages",
        description: "Liste les pages (onglets) ouvertes dans TitanFox, toutes fenêtres comprises.",
        read_only: true,
        concurrent: true,
        params: Vec::new,
        run: navigate::list_pages,
    },
    Tool {
        name: "select_page",
        description: "Choisit la page visée par les outils appelés ensuite sans pageId.",
        read_only: false,
        concurrent: true,
        params: || {
            vec![
                ("pageId*", json!({ "type": "number", "description": "Page à choisir (voir list_pages)." })),
                ("bringToFront", flag("Afficher aussi l'onglet au premier plan.")),
            ]
        },
        run: navigate::select_page,
    },
    Tool {
        name: "new_page",
        description: "Ouvre un onglet et y charge une adresse.",
        read_only: false,
        concurrent: true,
        params: || {
            vec![
                ("url*", text("Adresse à charger.")),
                ("background", flag("Ouvrir l'onglet en arrière-plan, sans l'afficher. Non par défaut.")),
                (
                    "isolatedContext",
                    text(
                        "Si présent, la page s'ouvre en navigation privée, sans les cookies ni les sessions de l'utilisateur (utile pour essayer un site « à neuf »). TitanFox n'a qu'un seul espace privé : toutes ces pages le partagent, quel que soit le nom donné.",
                    ),
                ),
                timeout(),
            ]
        },
        run: navigate::new_page,
    },
    Tool {
        name: "close_page",
        description: "Ferme une page. La dernière page ouverte ne peut pas être fermée.",
        read_only: false,
        concurrent: true,
        params: || vec![("pageId*", json!({ "type": "number", "description": "Page à fermer (voir list_pages)." }))],
        run: navigate::close_page,
    },
    Tool {
        name: "navigate_page",
        description: "Va à une adresse, en arrière ou en avant dans l'historique, ou recharge la page.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                ("type", choice(&["url", "back", "forward", "reload"], "Aller à une adresse, reculer, avancer ou recharger.")),
                ("url", text("Adresse voulue (seulement avec type=url).")),
                ("ignoreCache", flag("Recharger sans se servir du cache.")),
                (
                    "handleBeforeUnload",
                    choice(
                        &["accept", "dismiss"],
                        "Réponse à la question « quitter cette page ? » que la navigation provoquerait. accept par défaut.",
                    ),
                ),
                ("initScript", text("JavaScript à exécuter dans chaque nouveau document avant tout autre script, pour cette navigation seulement.")),
                timeout(),
            ]
        },
        run: navigate::navigate_page,
    },
    Tool {
        name: "wait_for",
        description: "Attend qu'un texte apparaisse dans la page, cadres compris. Le texte caché compte aussi, sauf avec visible=true.",
        read_only: true,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                (
                    "text*",
                    json!({
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "Textes attendus : le premier trouvé suffit, soit comme nom accessible exact, soit dans le texte du document. Majuscules, espaces et sauts de ligne comptent ; préférer un extrait court et distinctif.",
                    }),
                ),
                timeout(),
                ("visible", flag("Attendre que le texte soit visible. Non par défaut.")),
            ]
        },
        run: text::wait_for,
    },
    Tool {
        name: "take_snapshot",
        description: "Instantané de la page en texte, d'après son arbre d'accessibilité : chaque élément a un identifiant (uid) à passer à click, fill, hover… Se servir toujours du dernier instantané, et le préférer à une capture d'écran.",
        read_only: true,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                ("verbose", flag("Donner tout l'arbre d'accessibilité. Non par défaut.")),
                ("filePath", text("Fichier où écrire l'instantané, au lieu de le joindre à la réponse (chemin absolu).")),
            ]
        },
        run: snapshot::take_snapshot,
    },
    Tool {
        name: "get_page_text",
        description: "Texte lisible de la page : l'article ou le contenu principal s'il se distingue, sinon toute la page. Pour lire ; pour agir, prendre un instantané.",
        read_only: true,
        concurrent: false,
        params: || {
            vec![page_id(), ("maxChars", json!({ "type": "integer", "description": "Nombre maximal de caractères rendus. 50000 par défaut." }))]
        },
        run: text::get_page_text,
    },
    Tool {
        name: "take_screenshot",
        description: "Capture d'écran de la page ou d'un élément.",
        read_only: true,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                (
                    "format",
                    json!({ "type": "string", "enum": ["png", "jpeg", "webp"], "default": "png", "description": "Format de l'image. png par défaut." }),
                ),
                (
                    "quality",
                    json!({ "type": "number", "minimum": 0, "maximum": 100, "description": "Qualité des formats JPEG et WebP (0 à 100). Sans effet en PNG." }),
                ),
                ("uid", uid("uid de l'élément à capturer ; sans lui, la page.")),
                ("fullPage", flag("Capturer la page entière et non la partie visible. Incompatible avec uid.")),
                ("omitBackground", flag("Fond transparent au lieu du blanc par défaut (PNG et WebP) ; les fonds définis par la page restent.")),
                ("filePath", text("Fichier où enregistrer l'image, au lieu de la joindre à la réponse (chemin absolu).")),
            ]
        },
        run: screenshot::take_screenshot,
    },
    Tool {
        name: "click",
        description: "Clique sur un élément.",
        read_only: false,
        concurrent: false,
        params: || vec![page_id(), ("uid*", uid(UID)), ("dblClick", flag("Double-cliquer. Non par défaut.")), include_snapshot()],
        run: input::click,
    },
    Tool {
        name: "hover",
        description: "Amène la souris sur un élément.",
        read_only: false,
        concurrent: false,
        params: || vec![page_id(), ("uid*", uid(UID)), include_snapshot()],
        run: input::hover,
    },
    Tool {
        name: "drag",
        description: "Glisse un élément sur un autre.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                ("from_uid*", uid("uid de l'élément à glisser.")),
                ("to_uid*", uid("uid de l'élément où le déposer.")),
                include_snapshot(),
            ]
        },
        run: input::drag,
    },
    Tool {
        name: "fill",
        description: "Remplit un champ, coche une case ou choisit l'option d'une liste.",
        read_only: false,
        concurrent: false,
        params: || vec![page_id(), ("uid*", uid(UID)), ("value*", text(FILL_VALUE)), include_snapshot()],
        run: fill::fill,
    },
    Tool {
        name: "fill_form",
        description: "Remplit plusieurs champs, listes, cases et boutons radio d'un coup. À préférer à plusieurs appels de fill ou de click dans un formulaire : plus rapide et plus sûr.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                (
                    "elements*",
                    json!({
                        "type": "array",
                        "description": "Éléments de l'instantané à remplir.",
                        "items": {
                            "type": "object",
                            "properties": { "uid": uid("uid de l'élément à remplir."), "value": text(FILL_VALUE) },
                            "required": ["uid", "value"],
                        },
                    }),
                ),
                include_snapshot(),
            ]
        },
        run: fill::fill_form,
    },
    Tool {
        name: "type_text",
        description: "Tape du texte au clavier dans le champ qui a déjà le focus.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![page_id(), ("text*", text("Texte à taper.")), ("submitKey", text("Touche à presser ensuite : « Enter », « Tab », « Escape »…"))]
        },
        run: input::type_text,
    },
    Tool {
        name: "press_key",
        description: "Presse une touche ou une combinaison, quand fill ne convient pas : raccourcis, touches de déplacement…",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                (
                    "key*",
                    text(
                        "Touche ou combinaison : « Enter », « Control+A », « Control++ », « Control+Shift+R ». Modificateurs : Control, Shift, Alt, Meta.",
                    ),
                ),
                include_snapshot(),
            ]
        },
        run: input::press_key,
    },
    Tool {
        name: "upload_file",
        description: "Envoie un ou plusieurs fichiers de cet ordinateur par un champ de la page. Demande une clé qui a accès aux fichiers.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                ("uid*", uid("uid du champ de fichier, ou de l'élément qui ouvre le choix d'un fichier.")),
                (
                    "filePaths*",
                    json!({ "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Chemins absolus des fichiers, sur l'ordinateur où tourne TitanFox." }),
                ),
                include_snapshot(),
            ]
        },
        run: fill::upload_file,
    },
    Tool {
        name: "handle_dialog",
        description: "Répond au dialogue ouvert par la page (alert, confirm, prompt, « quitter cette page ? »).",
        read_only: false,
        concurrent: true,
        params: || {
            vec![
                page_id(),
                ("action*", choice(&["accept", "dismiss"], "Accepter ou refuser.")),
                ("promptText", text("Texte à saisir dans le dialogue (prompt).")),
            ]
        },
        run: navigate::handle_dialog,
    },
    Tool {
        name: "evaluate_script",
        description: "Exécute du JavaScript dans la page et rend son résultat en JSON.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                (
                    "function",
                    text(
                        "Source JavaScript, lue selon format. Sans argument : `() => document.title` ou `async () => await fetch(\"exemple.fr\")`. Avec argument : `(el) => el.innerText`. À donner, ou bien sourcePath.",
                    ),
                ),
                ("sourcePath", text("Fichier JavaScript de cet ordinateur à exécuter (chemin absolu), au lieu de function.")),
                (
                    "format",
                    choice(
                        &["function", "script"],
                        "« function » (par défaut) : une déclaration de fonction, qui reçoit args. « script » : du JavaScript ordinaire, sans args. Pas de modules.",
                    ),
                ),
                ("args", json!({ "type": "array", "items": uid(UID), "description": "Éléments (uid de l'instantané) à passer à la fonction." })),
                ("filePath", text("Fichier où enregistrer le résultat (chemin absolu), au lieu de le joindre à la réponse.")),
                (
                    "dialogAction",
                    text(
                        "Réponse aux dialogues ouverts pendant l'exécution : « accept » (par défaut), « dismiss », ou le texte à saisir dans un prompt.",
                    ),
                ),
                ("waitForStableDom", flag("Attendre ensuite que le document se stabilise. false si le script ne fait que lire. Oui par défaut.")),
            ]
        },
        run: script::evaluate_script,
    },
    Tool {
        name: "emulate",
        description: "Émule un appareil, un réseau, un lieu… Chaque appel remplace tous les réglages d'émulation (sauf extraHttpHeaders) : donner tout ce qui est voulu en une fois ; sans rien, l'émulation s'arrête.",
        read_only: false,
        concurrent: false,
        params: emulate::params,
        run: emulate::emulate,
    },
    Tool {
        name: "resize_page",
        description: "Donne à la page la taille voulue en redimensionnant la fenêtre. Une taille minimale peut s'imposer.",
        read_only: false,
        concurrent: false,
        params: || {
            vec![
                page_id(),
                ("width*", json!({ "type": "integer", "exclusiveMinimum": 0, "description": "Largeur de la page, en pixels." })),
                ("height*", json!({ "type": "integer", "exclusiveMinimum": 0, "description": "Hauteur de la page, en pixels." })),
            ]
        },
        run: navigate::resize_page,
    },
    Tool {
        name: "open_devtools",
        description: "Ouvre les outils de développement de la page dans une fenêtre.",
        read_only: false,
        concurrent: false,
        params: || vec![page_id()],
        run: navigate::open_devtools,
    },
];
