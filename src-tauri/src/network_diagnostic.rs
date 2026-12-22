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

#[derive(Clone, Serialize, serde::Deserialize)]
pub struct OfficialServiceStatus {
    pub id: String,
    pub name: String,
    pub status: String,
    pub detail: String,
    pub updated_at: Option<String>,
    pub source_url: String,
}

struct OfficialStatusTarget {
    id: &'static str,
    name: &'static str,
    endpoint: &'static str,
    page_url: &'static str,
    kind: &'static str,
}

fn query_official_service_status(target: &OfficialStatusTarget) -> OfficialServiceStatus {
    let script = format!(
        r#"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ErrorActionPreference = 'Stop'
$id = '{id}'
$name = '{name}'
$source = '{page}'
try {{
  $headers = @{{ 'User-Agent' = 'QBoaDigital/3.3 (+https://qboadigital.github.io/)' }}
  if ('{kind}' -eq 'statuspage') {{
    $doc = Invoke-RestMethod -Uri '{endpoint}' -Headers $headers -TimeoutSec 8
    $indicator = [string]$doc.status.indicator
    $status = switch ($indicator) {{
      'none' {{ 'operational' }}
      'minor' {{ 'degraded' }}
      'major' {{ 'outage' }}
      'critical' {{ 'outage' }}
      default {{ 'inconclusive' }}
    }}
    $detail = [string]$doc.status.description
    $active = @($doc.incidents | Where-Object {{ $_.status -notin @('resolved', 'postmortem') }})
    if ($active.Count -gt 0) {{
      $titles = @($active | Select-Object -First 3 | ForEach-Object {{ $_.name }}) -join '; '
      $detail += " · Incidente(s) em aberto: $titles"
    }}
    $updated = [string]$doc.page.updated_at
  }} elseif ('{kind}' -eq 'google') {{
    $doc = Invoke-RestMethod -Uri '{endpoint}' -Headers $headers -TimeoutSec 8
    $active = @($doc | Where-Object {{ -not $_.end -and $_.status -notin @('AVAILABLE', 'SERVICE_INFORMATION') }})
    if ($active.Count -eq 0) {{
      $status = 'operational'
      $detail = 'Nenhum incidente ativo publicado no painel oficial do Google Workspace. Isso não representa todos os serviços de consumo do Google.'
    }} else {{
      $hasOutage = @($active | Where-Object {{ $_.status -match 'OUTAGE' }}).Count -gt 0
      $status = if ($hasOutage) {{ 'outage' }} else {{ 'degraded' }}
      $titles = @($active | Select-Object -First 3 | ForEach-Object {{ ($_.external_desc -split [Environment]::NewLine)[0] }}) -join '; '
      $detail = "$($active.Count) incidente(s) ativo(s) no Google Workspace: $titles"
    }}
    $updated = $null
    if ($doc.Count -gt 0) {{ $updated = [string](($doc | Sort-Object modified -Descending | Select-Object -First 1).modified) }}
  }} else {{
    $response = Invoke-WebRequest -Uri '{endpoint}' -Headers $headers -TimeoutSec 8 -UseBasicParsing
    [xml]$feed = $response.Content
    $items = @($feed.rss.channel.item)
    $titles = @($items | Select-Object -First 3 | ForEach-Object {{ [string]$_.title }}) -join '; '
    $status = 'inconclusive'
    if ($items.Count -gt 0) {{
      $detail = "Feed oficial acessível; $($items.Count) atualização(ões) listada(s). O feed não fornece um indicador global confiável de disponibilidade. Mais recentes: $titles"
    }} else {{
      $detail = 'Feed oficial acessível, sem atualizações listadas. A ausência de itens não confirma disponibilidade global.'
    }}
    $updated = $null
  }}
  [pscustomobject]@{{ id=$id; name=$name; status=$status; detail=$detail; updated_at=$updated; source_url=$source }} | ConvertTo-Json -Compress -Depth 8
}} catch {{
  [pscustomobject]@{{ id=$id; name=$name; status='inconclusive'; detail=('Não foi possível consultar a fonte oficial: ' + $_.Exception.Message); updated_at=$null; source_url=$source }} | ConvertTo-Json -Compress
}}
"#,
        id = target.id,
        name = target.name,
        page = target.page_url,
        kind = target.kind,
        endpoint = target.endpoint
    );

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(0x08000000)
        .output();

    match output {
        Ok(output) => serde_json::from_slice::<OfficialServiceStatus>(&output.stdout)
            .unwrap_or_else(|error| OfficialServiceStatus {
                id: target.id.to_string(),
                name: target.name.to_string(),
                status: "inconclusive".to_string(),
                detail: format!(
                    "A resposta da fonte oficial não pôde ser interpretada: {error}. {}",
                    String::from_utf8_lossy(&output.stderr)
                ),
                updated_at: None,
                source_url: target.page_url.to_string(),
            }),
        Err(error) => OfficialServiceStatus {
            id: target.id.to_string(),
            name: target.name.to_string(),
            status: "inconclusive".to_string(),
            detail: format!("Não foi possível iniciar a consulta à fonte oficial: {error}"),
            updated_at: None,
            source_url: target.page_url.to_string(),
        },
    }
}

pub fn run_official_service_status_checks() -> Vec<OfficialServiceStatus> {
    let targets = [
        OfficialStatusTarget {
            id: "github",
            name: "GitHub",
            endpoint: "https://www.githubstatus.com/api/v2/summary.json",
            page_url: "https://www.githubstatus.com/",
            kind: "statuspage",
        },
        OfficialStatusTarget {
            id: "whatsapp",
            name: "WhatsApp",
            endpoint: "",
            page_url: "https://downdetector.com.br/status/whatsapp/",
            kind: "community",
        },
        OfficialStatusTarget {
            id: "google",
            name: "Google Workspace",
            endpoint: "https://www.google.com/appsstatus/dashboard/incidents.json",
            page_url: "https://www.google.com/appsstatus/dashboard/",
            kind: "google",
        },
        OfficialStatusTarget {
            id: "cloudflare",
            name: "Cloudflare",
            endpoint: "https://www.cloudflarestatus.com/api/v2/summary.json",
            page_url: "https://www.cloudflarestatus.com/",
            kind: "statuspage",
        },
        OfficialStatusTarget {
            id: "aws",
            name: "AWS",
            endpoint: "",
            page_url: "https://downdetector.com.br/status/amazon-web-services/",
            kind: "community",
        },
        OfficialStatusTarget {
            id: "azure",
            name: "Microsoft Azure",
            endpoint: "",
            page_url: "https://downdetector.com.br/status/microsoft-azure/",
            kind: "community",
        },
    ];

    let mut workers = Vec::new();
    let mut results = Vec::new();
    for target in targets {
        if target.kind == "community" {
            results.push(OfficialServiceStatus {
                id: target.id.to_string(),
                name: target.name.to_string(),
                status: "community".to_string(),
                detail: "Sem feed público confiável de disponibilidade para consulta automática. O Downdetector reúne relatos de usuários e indica possíveis problemas; não é uma confirmação oficial do provedor.".to_string(),
                updated_at: None,
                source_url: target.page_url.to_string(),
            });
        } else {
            workers.push(thread::spawn(move || {
                query_official_service_status(&target)
            }));
        }
    }
    for worker in workers {
        if let Ok(status) = worker.join() {
            results.push(status);
        }
    }
    let order = ["github", "whatsapp", "google", "cloudflare", "aws", "azure"];
    results.sort_by_key(|item| {
        order
            .iter()
            .position(|id| *id == item.id)
            .unwrap_or(usize::MAX)
    });
    results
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
