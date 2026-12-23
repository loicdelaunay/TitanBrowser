//! Lecture d'une trace : seuls les événements utiles à l'analyse sont gardés.

use serde::de::{Deserializer, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

/// Événement de trace. Les temps sont en microsecondes, sur l'horloge de la trace.
#[derive(Deserialize, Default)]
pub struct Event {
    pub name: String,
    #[serde(default)]
    pub cat: String,
    #[serde(default)]
    pub ph: String,
    #[serde(default)]
    pub ts: f64,
    #[serde(default)]
    pub dur: f64,
    #[serde(default)]
    pub pid: i64,
    #[serde(default)]
    pub tid: i64,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub id2: Value,
}

impl Event {
    pub fn data(&self) -> &Value {
        &self.args["data"]
    }

    pub fn end(&self) -> f64 {
        self.ts + self.dur
    }

    /// Cadre concerné, écrit selon les événements à trois endroits différents.
    pub fn frame(&self) -> &str {
        let data = self.data();
        [&self.args["frame"], &data["frame"], &data["frameId"]].iter().find_map(|value| value.as_str()).unwrap_or_default()
    }
}

const KEPT: &[&str] = &[
    "TracingStartedInBrowser",
    "FrameCommittedInBrowser",
    "thread_name",
    "navigationStart",
    "firstContentfulPaint",
    "largestContentfulPaint::Candidate",
    "LargestImagePaint::Candidate",
    "LayoutShift",
    "LayoutImageUnsized",
    "PaintImage",
    "EventTiming",
    "RunTask",
    "EvaluateScript",
    "FunctionCall",
    "v8.evaluateModule",
    "Layout",
    "UpdateLayoutTree",
    "ResourceWillSendRequest",
    "ResourceSendRequest",
    "ResourceReceiveResponse",
    "ResourceChangePriority",
    "ResourceReceivedData",
    "ResourceFinish",
    "TimeStamp",
];

#[derive(Deserialize)]
struct File {
    #[serde(rename = "traceEvents", deserialize_with = "useful")]
    events: Events,
}

#[derive(Default)]
pub struct Events {
    pub list: Vec<Event>,
    /// Début du premier événement et fin du dernier.
    pub bounds: (f64, f64),
}

/// Lit la trace d'un bout à l'autre sans garder les gros événements (profils
/// du processeur, captures d'écran…).
fn useful<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Events, D::Error> {
    struct Keep;
    impl<'de> Visitor<'de> for Keep {
        type Value = Events;
        fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
            out.write_str("une liste d'événements")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Events, A::Error> {
            let mut events = Events { list: Vec::new(), bounds: (f64::MAX, 0.) };
            while let Some(event) = seq.next_element::<Event>()? {
                // Les métadonnées (« M ») n'ont pas de date.
                if event.ts > 0. && matches!(event.ph.as_str(), "X" | "I" | "R" | "B" | "E") {
                    events.bounds = (events.bounds.0.min(event.ts), events.bounds.1.max(event.end()));
                }
                // Les mesures de la page (`performance.measure`) portent le nom
                // qu'elle leur donne.
                let measure = event.cat == "blink.user_timing" && matches!(event.ph.as_str(), "b" | "e");
                if measure || KEPT.contains(&event.name.as_str()) {
                    events.list.push(event);
                }
            }
            Ok(events)
        }
    }
    deserializer.deserialize_seq(Keep)
}

pub fn read(json: &[u8]) -> Result<Events, String> {
    let file: File = serde_json::from_slice(json).map_err(|error| format!("trace illisible : {error}"))?;
    let mut events = file.events;
    if events.list.is_empty() {
        return Err("la trace ne contient aucun événement".into());
    }
    // `TracingStartedInBrowser` marque le vrai début : ce qui précède est du
    // bruit des autres processus.
    if let Some(start) = events.list.iter().find(|event| event.name == "TracingStartedInBrowser") {
        events.bounds.0 = start.ts;
    }
    events.list.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    Ok(events)
}
