//! Relais à la main : `cargo run -p titanfox-relay --example relais [adresse DoH]`,
//! puis `curl -x http://127.0.0.1:<port> https://example.com`.

use titanfox_relay::{Config, DnsMode, Relay, check_dns};

fn main() {
    let doh_url = std::env::args().nth(1).unwrap_or_else(|| "https://cloudflare-dns.com/dns-query".into());
    println!("{doh_url} : {:?}", check_dns(&doh_url));
    let relay = Relay::start(Config { dns: DnsMode::Strict, doh_url, ..Config::default() }).expect("relais");
    println!("127.0.0.1:{}", relay.port());
    loop {
        std::thread::park();
    }
}
