//! Relais local : un petit proxy HTTP, joignable de cet ordinateur seulement,
//! par lequel passent les moteurs web quand l'utilisateur choisit un DNS
//! chiffré ou son propre proxy.
//!
//! Ni WebView2 ni WebKit ne laissent une application choisir leur DNS. Le
//! relais reçoit donc le nom du site (`CONNECT exemple.fr:443`), le résout
//! par DNS sur HTTPS et ouvre la connexion ; le contenu reste chiffré de bout
//! en bout entre la page et le site, le relais ne fait que passer des octets.
//!
//! Les noms du réseau local restent au DNS du système et vont toujours en
//! direct.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

mod dns;
mod doh;

/// En-têtes d'une demande : au-delà, elle est refusée.
const MAX_HEAD: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Délai avant d'essayer l'adresse suivante d'un site sans abandonner la
/// première (RFC 8305).
const NEXT_ADDRESS: Duration = Duration::from_millis(250);
const CACHE_SIZE: usize = 2000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsMode {
    /// DNS du système.
    #[default]
    Off,
    /// Chiffré ; en cas de panne ou de nom inconnu, celui du système.
    Auto,
    /// Chiffré, ou rien.
    Strict,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamKind {
    #[default]
    Http,
    Socks5,
}

/// Proxy de l'utilisateur. C'est lui qui résout les noms.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Upstream {
    pub kind: UpstreamKind,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Config {
    pub dns: DnsMode,
    /// Adresse du service de DNS sur HTTPS.
    pub doh_url: String,
    pub upstream: Option<Upstream>,
    /// Sites joints sans le proxy : « exemple.fr » vaut aussi pour ses
    /// sous-domaines.
    pub bypass: Vec<String>,
}

type Lookup = dyn Fn(&str, &str) -> io::Result<dns::Answer> + Send + Sync;

struct Shared {
    config: RwLock<Config>,
    cache: Mutex<HashMap<String, (Vec<IpAddr>, Instant)>>,
    lookup: Box<Lookup>,
    /// Identifiants acceptés par le proxy de l'utilisateur, donnés par le
    /// moteur : les autres demandes de TitanFox en profitent.
    authorization: Mutex<Option<String>>,
}

/// Relais en marche ; il s'arrête avec le programme.
pub struct Relay {
    port: u16,
    shared: Arc<Shared>,
    _runtime: tokio::runtime::Runtime,
}

impl Relay {
    pub fn start(config: Config) -> io::Result<Self> {
        Self::with_lookup(config, Box::new(doh::lookup()))
    }

    fn with_lookup(config: Config, lookup: Box<Lookup>) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("titanfox-relais").enable_all().build()?;
        let listener = runtime.block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            config: RwLock::new(config),
            cache: Mutex::default(),
            lookup,
            authorization: Mutex::default(),
        });
        let served = shared.clone();
        runtime.spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((client, _)) => {
                        let shared = served.clone();
                        tokio::spawn(async move {
                            if let Err(error) = serve(client, &shared).await {
                                log::debug!("relais : {error}");
                            }
                        });
                    },
                    // Trop de fichiers ouverts : laisser souffler.
                    Err(error) => {
                        log::warn!("relais : {error}");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    },
                }
            }
        });
        Ok(Self { port, shared, _runtime: runtime })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Nouveaux réglages, pour les prochaines connexions.
    pub fn configure(&self, config: Config) {
        let mut current = self.shared.config.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current != config {
            *current = config;
            self.shared.cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
            *self.shared.authorization.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
    }
}

/// Essaie un service de DNS chiffré : temps de réponse, ou ce qui ne va pas.
pub fn check_dns(url: &str) -> Result<Duration, String> {
    let start = Instant::now();
    match doh::lookup()(url, "example.com") {
        Ok(answer) if !answer.addresses.is_empty() => Ok(start.elapsed()),
        Ok(_) => Err("réponse sans adresse".into()),
        Err(error) => Err(error.to_string()),
    }
}

/// Appareil ou réseau local : jamais un DNS public, jamais le proxy.
pub fn is_local(host: &str) -> bool {
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64),
            IpAddr::V6(ip) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
        };
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !host.contains('.') || [".localhost", ".local", ".lan", ".home", ".internal", ".home.arpa"].iter().any(|end| host.ends_with(end))
}

fn bypasses(list: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.iter().any(|entry| {
        let entry = entry.trim().trim_start_matches("*.").trim_start_matches('.').to_ascii_lowercase();
        !entry.is_empty() && (host == entry || host.strip_suffix(&entry).is_some_and(|start| start.ends_with('.')))
    })
}

struct Head {
    method: String,
    target: String,
    /// Lignes d'en-tête, sans la première.
    lines: Vec<String>,
    /// Ce qui suivait déjà les en-têtes.
    rest: Vec<u8>,
}

