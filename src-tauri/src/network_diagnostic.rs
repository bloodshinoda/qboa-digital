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

fn dns_resolution() -> NetworkCheckResult {
    let started = Instant::now();
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || {
        let resolved = ("example.com", 443)
            .to_socket_addrs()
            .map(|addresses| addresses.map(|address| address.ip()).collect::<Vec<_>>());
        let _ = sender.send(resolved);
    });

    match receiver.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(addresses)) if !addresses.is_empty() => result(
            "dns",
            "Resolução DNS",
            "passed",
            format!(
                "example.com foi resolvido pelo resolvedor do Windows: {}.",
                addresses
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            started,
        ),
        Ok(Ok(_)) => result(
            "dns",
            "Resolução DNS",
            "failed",
            "A consulta não retornou endereços IP.".to_string(),
            started,
        ),
        Ok(Err(error)) => result(
            "dns",
            "Resolução DNS",
            "failed",
            format!("Falha ao resolver example.com: {error}"),
            started,
        ),
        Err(mpsc::RecvTimeoutError::Timeout) => result(
            "dns",
            "Resolução DNS",
            "inconclusive",
            "A consulta excedeu o limite de 4 segundos.".to_string(),
            started,
        ),
        Err(error) => result(
            "dns",
            "Resolução DNS",
            "inconclusive",
            format!("Não foi possível receber o resultado da consulta: {error}"),
            started,
        ),
    }
}

fn tcp_connectivity(id: &str, title: &str, address: SocketAddr) -> NetworkCheckResult {
    let started = Instant::now();

    match TcpStream::connect_timeout(&address, Duration::from_secs(3)) {
        Ok(_) => result(
            id,
            title,
            "passed",
            format!("Conexão TCP com {address} estabelecida."),
            started,
        ),
        Err(error) => result(
            id,
            title,
            "failed",
            format!("Não foi possível conectar a {address}: {error}"),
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
    checks.push(tcp_connectivity(
        "internet_cloudflare",
        "Conectividade externa · Cloudflare",
        SocketAddr::from(([1, 1, 1, 1], 443)),
    ));
    checks.push(tcp_connectivity(
        "internet_google",
        "Conectividade externa · Google",
        SocketAddr::from(([8, 8, 8, 8], 443)),
    ));

    NetworkDiagnosticsReport {
        checks,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}
