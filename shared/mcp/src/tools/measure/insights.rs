//! Mise en mots de l'analyse d'une trace : résumé et « insights », sous les
//! noms que leur donnent les DevTools.

use super::analysis::{Request, Set, Trace};
use super::tracks;

/// Durée lisible, à partir de microsecondes.
pub fn ms(time: f64) -> String {
    let ms = time / 1000.;
    if ms.abs() < 10. { format!("{ms:.1} ms") } else { format!("{ms:.0} ms") }
}

fn size(bytes: u64) -> String {
    if bytes < 1000 { format!("{bytes} o") } else { format!("{:.1} Ko", bytes as f64 / 1000.) }
}

struct Insight {
    name: &'static str,
    description: &'static str,
    /// A-t-il quelque chose d'utile à dire de cette page ?
    relevant: fn(&Set) -> bool,
    detail: fn(&Set) -> String,
    link: &'static str,
}

const INSIGHTS: &[Insight] = &[
    Insight {
        name: "LCPBreakdown",
        description: "Étapes du LCP (plus grand élément affiché). L'essentiel du temps devrait aller au téléchargement, pas aux attentes.",
        relevant: |set| set.lcp.is_some(),
        detail: lcp_breakdown,
        link: "https://web.dev/articles/optimize-lcp",
    },
    Insight {
        name: "LCPDiscovery",
        description: "L'image du LCP doit être visible dès le HTML, prioritaire et sans chargement différé.",
        relevant: |set| set.lcp_request().is_some_and(|image| discovery(set, image).iter().any(|(_, passed)| !passed)),
        detail: lcp_discovery,
        link: "https://developer.chrome.com/docs/performance/insights/lcp-discovery",
    },
    Insight {
        name: "CLSCulprits",
        description: "Décalages de mise en page et leurs causes probables.",
        relevant: |set| !set.shifts.is_empty(),
        detail: cls_culprits,
        link: "https://web.dev/articles/optimize-cls",
    },
    Insight {
        name: "INPBreakdown",
        description: "Étapes de l'interaction la plus lente.",
        relevant: |set| set.inp().is_some(),
        detail: inp_breakdown,
        link: "https://web.dev/articles/optimize-inp",
    },
    Insight {
        name: "DocumentLatency",
        description: "La page elle-même doit arriver vite : sans redirection, réponse rapide, compressée.",
        relevant: |set| set.document().is_some_and(|document| latency(document).iter().any(|(_, passed)| !passed)),
        detail: document_latency,
        link: "https://web.dev/articles/optimize-ttfb",
    },
    Insight {
        name: "RenderBlocking",
        description: "Requêtes qui retardent le premier affichage : à différer ou à intégrer au HTML.",
        relevant: |set| blocking(set).next().is_some(),
        detail: render_blocking,
        link: "https://developer.chrome.com/docs/performance/insights/render-blocking",
    },
    Insight {
        name: "NetworkDependencyTree",
        description: "Chaînes de requêtes critiques qui s'attendent les unes les autres.",
        relevant: |set| chains(set).iter().any(|chain| chain.depth > 0),
        detail: network_tree,
        link: "https://developer.chrome.com/docs/performance/insights/network-dependency-tree",
    },
    Insight {
        name: "ThirdParties",
        description: "Poids et temps de calcul des autres sites chargés par la page.",
        relevant: |set| !third_parties(set).is_empty(),
        detail: third_parties_detail,
        link: "https://developer.chrome.com/docs/performance/insights/third-parties",
    },
    Insight {
        name: "Cache",
        description: "Ressources gardées trop peu de temps en cache pour servir à la visite suivante.",
        relevant: |set| uncached(set).next().is_some(),
        detail: cache,
        link: "https://developer.chrome.com/docs/performance/insights/cache",
    },
    Insight {
        name: "LongTasks",
        description: "Tâches de plus de 50 ms qui bloquent la page, et ce qui les occupe (propre à TitanFox).",
        relevant: |set| !set.tasks.is_empty(),
        detail: long_tasks,
        link: "https://web.dev/articles/optimize-long-tasks",
    },
];

