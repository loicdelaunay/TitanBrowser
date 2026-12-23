//! Enregistrement d'une trace de performance, et outils qui l'expliquent.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

use super::analysis::{self, Trace};
use super::tracks::{self, Filter};
use super::{create, events, insights, output_file, read_stream, reload, wait};
use crate::ctx::{Ctx, Output, PageId, flag, lock, number, text};
use crate::tools::{Tool, page_id};

/// Ce que demandent les DevTools pour leur panneau « Performances ».
const CATEGORIES: &[&str] = &[
    "blink.console",
    "blink.user_timing",
    "loading",
    "devtools.timeline",
    "disabled-by-default-devtools.target-rundown",
    "disabled-by-default-devtools.timeline.frame",
    "disabled-by-default-devtools.timeline.stack",
    "disabled-by-default-devtools.timeline",
    "disabled-by-default-devtools.v8-source-rundown-sources",
    "disabled-by-default-devtools.v8-source-rundown",
    "disabled-by-default-layout_shift.debug",
    "disabled-by-default-v8.inspector",
    "disabled-by-default-v8.cpu_profiler",
    "disabled-by-default-v8.cpu_profiler.hires",
    "disabled-by-default-lighthouse",
    "disabled-by-default-devtools.screenshot",
    "v8.execute",
    "v8",
    "cppgc",
    "navigation,rail",
];

/// Observation après le chargement, avec `autoStop`.
const SETTLE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct State {
    running: bool,
    /// Flux de la trace, annoncé à la fin de l'enregistrement.
    stream: Option<String>,
    last: Option<Arc<Trace>>,
}

impl State {
    pub fn complete(&mut self, params: &Value) {
        self.stream = Some(params["stream"].as_str().unwrap_or_default().to_owned());
    }
}

fn file_path() -> (&'static str, Value) {
    let description = "Chemin absolu où enregistrer la trace brute, .json ou .json.gz (compressée) ; elle s'ouvre dans les DevTools. Sans lui, un fichier temporaire.";
    ("filePath", json!({ "type": "string", "description": description }))
}

pub const START: Tool = Tool {
    name: "performance_start_trace",
    description: "Enregistre une trace de performance de la page : problèmes de rapidité, Core Web Vitals (LCP, INP, CLS) et temps de chargement. L'analyse est celle de TitanFox, pas le moteur des DevTools ; la trace brute s'ouvre dans Chrome.",
    read_only: false,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("reload", json!({ "type": "boolean", "default": true, "description": "Recharger la page une fois l'enregistrement commencé. Ouvrir la bonne adresse avec navigate_page AVANT." })),
            ("autoStop", json!({ "type": "boolean", "default": true, "description": "Arrêter l'enregistrement tout seul, cinq secondes après le chargement." })),
            ("ignoreCache", json!({ "type": "boolean", "description": "Recharger sans le cache, pour mesurer une première visite (seulement avec reload)." })),
            file_path(),
        ]
    },
    run: start,
};

pub const STOP: Tool = Tool {
    name: "performance_stop_trace",
    description: "Arrête la trace de performance en cours sur la page et la résume.",
    read_only: false,
    concurrent: false,
    params: || vec![page_id(), file_path()],
    run: stop,
};

pub const ANALYZE_INSIGHT: Tool = Tool {
    name: "performance_analyze_insight",
    description: "Détaille un insight signalé par le résumé de la dernière trace de la page.",
    read_only: true,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("insightSetId*", json!({ "type": "string", "description": "Ensemble d'insights, tel que donné par le résumé (« insight set id »)." })),
            ("insightName*", json!({ "type": "string", "description": "Nom de l'insight, par exemple « DocumentLatency » ou « LCPBreakdown »." })),
        ]
    },
    run: analyze_insight,
};

pub const ANALYZE_TRACK: Tool = Tool {
    name: "performance_analyze_custom_track",
    description: "Détaille une piste ajoutée par la page (console.timeStamp ou performance.measure) dans la dernière trace : plus longues entrées et liste paginée. Seulement pour les pistes de « Pistes de la page (custom tracks) » dans le résumé.",
    read_only: true,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("trackName*", json!({ "type": "string", "minLength": 1, "description": "Nom de la piste, tel que donné par le résumé." })),
            ("trackGroup", json!({ "type": "string", "minLength": 1, "description": "Groupe de la piste, pour départager deux pistes du même nom." })),
            ("min", json!({ "type": "number", "description": "Début, en microsecondes de l'horloge de la trace (voir « Bornes de la trace »)." })),
            ("max", json!({ "type": "number", "description": "Fin, en microsecondes de l'horloge de la trace." })),
            ("pageSize", json!({ "type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Entrées par page." })),
            ("pageIdx", json!({ "type": "integer", "minimum": 0, "default": 0, "description": "Numéro de la page, à partir de 0." })),
        ]
    },
    run: analyze_track,
};

