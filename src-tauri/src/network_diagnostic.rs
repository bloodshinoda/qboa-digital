use crate::technical_inventory::NetworkAdapterInfo;
use serde::Serialize;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Serialize)]
pub struct NetworkCheckResult {
    pub id: String,
    pub title: String,
    pub status: String,
    pub detail: String,
    pub duration_ms: u64,
}

#[derive(Clone, Serialize)]
pub struct NetworkDiagnosticsReport {
    pub checks: Vec<NetworkCheckResult>,
    pub duration_ms: u64,
}

struct ServiceTarget {
    id: &'static str,
    name: &'static str,
    host: &'static str,
}

fn result(
    id: &str,
    title: &str,
    status: &str,
    detail: String,
    started: Instant,
) -> NetworkCheckResult {
    NetworkCheckResult {
        id: id.to_string(),
        title: title.to_string(),
        status: status.to_string(),
        detail,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

fn ping_gateway(gateway: IpAddr) -> NetworkCheckResult {
    let started = Instant::now();
    let output = Command::new("ping.exe")
        .args(["-n", "1", "-w", "1500", &gateway.to_string()])
        .creation_flags(0x08000000)
        .output();

    match output {
        Ok(output) if output.status.success() => result(
            "gateway",
            "Alcance do gateway",
            "passed",
            format!("O gateway {gateway} respondeu ao ICMP."),
            started,
        ),
        Ok(_) => result(
            "gateway",
            "Alcance do gateway",
            "failed",
            format!(
                "O gateway {gateway} não respondeu ao ICMP. Isso pode indicar bloqueio de ping, não necessariamente falha de roteamento."
            ),
            started,
        ),
        Err(error) => result(
            "gateway",
            "Alcance do gateway",
            "inconclusive",
            format!("Não foi possível executar o teste ICMP: {error}"),
            started,
        ),
    }
}

fn ping_linuxuniverse() -> NetworkCheckResult {
    let started = Instant::now();
    let output = Command::new("ping.exe")
        .args(["-n", "1", "-w", "2000", "linuxuniverse.com.br"])
        .creation_flags(0x08000000)
        .output();

    match output {
        Ok(output) if output.status.success() => result(
            "internet_linuxuniverse",
            "Alcance externo · Linux Universe (Uberaba)",
            "passed",
            "linuxuniverse.com.br respondeu ao ICMP.".to_string(),
            started,
        ),
        Ok(_) => result(
            "internet_linuxuniverse",
            "Alcance externo · Linux Universe (Uberaba)",
            "failed",
            "linuxuniverse.com.br não respondeu ao ICMP. O servidor ou o caminho de rede pode bloquear ping, sem que isso indique indisponibilidade do serviço.".to_string(),
            started,
        ),
        Err(error) => result(
            "internet_linuxuniverse",
            "Alcance externo · Linux Universe (Uberaba)",
            "inconclusive",
            format!("Não foi possível executar o teste ICMP para linuxuniverse.com.br: {error}"),
            started,
        ),
    }
}

fn resolve_host(host: &'static str) -> Result<Vec<SocketAddr>, String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let resolved = (host, 443)
            .to_socket_addrs()
            .map(|addresses| addresses.collect::<Vec<_>>())
            .map_err(|error| error.to_string());
        let _ = sender.send(resolved);
    });

    receiver
        .recv_timeout(Duration::from_secs(4))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => {
                "Tempo esgotado: a resolução DNS excedeu o limite de 4 segundos.".to_string()
            }
            other => format!("Falha ao receber a resposta DNS: {other}"),
        })?
}

fn service_family_check(
    target: &ServiceTarget,
    addresses: &[SocketAddr],
    ipv4: bool,
) -> NetworkCheckResult {
    let started = Instant::now();
    let family = if ipv4 { "IPv4" } else { "IPv6" };
    let id = format!("service_{}_{}", target.id, family.to_lowercase());
    let title = format!("{} · {}", target.name, family);
    let candidates = addresses
        .iter()
        .filter(|address| address.is_ipv4() == ipv4)
        .take(2)
        .copied()
        .collect::<Vec<_>>();

    if candidates.is_empty() {
        return result(
            &id,
            &title,
            "inconclusive",
            format!(
                "{} não publicou um endereço {} na resposta DNS recebida.",
                target.host, family
            ),
            started,
        );
    }

    let mut last_error = String::new();
    let mut all_timed_out = true;
    for address in candidates {
        match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
            Ok(_) => {
                return result(
                    &id,
                    &title,
                    "passed",
                    format!(
                        "Conexão TCP/443 estabelecida com {} pelo endereço {address}.",
                        target.host
                    ),
                    started,
                );
            }
            Err(error) => {
                if error.kind() != std::io::ErrorKind::TimedOut {
                    all_timed_out = false;
                }
                last_error = format!("{address}: {error}");
            }
        }
    }

    let status = if all_timed_out { "timeout" } else { "failed" };
    let outcome = if all_timed_out {
        "Tempo esgotado ao aguardar conexão TCP/443"
    } else {
        "Falha ao estabelecer conexão TCP/443"
    };
    result(
        &id,
        &title,
        status,
        format!(
            "{outcome} pela família {family} para {}. Última tentativa: {last_error}",
            target.host
        ),
        started,
    )
}