/// Résumé d'une trace : métriques et insights à regarder.
pub fn summary(trace: &Trace) -> String {
    let mut text = format!(
        "## Résumé de la trace\nURL : {}\nBornes de la trace : {{min: {:.0}µs, max: {:.0}µs}}\n\n# Ensembles d'insights (available insight sets)\n\
         Chacun couvre une partie de la trace, entre deux navigations. Détail : performance_analyze_insight.\n",
        trace.url, trace.bounds.0, trace.bounds.1
    );
    for set in &trace.sets {
        text += &format!("\n## insight set id: {}\nURL : {}\nBornes : {{min: {:.0}µs, max: {:.0}µs}}\nMesures (sur cet ordinateur) :\n", set.id, set.url, set.bounds.0, set.bounds.1);
        let since = |time: f64| ms(time - set.bounds.0);
        if let Some(ttfb) = set.ttfb() {
            text += &format!("  - TTFB : {}\n", ms(ttfb));
        }
        if let Some(fcp) = set.fcp {
            text += &format!("  - FCP : {}\n", since(fcp));
        }
        if let Some(lcp) = &set.lcp {
            text += &format!("  - LCP : {}, nodeId : {} ({})\n", since(lcp.ts), lcp.node, lcp.name);
            for (name, duration) in lcp_parts(set) {
                text += &format!("    - {name} : {}\n", ms(duration));
            }
        }
        if let Some(inp) = set.inp() {
            text += &format!("  - INP : {} ({})\n", ms(inp.duration), inp.kind);
        }
        text += &format!("  - CLS : {:.2}\n", set.cls());
        if !set.tasks.is_empty() {
            let longest = set.tasks.iter().map(|task| task.duration).fold(0., f64::max);
            text += &format!("  - Tâches longues : {}, la pire de {} ; temps de blocage {}\n", set.tasks.len(), ms(longest), ms(set.blocking_time()));
        }
        let transferred: u64 = set.requests.iter().map(|request| request.transferred).sum();
        text += &format!("  - Réseau : {} requêtes, {}\n", set.requests.len(), size(transferred));
        text += "Insights disponibles :\n";
        for insight in INSIGHTS.iter().filter(|insight| (insight.relevant)(set)) {
            text += &format!("  - insight name: {}\n    {}\n", insight.name, insight.description);
        }
    }
    if !trace.tracks.is_empty() {
        text += "\n# Pistes de la page (custom tracks)\nDétail : performance_analyze_custom_track.\n";
        text += &tracks::summary(&trace.tracks);
    }
    text
}

pub fn detail(trace: &Trace, set_id: &str, name: &str) -> Result<String, String> {
    let set = trace.sets.iter().find(|set| set.id == set_id).ok_or_else(|| {
        let known: Vec<&str> = trace.sets.iter().map(|set| set.id.as_str()).collect();
        format!("ensemble d'insights inconnu ; ceux de la trace : {}", known.join(", "))
    })?;
    let insight = INSIGHTS.iter().find(|insight| insight.name == name).ok_or_else(|| {
        let known: Vec<&str> = INSIGHTS.iter().map(|insight| insight.name).collect();
        format!("insight « {name} » inconnu ; ceux de TitanFox : {}", known.join(", "))
    })?;
    Ok(format!("## {}\n{}\n\n{}\n\nEn savoir plus : {}", insight.name, insight.description, (insight.detail)(set).trim_end(), insight.link))
}

/// Étapes du LCP : deux pour du texte, quatre pour une image téléchargée.
fn lcp_parts(set: &Set) -> Vec<(&'static str, f64)> {
    let (Some(lcp), Some(ttfb)) = (&set.lcp, set.ttfb()) else { return Vec::new() };
    let first_byte = set.bounds.0 + ttfb;
    match set.lcp_request() {
        // Une image préchargée peut partir avant la réponse, ou finir après
        // un premier affichage partiel : jamais de durée négative.
        Some(image) => {
            let start = image.queued.max(first_byte);
            let end = image.finished.clamp(start, lcp.ts.max(start));
            vec![
                ("Premier octet (TTFB)", ttfb),
                ("Attente avant le chargement", start - first_byte),
                ("Chargement", end - start),
                ("Attente avant l'affichage", (lcp.ts - end).max(0.)),
            ]
        },
        None => vec![("Premier octet (TTFB)", ttfb), ("Attente avant l'affichage", (lcp.ts - first_byte).max(0.))],
    }
}

fn lcp_line(set: &Set) -> String {
    let Some(lcp) = &set.lcp else { return "Aucun LCP dans cette partie de la trace.\n".into() };
    let source = match &lcp.image {
        Some(url) if url.starts_with("data:") => "est une image incluse dans la page".into(),
        Some(url) => format!("est une image : {url}"),
        None => "est du texte, sans téléchargement".into(),
    };
    format!("LCP : {}. L'élément ({}, nodeId : {}) {source}.\n", ms(lcp.ts - set.bounds.0), lcp.name, lcp.node)
}