async fn read_head(stream: &mut TcpStream) -> io::Result<Head> {
    let mut data = Vec::with_capacity(2048);
    let end = loop {
        if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        if data.len() > MAX_HEAD {
            return Err(io::Error::other("en-têtes trop longs"));
        }
        if stream.read_buf(&mut data).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    };
    let rest = data.split_off(end + 4);
    let text = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut lines = text.split("\r\n").map(str::to_owned);
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split(' ');
    let (method, target) = (parts.next().unwrap_or_default().to_owned(), parts.next().unwrap_or_default().to_owned());
    Ok(Head { method, target, lines: lines.collect(), rest })
}

fn header<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    lines.iter().find_map(|line| line.split_once(':').filter(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim()))
}

/// « hôte:port », crochets d'IPv6 compris.
fn split_target(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    (!host.is_empty()).then_some((host.to_owned(), port.parse().ok()?))
}

/// Pourquoi une connexion n'a pas pu s'ouvrir.
enum Refusal {
    /// Le proxy de l'utilisateur veut un mot de passe : sa réponse, telle quelle.
    Authenticate(Vec<u8>),
    Failed(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

async fn serve(mut client: TcpStream, shared: &Shared) -> io::Result<()> {
    client.set_nodelay(true)?;
    let head = timeout(CONNECT_TIMEOUT, read_head(&mut client)).await??;
    let tunnel = head.method == "CONNECT";
    // Une page qui viserait ce port n'obtient rien : seule une demande de
    // proxy donne une adresse complète.
    let target = if tunnel {
        split_target(&head.target).map(|(host, port)| (host, port, String::new()))
    } else {
        url::Url::parse(&head.target).ok().filter(|url| url.scheme() == "http").and_then(|url| {
            let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
            Some((url.host_str()?.trim_matches(['[', ']']).to_owned(), url.port_or_known_default()?, path.to_owned()))
        })
    };
    let Some((host, port, path)) = target else {
        return client.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    };
    let authorization = header(&head.lines, "Proxy-Authorization").map(str::to_owned);
    let mut server = match open(shared, &host, port, authorization).await {
        Ok(server) => server,
        Err(Refusal::Authenticate(reply)) => return client.write_all(&reply).await,
        Err(Refusal::Failed(error)) => {
            log::debug!("relais : {host}:{port} : {error}");
            return client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        },
    };
    if tunnel {
        client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
    } else {
        // Une demande par connexion : la suivante peut viser un autre site.
        let mut request = format!("{} {path} HTTP/1.1\r\n", head.method);
        for line in &head.lines {
            let name = line.split(':').next().unwrap_or_default();
            if !["proxy-connection", "proxy-authorization", "connection", "keep-alive"].contains(&name.to_ascii_lowercase().as_str()) {
                request += line;
                request += "\r\n";
            }
        }
        request += "Connection: close\r\n\r\n";
        server.write_all(request.as_bytes()).await?;
    }
    server.write_all(&head.rest).await?;
    tokio::io::copy_bidirectional(&mut client, &mut server).await?;
    Ok(())
}

/// Ouvre la connexion vers le site, par le proxy de l'utilisateur s'il y en a un.
async fn open(shared: &Shared, host: &str, port: u16, authorization: Option<String>) -> Result<TcpStream, Refusal> {
    let config = shared.config.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let work = async {
        let Some(upstream) = config.upstream.as_ref().filter(|_| !is_local(host) && !bypasses(&config.bypass, host)) else {
            let addresses = resolve(shared, &config, host).await?;
            return Ok(connect(&addresses, port).await?);
        };
        // L'adresse du proxy lui-même vient du système : le DNS chiffré peut
        // justement passer par lui.
        let addresses = system_dns(&upstream.host).await?;
        let mut server = connect(&addresses, upstream.port).await?;
        match upstream.kind {
            UpstreamKind::Socks5 => socks5(&mut server, host, port).await?,
            UpstreamKind::Http => http_connect(shared, &mut server, host, port, authorization).await?,
        }
        Ok(server)
    };
    timeout(CONNECT_TIMEOUT, work).await.unwrap_or_else(|_| Err(Refusal::Failed(io::ErrorKind::TimedOut.into())))
}

async fn http_connect(shared: &Shared, server: &mut TcpStream, host: &str, port: u16, authorization: Option<String>) -> Result<(), Refusal> {
    let name = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
    let known = || shared.authorization.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let authorization = authorization.or_else(|| known().clone());
    let mut request = format!("CONNECT {name}:{port} HTTP/1.1\r\nHost: {name}:{port}\r\n");
    if let Some(value) = &authorization {
        request += &format!("Proxy-Authorization: {value}\r\n");
    }
    request += "\r\n";
    server.write_all(request.as_bytes()).await?;
    // Octet par octet : rien de ce qui suit la réponse ne doit être perdu.
    let mut reply = Vec::new();
    while !reply.ends_with(b"\r\n\r\n") {
        if reply.len() > MAX_HEAD {
            return Err(io::Error::other("réponse du proxy trop longue").into());
        }
        reply.push(server.read_u8().await?);
    }
    let text = String::from_utf8_lossy(&reply).into_owned();
    match text.split(' ').nth(1) {
        Some(status) if status.starts_with('2') => {
            *known() = authorization;
            Ok(())
        },
        Some("407") => {
            *known() = None;
            // Sans le corps, que la page ne montre pas : la connexion est fermée.
            let mut answer = String::from("HTTP/1.1 407 Proxy Authentication Required\r\n");
            for line in text.split("\r\n").filter(|line| line.to_ascii_lowercase().starts_with("proxy-authenticate:")) {
                answer += line;
                answer += "\r\n";
            }
            answer += "Content-Length: 0\r\nConnection: close\r\n\r\n";
            Err(Refusal::Authenticate(answer.into_bytes()))
        },
        status => Err(io::Error::other(format!("le proxy répond {}", status.unwrap_or("mal"))).into()),
    }
}

/// SOCKS 5 (RFC 1928), sans mot de passe ; le nom est donné au proxy.
async fn socks5(server: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
    server.write_all(&[5, 1, 0]).await?;
    let mut hello = [0; 2];
    server.read_exact(&mut hello).await?;
    if hello != [5, 0] {
        return Err(io::Error::other("le proxy SOCKS demande un mot de passe"));
    }
    let mut request = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            request.push(1);
            request.extend(ip.octets());
        },
        Ok(IpAddr::V6(ip)) => {
            request.push(4);
            request.extend(ip.octets());
        },
        Err(_) => {
            request.push(3);
            request.push(u8::try_from(host.len()).map_err(|_| io::Error::other("nom trop long"))?);
            request.extend(host.as_bytes());
        },
    }
    request.extend(port.to_be_bytes());
    server.write_all(&request).await?;
    let mut reply = [0; 4];
    server.read_exact(&mut reply).await?;
    if reply[1] != 0 {
        return Err(io::Error::other(format!("le proxy SOCKS refuse ({})", reply[1])));
    }
    let length = match reply[3] {
        1 => 4,
        4 => 16,
        _ => server.read_u8().await? as usize,
    };
    let mut bound = vec![0; length + 2];
    server.read_exact(&mut bound).await?;
    Ok(())
}

