//! Session prêtée à yt-dlp, de bout en bout, avec de faux outils : ce que
//! reçoit yt-dlp, et ce qui reste après lui. Aucun accès au réseau.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use titanfox_downloads::{Cookie, Manager, MediaRequest, Session, State, wants_account};

/// Refuse sans session, et note chaque lancement : arguments, droits et
/// contenu du fichier de session.
const YT_DLP: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/lancements"
cookies=""; out=""; info=""
while [ $# -gt 0 ]; do
  case "$1" in
    --cookies) cookies="$2"; shift;;
    -o) out="$2"; shift;;
    --load-info-json) info="$2"; shift;;
  esac
  shift
done
if [ -z "$cookies" ]; then
  echo "ERROR: [youtube] v: Sign in to confirm you're not a bot. Use --cookies" >&2
  exit 1
fi
stat -c %a "$cookies" >> "$here/droits"
grep -q "SAPISID	secret-du-compte" "$cookies" || exit 3
# Comme yt-dlp : réécrit à la fin.
echo "réécrit" > "$cookies"
if [ -f "$here/lent" ]; then sleep 30; fi
if [ -z "$out" ]; then
  echo '{"title":"Clip","uploader":"U","duration":10,"cookies":"SAPISID=secret-du-compte","formats":[{"format_id":"137","width":1920,"height":1080,"fps":30,"vcodec":"avc1","acodec":"mp4a","tbr":100}]}'
else
  [ -n "$info" ] && cp "$info" "$here/analyse"
  echo 'TFT{"title":"Clip","uploader":"U","duration":10}'
  echo video > "$(echo "$out" | sed 's/%(ext)s/mkv/')"
fi
"#;
/// « Convertit » : écrit dans son dernier argument.
const FFMPEG: &str = "#!/bin/sh\nfor last; do :; done\necho converti > \"$last\"\n";

fn cookie(name: &str, value: &str) -> Cookie {
    Cookie { name: name.into(), value: value.into(), domain: ".youtube.com".into(), path: "/".into(), secure: true, http_only: true, expires: None }
}

/// Aucun fichier sous `dir` ne contient la session.
fn no_trace(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            no_trace(&path);
        } else {
            assert!(!String::from_utf8_lossy(&fs::read(&path).unwrap()).contains("secret-du-compte"), "{}", path.display());
        }
    }
}

fn wait(what: &str, until: impl Fn() -> bool) {
    let start = Instant::now();
    while !until() {
        assert!(start.elapsed() < Duration::from_secs(20), "trop long : {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_session_is_lent_then_erased() {
    let dir = std::env::temp_dir().join(format!("tf-session-essai-{}", std::process::id()));
    let (tools, state) = (dir.join("outils"), dir.join("etat"));
    fs::create_dir_all(&tools).unwrap();
    for (name, script) in [("yt-dlp", YT_DLP), ("ffmpeg", FFMPEG), ("deno", FFMPEG)] {
        fs::write(tools.join(name), script).unwrap();
        fs::set_permissions(tools.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    // SAFETY: seul essai de ce programme, avant tout autre fil.
    unsafe { std::env::set_var("TITANFOX_MEDIA_TOOLS", &tools) };
    // Reste d'un arrêt brutal.
    fs::create_dir_all(state.join("sessions")).unwrap();
    fs::write(state.join("sessions/session-1-1.txt"), "secret-du-compte").unwrap();
    let manager = Manager::new(state.clone(), dir.join("recus"));
    no_trace(&state);
    let launches = || fs::read_to_string(tools.join("lancements")).unwrap_or_default().lines().count();
    let left = || fs::read_dir(state.join("sessions")).map(|list| list.count()).unwrap_or(0);

    let url = "https://www.youtube.com/watch?v=v";
    let refused = manager.media_info(url, None).unwrap_err();
    assert!(wants_account(&refused), "{refused}");
    // Redemandé aussitôt : même réponse, sans insister auprès du site.
    assert_eq!(manager.media_info(url, None).unwrap_err(), refused);
    assert_eq!(launches(), 1);

    let session = Session::youtube(&[cookie("LOGIN_INFO", "x"), cookie("SAPISID", "secret-du-compte")]);
    assert!(session.signed_in());
    let info = manager.media_info(url, Some(&session)).unwrap();
    assert_eq!(info["title"], "Clip");
    assert_eq!((launches(), left()), (2, 0));

    // Le téléchargement reprend l'analyse, avec la session et sans trace d'elle.
    let request = |session: bool| {
        serde_json::from_value::<MediaRequest>(json!({ "url": url, "session": session, "output": { "format": "mp4", "height": 1080 } })).unwrap()
    };
    assert!(manager.add_media(request(true), None).unwrap_err().contains("session"));
    let id = manager.add_media(request(true), Some(session.clone())).unwrap();
    let state_of = |id| manager.list().into_iter().find(|d| d.id == id).unwrap().state;
    wait("téléchargement", || matches!(state_of(id), State::Completed | State::Failed(_)));
    assert_eq!(state_of(id), State::Completed);
    assert_eq!((launches(), left()), (3, 0));
    let kept = fs::read_to_string(tools.join("analyse")).unwrap();
    assert!(kept.contains("\"Clip\"") && !kept.contains("secret"), "{kept}");
    let asked = fs::read_to_string(tools.join("lancements")).unwrap();
    assert!(!asked.contains("secret-du-compte"), "jamais en argument : {asked}");
    assert!(fs::read_to_string(tools.join("droits")).unwrap().lines().all(|mode| mode == "600"));

    // Annulé en route : yt-dlp est arrêté et le fichier effacé.
    fs::write(tools.join("lent"), "").unwrap();
    let id = manager.add_media(request(true), Some(session.clone())).unwrap();
    wait("fichier de session", || left() == 1);
    manager.cancel(id, true);
    wait("fichier effacé", || left() == 0);

    // Fermeture pendant un téléchargement : il ne reprend pas sans la session.
    let id = manager.add_media(request(true), Some(session)).unwrap();
    wait("fichier de session", || left() == 1);
    manager.shutdown();
    assert_eq!(left(), 0);
    no_trace(&state);
    drop(manager);
    let manager = Manager::new(state.clone(), dir.join("recus"));
    let state_of = |id| manager.list().into_iter().find(|d| d.id == id).unwrap().state;
    wait("refus", || matches!(state_of(id), State::Failed(_)));
    assert!(matches!(state_of(id), State::Failed(reason) if reason.contains("depuis la page de la vidéo")));
    manager.shutdown();
    let _ = fs::remove_dir_all(dir);
}