fn lcp_breakdown(set: &Set) -> String {
    let mut text = lcp_line(set);
    let parts = lcp_parts(set);
    let total: f64 = parts.iter().map(|part| part.1).sum();
    for (name, duration) in parts {
        text += &format!("- {name} : {} ({:.1} % du LCP)\n", ms(duration), duration * 100. / total.max(1.));
    }
    if let Some(image) = set.lcp_request() {
        text += &format!("\n{}", describe(set, image));
    }
    text
}

fn checks(list: &[(String, bool)]) -> String {
    list.iter().map(|(name, passed)| format!("- {name} : {}\n", if *passed { "OUI" } else { "NON" })).collect()
}

fn discovery(set: &Set, image: &Request) -> [(String, bool); 3] {
    let lazy = set.lcp.as_ref().is_some_and(|lcp| lcp.lazy);
    [
        ("fetchpriority=high est posé".into(), image.fetch_priority == "high"),
        ("sans loading=lazy".into(), !lazy),
        ("visible dès le HTML de la page".into(), image.preload || image.initiator == set.url),
    ]
}

fn lcp_discovery(set: &Set) -> String {
    let text = lcp_line(set);
    match set.lcp_request() {
        Some(image) => format!("{text}{}\n{}", checks(&discovery(set, image)), describe(set, image)),
        None => text + "Rien à vérifier : aucune image téléchargée.",
    }
}

fn cls_culprits(set: &Set) -> String {
    let Some(worst) = set.shifts.first() else { return "Aucun décalage de mise en page.".into() };
    let since = |time: f64| ms(time - set.bounds.0);
    let mut text = format!("Seuils du CLS : bon jusqu'à 0,1 ; mauvais au-delà de 0,25.\nPire groupe de décalages : {:.4}, commencé à {}.\n", worst.score, since(worst.shifts[0].ts));
    for (n, shift) in worst.shifts.iter().enumerate() {
        text += &format!("### Décalage {}\n- Moment : {}\n- Score : {:.4}\n- Éléments déplacés : {}\n", n + 1, since(shift.ts), shift.score, shift.nodes.join(", "));
        if shift.causes.is_empty() {
            text += "- Cause probable : non trouvée (souvent du contenu ajouté au-dessus par un script)\n";
        }
        for cause in &shift.causes {
            text += &format!("- Cause probable : {cause}\n");
        }
    }
    text
}

fn inp_breakdown(set: &Set) -> String {
    let Some(worst) = set.inp() else { return "Aucune interaction dans cette partie de la trace.".into() };
    let mut text = format!(
        "Seuils de l'INP : bon jusqu'à 200 ms ; mauvais au-delà de 500 ms.\nInteraction la plus lente : « {} », {}, à {}.\n\
         1. Attente avant le traitement : {}\n2. Traitement par la page : {}\n3. Attente de l'affichage : {}\n",
        worst.kind,
        ms(worst.duration),
        ms(worst.ts - set.bounds.0),
        ms(worst.input_delay),
        ms(worst.processing),
        ms(worst.presentation)
    );
    if set.interactions.len() > 1 {
        text += "Les plus lentes :\n";
        for other in set.interactions.iter().take(5) {
            text += &format!("- {} : {}\n", other.kind, ms(other.duration));
        }
    }
    text
}

fn latency(document: &Request) -> [(String, bool); 3] {
    let compressed = document.header("content-encoding").is_some_and(|coding| coding != "identity");
    let server = document.server_time();
    [
        ("sans redirection".into(), document.redirects.is_empty()),
        (format!("réponse du serveur en moins de 600 ms ({})", ms(server)), server <= 600_000.),
        // Inutile de compresser un tout petit document.
        (format!("compressé ({})", size(document.decoded)), compressed || document.decoded < 1_400),
    ]
}

fn document_latency(set: &Set) -> String {
    match set.document() {
        Some(document) => format!("{}\n{}", checks(&latency(document)), describe(set, document)),
        None => "Aucune requête de document dans cette partie de la trace.".into(),
    }
}

fn blocking(set: &Set) -> impl Iterator<Item = &Request> {
    let painted = set.fcp.unwrap_or(set.bounds.1);
    set.requests.iter().filter(move |request| request.blocking && request.finished < painted)
}