async fn system_dns(host: &str) -> io::Result<Vec<IpAddr>> {
    let found: Vec<IpAddr> = tokio::net::lookup_host((host, 0)).await?.map(|address| address.ip()).collect();
    if found.is_empty() { Err(io::ErrorKind::NotFound.into()) } else { Ok(found) }
}

async fn resolve(shared: &Shared, config: &Config, host: &str) -> io::Result<Vec<IpAddr>> {
    if let Ok(address) = host.parse() {
        return Ok(vec![address]);
    }
    if config.dns == DnsMode::Off || is_local(host) {
        return system_dns(host).await;
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let cache = || shared.cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((addresses, until)) = cache().get(&name)
        && *until > Instant::now()
    {
        return Ok(addresses.clone());
    }
    let answer = tokio::task::block_in_place(|| (shared.lookup)(&config.doh_url, &name));
    match answer {
        Ok(answer) if !answer.addresses.is_empty() => {
            let mut cache = cache();
            if cache.len() >= CACHE_SIZE {
                cache.clear();
            }
            let until = Instant::now() + Duration::from_secs(u64::from(answer.ttl.clamp(30, 3600)));
            cache.insert(name, (answer.addresses.clone(), until));
            Ok(answer.addresses)
        },
        // Nom inconnu du DNS public : peut-être celui d'un réseau d'entreprise.
        _ if config.dns == DnsMode::Auto => {
            if let Err(error) = &answer {
                log::warn!("DNS chiffré : {error} ; DNS du système pour {name}");
            }
            system_dns(&name).await
        },
        Ok(_) => Err(io::Error::new(io::ErrorKind::NotFound, "nom inconnu")),
        Err(error) => Err(error),
    }
}

/// Première adresse qui répond ; chacune a une petite avance sur la suivante.
async fn connect(addresses: &[IpAddr], port: u16) -> io::Result<TcpStream> {
    // IPv6 et IPv4 en alternance : l'une des deux familles peut ne mener à rien.
    let (six, four): (Vec<IpAddr>, Vec<IpAddr>) = addresses.iter().partition(|address| address.is_ipv6());
    let mut ordered = Vec::with_capacity(addresses.len());
    for index in 0..six.len().max(four.len()) {
        ordered.extend(six.get(index));
        ordered.extend(four.get(index));
    }
    let mut tries = tokio::task::JoinSet::new();
    let mut failure = io::Error::from(io::ErrorKind::NotFound);
    let mut next = ordered.into_iter();
    loop {
        let more = next.next();
        if let Some(address) = more {
            tries.spawn(TcpStream::connect(SocketAddr::new(address, port)));
        } else if tries.is_empty() {
            return Err(failure);
        }
        let wait = async {
            match more {
                Some(_) => tokio::time::sleep(NEXT_ADDRESS).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            done = tries.join_next() => match done {
                Some(Ok(Ok(stream))) => {
                    stream.set_nodelay(true)?;
                    return Ok(stream);
                },
                Some(Ok(Err(error))) => failure = error,
                Some(Err(error)) => failure = io::Error::other(error),
                None => {},
            },
            () = wait => {},
        }
    }
}

#[cfg(test)]
mod tests;