fn service_connectivity_checks(target: &ServiceTarget) -> Vec<NetworkCheckResult> {
    let started = Instant::now();
    match resolve_host(target.host) {
        Ok(addresses) => vec![
            service_family_check(target, &addresses, true),
            service_family_check(target, &addresses, false),
        ],
        Err(error) => {
            let detail = format!("Não foi possível resolver {}: {error}", target.host);
            vec![
                result(
                    &format!("service_{}_ipv4", target.id),
                    &format!("{} · IPv4", target.name),
                    "timeout",
                    detail.clone(),
                    started,
                ),
                result(
                    &format!("service_{}_ipv6", target.id),
                    &format!("{} · IPv6", target.name),
                    "timeout",
                    detail,
                    started,
                ),
            ]
        }
    }
}

fn dns_resolution() -> NetworkCheckResult {
    let started = Instant::now();
    match resolve_host("example.com") {
        Ok(addresses) if !addresses.is_empty() => result(
            "dns",
            "Resolução DNS",
            "passed",
            format!(
                "example.com foi resolvido pelo resolvedor do Windows: {}.",
                addresses
                    .iter()
                    .map(|address| address.ip().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            started,
        ),
        Ok(_) => result(
            "dns",
            "Resolução DNS",
            "failed",
            "A consulta não retornou endereços IP.".to_string(),
            started,
        ),
        Err(error) => result(
            "dns",
            "Resolução DNS",
            "failed",
            format!("Falha ao resolver example.com: {error}"),
            started,
        ),
    }
}

pub fn run_network_diagnostics(adapters: &[NetworkAdapterInfo]) -> NetworkDiagnosticsReport {
    let started = Instant::now();

    let gateway = adapters
        .iter()
        .filter(|adapter| {
            adapter.status.value.as_ref().is_some_and(|status| {
                matches!(status, crate::technical_inventory::NetworkLinkState::Up)
            })
        })
        .flat_map(|adapter| adapter.gateways.iter().copied())
        .find(|address| address.is_ipv4())
        .or_else(|| {
            adapters
                .iter()
                .filter(|adapter| {
                    adapter.status.value.as_ref().is_some_and(|status| {
                        matches!(status, crate::technical_inventory::NetworkLinkState::Up)
                    })
                })
                .flat_map(|adapter| adapter.gateways.iter().copied())
                .next()
        });

    let mut checks = Vec::new();
    if let Some(gateway) = gateway {
        checks.push(ping_gateway(gateway));
    } else {
        checks.push(result(
            "gateway",
            "Alcance do gateway",
            "inconclusive",
            "Nenhum gateway padrão foi identificado em um adaptador ativo.".to_string(),
            started,
        ));
    }

    checks.push(dns_resolution());
    checks.push(ping_linuxuniverse());

    let services = [
        ServiceTarget {
            id: "github",
            name: "GitHub",
            host: "github.com",
        },
        ServiceTarget {
            id: "whatsapp",
            name: "WhatsApp",
            host: "web.whatsapp.com",
        },
        ServiceTarget {
            id: "google",
            name: "Google",
            host: "www.google.com",
        },
        ServiceTarget {
            id: "cloudflare",
            name: "Cloudflare",
            host: "www.cloudflare.com",
        },
        ServiceTarget {
            id: "aws",
            name: "AWS",
            host: "aws.amazon.com",
        },
        ServiceTarget {
            id: "azure",
            name: "Microsoft Azure",
            host: "azure.microsoft.com",
        },
    ];
    for service in &services {
        checks.extend(service_connectivity_checks(service));
    }

    NetworkDiagnosticsReport {
        checks,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}