fn render_blocking(set: &Set) -> String {
    let mut requests: Vec<&Request> = blocking(set).collect();
    if requests.is_empty() {
        return "Aucune requête bloquante.".into();
    }
    requests.sort_by(|a, b| (b.processed - b.queued).total_cmp(&(a.processed - a.queued)));
    let last = requests.iter().map(|request| request.processed).fold(0., f64::max);
    let mut text = format!("Dernière requête bloquante traitée à {}", ms(last - set.bounds.0));
    if let Some(fcp) = set.fcp {
        text += &format!(" ; premier affichage (FCP) à {}", ms(fcp - set.bounds.0));
    }
    text + ".\n\n" + &requests.iter().map(|request| describe(set, request)).collect::<Vec<_>>().join("\n")
}

/// Requête critique et sa place dans l'arbre.
struct Link<'a> {
    request: &'a Request,
    depth: usize,
}

/// Arbre des requêtes qui comptent pour le premier affichage, à plat : chaque
/// requête suit celle qui l'a demandée.
fn chains(set: &Set) -> Vec<Link<'_>> {
    fn follow<'a>(set: &'a Set, parent: &'a Request, depth: usize, found: &mut Vec<Link<'a>>) {
        found.push(Link { request: parent, depth });
        for child in &set.requests {
            let critical = matches!(child.priority.as_str(), "VeryHigh" | "High" | "Medium") && !matches!(child.kind.as_str(), "Document" | "Image" | "XHR" | "Fetch" | "Beacon");
            let known = found.iter().any(|link| std::ptr::eq(link.request, child));
            if critical && !known && child.initiator == parent.url && depth < 12 {
                follow(set, child, depth + 1, found);
            }
        }
    }
    let mut found = Vec::new();
    if let Some(document) = set.document() {
        follow(set, document, 0, &mut found);
    }
    found
}

fn network_tree(set: &Set) -> String {
    let tree = chains(set);
    let longest = tree.iter().map(|link| link.request.processed - set.bounds.0).fold(0., f64::max);
    if tree.len() < 2 {
        return "Aucune requête critique en dehors du document.".into();
    }
    let mut text = format!("Plus longue chaîne critique : {}. Fin de chaque requête, depuis la navigation :\n", ms(longest));
    for link in &tree {
        let end = link.request.processed - set.bounds.0;
        let mark = if end == longest { " (fin de la plus longue chaîne)" } else { "" };
        text += &format!("{}- {} : {}{mark}\n", "  ".repeat(link.depth), link.request.url, ms(end));
    }
    let mut origins: Vec<(String, f64)> = Vec::new();
    for request in tree.iter().map(|link| link.request).filter(|request| request.connect > 0. && host(&request.url) != host(&set.url)) {
        let origin: String = request.url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
        if !origins.iter().any(|(other, _)| *other == origin) {
            origins.push((origin, request.connect));
        }
    }
    if !origins.is_empty() {
        text += "Connexions à préparer avec <link rel=\"preconnect\"> (quatre au plus) :\n";
        text.extend(origins.iter().take(4).map(|(origin, time)| format!("- {origin} : {}\n", ms(*time))));
    }
    text
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) }
}

/// Site d'une adresse : `a.exemple.fr` et `b.exemple.fr` vont ensemble.
/// Approché (sans la liste des suffixes publics) : deux derniers noms, ou
/// trois pour les suffixes comme `co.uk`.
fn site(url: &str) -> &str {
    let host = host(url);
    if host.starts_with('[') || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return host;
    }
    let names: Vec<&str> = host.split('.').collect();
    let double = names.last().is_some_and(|last| last.len() == 2) && names.len() > 2 && matches!(names[names.len() - 2], "co" | "com" | "org" | "net" | "ac" | "gov" | "gouv" | "edu");
    let kept: usize = names.iter().rev().take(if double { 3 } else { 2 }).map(|name| name.len() + 1).sum();
    &host[(host.len() + 1).saturating_sub(kept)..]
}

/// Sites tiers : nom, octets reçus, durée des scripts ; le plus lourd d'abord.
fn third_parties(set: &Set) -> Vec<(&str, u64, f64)> {
    let mut found: Vec<(&str, u64, f64)> = Vec::new();
    let own = site(&set.url);
    let requests = set.requests.iter().map(|request| (site(&request.url), request.transferred, 0.));
    let scripts = set.scripts.iter().map(|(url, time)| (site(url), 0, *time));
    for (site, bytes, time) in requests.chain(scripts).filter(|(site, ..)| !site.is_empty() && *site != own) {
        match found.iter_mut().find(|(other, ..)| *other == site) {
            Some((_, total, spent)) => {
                *total += bytes;
                *spent += time;
            },
            None => found.push((site, bytes, time)),
        }
    }
    found.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.1.cmp(&a.1)));
    found
}