fn start(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?.id;
    let path = args["filePath"].as_str();
    // Un chemin refusé doit se savoir avant de mesurer.
    path.map(|path| ctx.file(path)).transpose()?;
    let state = ctx.sessions.page(page);
    if lock(&state.measure).trace.running {
        return Err("une trace est déjà en cours sur cette page : arrêtez-la avec performance_stop_trace".into());
    }
    ctx.backend.watch(page, &["Tracing.tracingComplete"])?;
    let config = json!({ "excludedCategories": ["*"], "includedCategories": CATEGORIES, "traceBufferSizeInKb": 1_200_000 });
    ctx.cdp(page, "Tracing.start", json!({ "transferMode": "ReturnAsStream", "traceConfig": config }))?;
    {
        let trace = &mut lock(&state.measure).trace;
        trace.running = true;
        trace.stream = None;
    }
    if flag(args, "reload").unwrap_or(true)
        && let Err(error) = reload(ctx, page, flag(args, "ignoreCache").unwrap_or(false))
    {
        // La trace commencée ne doit pas empêcher les suivantes.
        lock(&state.measure).trace.running = false;
        let _ = ctx.cdp(page, "Tracing.end", json!({}));
        return Err(error);
    }
    if !flag(args, "autoStop").unwrap_or(true) {
        return Ok(Output::text("La trace s'enregistre. performance_stop_trace l'arrête et la résume."));
    }
    std::thread::sleep(SETTLE);
    finish(ctx, page, path)
}

fn stop(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?.id;
    if !lock(&ctx.sessions.page(page).measure).trace.running {
        return Err(format!("aucune trace en cours sur la page {page}"));
    }
    let path = args["filePath"].as_str();
    path.map(|path| ctx.file(path)).transpose()?;
    finish(ctx, page, path)
}

fn finish(ctx: &Ctx, page: PageId, path: Option<&str>) -> Result<Output, String> {
    let state = ctx.sessions.page(page);
    lock(&state.measure).trace.running = false;
    ctx.cdp(page, "Tracing.end", json!({}))?;
    let handle = wait(&state, Duration::from_secs(60), |state| state.trace.stream.take()).ok_or("le navigateur n'a pas rendu la trace")?;
    let mut raw = Vec::new();
    read_stream(ctx, page, &handle, &mut raw)?;

    let compressed = path.is_none_or(|path| path.to_lowercase().ends_with(".gz"));
    let path = output_file(ctx, path, "trace", if compressed { ".json.gz" } else { ".json" })?;
    let saved = if compressed {
        let mut out = GzEncoder::new(create(&path)?, Compression::default());
        out.write_all(&raw).and_then(|()| out.finish()).map(drop)
    } else {
        create(&path)?.write_all(&raw)
    };
    saved.map_err(|error| format!("{} : {error}", path.display()))?;

    let trace = Arc::new(analysis::analyze(&events::read(&raw)?));
    let mut output = Output::text(format!("The raw trace data was saved to {}.\nThe performance trace has been stopped.\n", path.display()));
    output.push(insights::summary(&trace));
    lock(&state.measure).trace.last = Some(trace);
    Ok(output)
}

fn last(ctx: &Ctx, args: &Value) -> Result<Arc<Trace>, String> {
    let page = ctx.page(args)?.id;
    let state = ctx.sessions.page(page);
    let last = lock(&state.measure).trace.last.clone();
    last.ok_or_else(|| format!("aucune trace enregistrée pour la page {page} : commencez par performance_start_trace"))
}

fn analyze_insight(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let (set, name) = (text(args, "insightSetId")?, text(args, "insightName")?);
    insights::detail(&*last(ctx, args)?, set, name).map(Output::text)
}

fn analyze_track(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let name = text(args, "trackName")?;
    let trace = last(ctx, args)?;
    let bounds = (args["min"].as_f64().unwrap_or(trace.bounds.0), args["max"].as_f64().unwrap_or(trace.bounds.1));
    if bounds.0 > bounds.1 {
        return Err(format!("bornes invalides ; celles de la trace : {:.0} à {:.0}", trace.bounds.0, trace.bounds.1));
    }
    let count = |name: &str| args.get(name).and_then(number).map(|n| n as usize);
    let filter = Filter {
        name,
        group: args["trackGroup"].as_str(),
        bounds,
        page: count("pageIdx").unwrap_or(0),
        page_size: count("pageSize").unwrap_or(50).clamp(1, 500),
    };
    tracks::detail(&trace.tracks, &filter).map(Output::text)
}