fn third_parties_detail(set: &Set) -> String {
    let parties = third_parties(set);
    if parties.is_empty() {
        return "Aucun autre site n'est chargé par la page.".into();
    }
    parties.iter().take(20).map(|(site, bytes, time)| format!("- {site} : {} reçus, {} de scripts\n", size(*bytes), ms(*time))).collect()
}

/// Durée de vie en cache annoncée, en secondes.
fn lifetime(request: &Request) -> u64 {
    let control = request.header("cache-control").unwrap_or_default().to_ascii_lowercase();
    if control.contains("no-store") || control.contains("no-cache") {
        return 0;
    }
    control.split(',').find_map(|part| part.trim().strip_prefix("max-age=")?.parse().ok()).unwrap_or(0)
}

fn uncached(set: &Set) -> impl Iterator<Item = &Request> {
    const MONTH: u64 = 30 * 24 * 3600;
    set.requests.iter().filter(|request| {
        matches!(request.kind.as_str(), "Image" | "Script" | "Stylesheet" | "Font" | "Media") && request.status == 200 && request.url.starts_with("http") && lifetime(request) < MONTH
    })
}

fn cache(set: &Set) -> String {
    let mut requests: Vec<&Request> = uncached(set).collect();
    if requests.is_empty() {
        return "Toutes les ressources fixes restent au moins un mois en cache.".into();
    }
    requests.sort_by_key(|request| std::cmp::Reverse(request.transferred));
    requests
        .iter()
        .take(30)
        .map(|request| {
            let kept = match lifetime(request) {
                0 => "sans durée de vie".into(),
                seconds if seconds < 7200 => format!("{} min", seconds / 60),
                seconds => format!("{} h", seconds / 3600),
            };
            format!("- {} : {kept}, {}\n", request.url, size(request.transferred))
        })
        .collect()
}

fn long_tasks(set: &Set) -> String {
    let mut tasks: Vec<_> = set.tasks.iter().collect();
    if tasks.is_empty() {
        return "Aucune tâche de plus de 50 ms.".into();
    }
    tasks.sort_by(|a, b| b.duration.total_cmp(&a.duration));
    let mut text = format!("Tâches de plus de 50 ms : {} ; temps de blocage après le premier affichage : {}.\n", tasks.len(), ms(set.blocking_time()));
    for task in tasks.iter().take(10) {
        text += &format!("- À {} : {}\n", ms(task.ts - set.bounds.0), ms(task.duration));
        for (label, duration) in task.work.iter().take(5) {
            text += &format!("  - {label} : {}\n", ms(*duration));
        }
    }
    text
}

fn describe(set: &Set, request: &Request) -> String {
    let since = |time: f64| ms(time - set.bounds.0);
    let mut text = format!(
        "Requête : {}\n- En file à {}, envoyée à {}, premier octet à {}, reçue à {}, traitée à {}\n- État {}, {}, {}, priorité {}, {} reçus ({} décompressés)\n",
        request.url,
        since(request.queued),
        since(request.sent),
        since(request.first_byte),
        since(request.finished),
        since(request.processed),
        request.status,
        request.mime,
        request.protocol,
        request.priority,
        size(request.transferred),
        size(request.decoded),
    );
    let notes = [(request.blocking, "bloque l'affichage"), (request.cached, "vient du cache"), (request.failed, "a échoué")];
    let notes: Vec<&str> = notes.into_iter().filter(|(is, _)| *is).map(|(_, note)| note).collect();
    if !notes.is_empty() {
        text += &format!("- Remarques : {}\n", notes.join(", "));
    }
    if !request.initiator.is_empty() {
        text += &format!("- Demandée par : {}\n", request.initiator);
    }
    if !request.redirects.is_empty() {
        text += &format!("- Redirections ({}) : {}\n", ms(request.redirect_time), request.redirects.join(" → "));
    }
    let headers: Vec<String> = ["cache-control", "content-encoding", "content-length", "server"].iter().filter_map(|name| Some(format!("{name}: {}", request.header(name)?))).collect();
    if !headers.is_empty() {
        text += &format!("- En-têtes : {}\n", headers.join(" | "));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_are_grouped() {
        assert_eq!(site("https://www.exemple.fr/a?b"), "exemple.fr");
        assert_eq!(site("https://cdn.static.exemple.co.uk:8443/"), "exemple.co.uk");
        assert_eq!(site("http://127.0.0.1:8000/"), "127.0.0.1");
        assert_eq!(site("http://localhost:8000/"), "localhost");
        assert_eq!(site("http://[::1]:80/"), "[::1]");
        assert_eq!(site("data:text/css,a"), "");
    }
}
